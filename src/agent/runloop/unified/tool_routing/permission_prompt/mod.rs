use crate::agent::runloop::ui_list;
use crate::agent::runloop::ui_list::Tone;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use serde_json::Value;
use tokio::sync::Notify;
use vtcode_commons::modal_hints::{APPROVAL_NAVIGATE_CANCEL, APPROVAL_NAVIGATE_DENY, choose_handling_line};
use vtcode_core::config::constants::tools;
use vtcode_core::sandboxing::{AdditionalPermissions, SandboxPermissions as CoreSandboxPermissions};
use vtcode_tui_runtime::interfaces::ui::UiSession;
use vtcode_tui_runtime::utils::ansi::AnsiRenderer;
use vtcode_ui::tui::app::{
    InlineHandle, ListOverlayRequest, TransientHotkey, TransientHotkeyAction, TransientHotkeyKey, TransientRequest,
    TransientSubmission,
};

use super::HitlDecision;
use super::decisions::learned_auto_approval_decision;
use super::shell_approval::{ApprovalLearningTarget, PersistentApprovalTarget};
use crate::agent::runloop::tool_output::format_unified_diff_lines;
use crate::agent::runloop::unified::overlay_prompt::{OverlayWaitOutcome, show_permission_and_wait};
use crate::agent::runloop::unified::state::CtrlCState;
use crate::agent::runloop::unified::turn::tool_outcomes::handlers::computer_use::computer_use_approval_lines;
use crate::agent::runloop::unified::ui_interaction::PlaceholderGuard;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolPermissionPromptKind {
    Standard,
    Mcp,
}

#[cold]
fn cancelled_prompt_decision(prompt_kind: ToolPermissionPromptKind) -> HitlDecision {
    if prompt_kind == ToolPermissionPromptKind::Mcp {
        HitlDecision::DeniedOnce
    } else {
        HitlDecision::Denied
    }
}

fn shell_run_args<'a>(tool_name: &str, tool_args: Option<&'a Value>) -> Option<&'a Value> {
    let args = tool_args?;
    vtcode_core::tools::tool_intent::is_command_run_tool_call(tool_name, args).then_some(args)
}

pub(super) fn tool_permission_prompt_kind(tool_name: &str) -> ToolPermissionPromptKind {
    if vtcode_core::tools::mcp::is_legacy_mcp_tool_name(tool_name)
        || vtcode_core::tools::mcp::parse_canonical_mcp_tool_name(tool_name).is_some()
        || tool_name.starts_with(vtcode_core::tools::mcp::MCP_QUALIFIED_TOOL_PREFIX)
    {
        ToolPermissionPromptKind::Mcp
    } else {
        ToolPermissionPromptKind::Standard
    }
}

fn normalized_shell_command_value(args: &Value) -> Option<Value> {
    match vtcode_core::tools::command_args::normalize_shell_args(args) {
        Ok(normalized) => vtcode_core::tools::command_args::normalized_command_value(&normalized)
            .ok()
            .flatten(),
        Err(_) => vtcode_core::tools::command_args::normalized_command_value(args).ok().flatten(),
    }
}

/// The script that will run, verbatim. Both the reviewed preview and the
/// approval keys use it: a re-quoted form would show operators as literals and
/// let approval of `echo a '&&' rm b` cover `echo a && rm b`.
fn extract_shell_command_text_from_run_args(args: &Value) -> Option<String> {
    vtcode_core::tools::command_args::executed_command_text(args)
}

fn extract_shell_command_words_from_run_args(args: &Value) -> Option<Vec<String>> {
    vtcode_core::tools::command_args::command_words(args).ok().flatten()
}

fn render_shell_command_words(parts: &[String]) -> String {
    shell_words::join(parts.iter().map(|part| part.as_str()))
}

fn shell_command_contains_control_operators(command: &str) -> bool {
    command.contains("&&")
        || command.contains("||")
        || command.contains('|')
        || command.contains(';')
        || command.contains("$(")
        || command.contains('`')
        || command.contains("<<")
        || command.contains('\n')
}

fn shell_run_uses_nested_shell(command_words: &[String]) -> bool {
    let Some(program) = command_words.first() else {
        return false;
    };
    // The canonical recognizer covers every `c`-bearing short-option cluster
    // (`-lic`, `-x -c`) and runner-wrapped shells (`env bash -c`), which the
    // fixed flag list below does not.
    if vtcode_core::command_safety::shell_inline_script(command_words).is_some() {
        return true;
    }
    let basename = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program)
        .to_ascii_lowercase();
    let args = &command_words[1..];

    match basename.as_str() {
        "sh" | "bash" | "zsh" | "fish" => args
            .iter()
            .any(|arg| matches!(arg.as_str(), "-c" | "-ic" | "-lc" | "--command" | "--login" | "--interactive")),
        "pwsh" | "powershell" | "powershell.exe" => args
            .iter()
            .any(|arg| arg.eq_ignore_ascii_case("-command") || arg.eq_ignore_ascii_case("-c")),
        "cmd" | "cmd.exe" => args
            .iter()
            .any(|arg| arg.eq_ignore_ascii_case("/c") || arg.eq_ignore_ascii_case("/k")),
        _ => false,
    }
}

fn shell_command_supports_persistent_approval(args: &Value, command_words: &[String]) -> bool {
    let Some(command_value) = normalized_shell_command_value(args) else {
        return false;
    };

    match command_value {
        Value::String(command) => {
            let trimmed = command.trim();
            !trimmed.is_empty()
                && !shell_command_contains_control_operators(trimmed)
                && vtcode_core::command_safety::shell_parser::is_plain_command(trimmed)
                && !shell_run_uses_nested_shell(command_words)
        }
        Value::Array(_) => !shell_run_uses_nested_shell(command_words),
        _ => false,
    }
}

fn parse_shell_sandbox_permissions(args: &Value) -> CoreSandboxPermissions {
    let requested_permissions = args
        .get("sandbox_permissions")
        .cloned()
        .map(serde_json::from_value::<CoreSandboxPermissions>)
        .transpose()
        .ok()
        .flatten()
        .unwrap_or(CoreSandboxPermissions::UseDefault);

    requested_permissions.normalized_for(parse_shell_additional_permissions(args).as_ref())
}

fn parse_shell_additional_permissions(args: &Value) -> Option<AdditionalPermissions> {
    args.get("additional_permissions")
        .cloned()
        .and_then(|value| serde_json::from_value::<AdditionalPermissions>(value).ok())
        .filter(|permissions| !permissions.is_empty())
}

fn shell_additional_permissions_present(args: &Value) -> bool {
    parse_shell_additional_permissions(args).is_some()
}

fn shell_permission_scope_suffix(args: &Value) -> String {
    let sandbox_permissions = parse_shell_sandbox_permissions(args);
    let sandbox_permissions =
        serde_json::to_string(&sandbox_permissions).unwrap_or_else(|_| "\"use_default\"".to_string());
    let additional_permissions = args
        .get("additional_permissions")
        .filter(|_| shell_additional_permissions_present(args))
        .map(|value| serde_json::to_string(value).unwrap_or_else(|_| "\"<invalid_additional>\"".to_string()))
        .unwrap_or_else(|| "null".to_string());

    let mut scope =
        format!("sandbox_permissions={sandbox_permissions}|additional_permissions={additional_permissions}");
    // Saved approvals are written to disk, so a digest stands for `env` values
    // that may be secret.
    for (name, value) in shell_launch_overrides(args) {
        let digest = vtcode_commons::utils::calculate_sha256(value.as_bytes());
        scope.push_str(&format!("|{name}=sha256:{digest}"));
    }
    scope
}

/// Directory, `shell` and `env` arguments that change which program the same
/// command text runs. JSON text keeps control characters visible in the prompt.
fn shell_launch_overrides(args: &Value) -> Vec<(&'static str, String)> {
    let is_set = |value: &Value| match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(entries) => !entries.is_empty(),
        Value::Object(entries) => !entries.is_empty(),
        _ => true,
    };
    let workdir = vtcode_core::tools::command_args::working_dir_text(args)
        .map(|directory| ("workdir", Value::from(directory).to_string()));
    let set = |name| Some((name, args.get(name).filter(|value| is_set(value))?.to_string()));
    workdir
        .into_iter()
        .chain(["shell", "env"].into_iter().filter_map(set))
        .collect()
}

fn extract_shell_approval_justification(tool_name: &str, tool_args: Option<&Value>) -> Option<String> {
    let args = shell_run_args(tool_name, tool_args)?;
    args.get("justification")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

pub(super) fn extract_shell_command_text(tool_name: &str, tool_args: Option<&Value>) -> Option<String> {
    let args = shell_run_args(tool_name, tool_args)?;
    extract_shell_command_text_from_run_args(args)
}

pub(super) fn extract_shell_raw_command_text(tool_name: &str, tool_args: Option<&Value>) -> Option<String> {
    let args = shell_run_args(tool_name, tool_args)?;
    vtcode_core::tools::command_args::raw_command_text(args)
}

pub(super) fn split_command_words_on_operators(parts: &[String]) -> Option<Vec<Vec<String>>> {
    if parts.is_empty() {
        return None;
    }

    let mut segments: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();

    for word in parts {
        match word.as_str() {
            "|" | "||" | "&&" | ";" => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(word.clone()),
        }
    }

    if !current.is_empty() {
        segments.push(current);
    }

    if segments.is_empty() || segments.iter().all(|s| s.is_empty()) {
        return None;
    }

    Some(segments)
}

pub(super) fn extract_shell_approval_command_words(tool_name: &str, tool_args: Option<&Value>) -> Option<Vec<String>> {
    let args = shell_run_args(tool_name, tool_args)?;
    extract_shell_command_words_from_run_args(args)
}

pub(super) fn extract_shell_approval_command_prefix_words(
    tool_name: &str,
    tool_args: Option<&Value>,
) -> Option<Vec<String>> {
    let args = shell_run_args(tool_name, tool_args)?;
    let command_words = extract_shell_approval_command_words(tool_name, tool_args)?;
    shell_command_supports_persistent_approval(args, &command_words).then_some(command_words)
}

pub(super) fn extract_shell_permission_scope_signature(tool_name: &str, tool_args: Option<&Value>) -> Option<String> {
    let args = shell_run_args(tool_name, tool_args)?;
    Some(shell_permission_scope_suffix(args))
}

pub(super) fn extract_shell_approval_scope_signature(tool_name: &str, tool_args: Option<&Value>) -> Option<String> {
    let args = shell_run_args(tool_name, tool_args)?;
    let command_words = extract_shell_approval_command_words(tool_name, tool_args)?;
    shell_command_supports_persistent_approval(args, &command_words).then(|| shell_permission_scope_suffix(args))
}

pub(super) fn extract_shell_persistent_approval_prefix_rule(
    tool_name: &str,
    tool_args: Option<&Value>,
) -> Option<Vec<String>> {
    let args = shell_run_args(tool_name, tool_args)?;
    let command_words = extract_shell_command_words_from_run_args(args)?;
    if !shell_command_supports_persistent_approval(args, &command_words) {
        return None;
    }

    let prefix_rule = args
        .get("prefix_rule")
        .and_then(Value::as_array)?
        .iter()
        .map(|value| value.as_str().map(ToOwned::to_owned))
        .collect::<Option<Vec<_>>>()?;

    if prefix_rule.is_empty() || prefix_rule.len() > command_words.len() {
        return None;
    }

    prefix_rule
        .iter()
        .zip(command_words.iter())
        .all(|(prefix, command)| prefix == command)
        .then_some(prefix_rule)
}

pub(super) fn render_shell_persistent_approval_prefix_entry(
    tool_name: &str,
    tool_args: Option<&Value>,
    prefix_rule: &[String],
) -> Option<String> {
    let scope_signature = extract_shell_approval_scope_signature(tool_name, tool_args)?;
    Some(format!("{}|{}", render_shell_command_words(prefix_rule), scope_signature))
}

pub(super) fn render_shell_approval_command_words(parts: &[String]) -> String {
    render_shell_command_words(parts)
}

pub(super) fn shell_permission_cache_suffix(tool_name: &str, tool_args: Option<&Value>) -> Option<String> {
    let args = shell_run_args(tool_name, tool_args)?;
    let command = extract_shell_command_text_from_run_args(args)?;
    let scope_suffix = shell_permission_scope_suffix(args);

    if scope_suffix == vtcode_core::tool_policy::DEFAULT_APPROVAL_SCOPE_SIGNATURE {
        return Some(command);
    }

    Some(format!("{command}|{scope_suffix}"))
}

#[cfg(test)]
pub(super) fn shell_allows_persistent_decisions(tool_name: &str, tool_args: Option<&Value>) -> bool {
    extract_shell_command_text(tool_name, tool_args).is_none()
}

#[cfg(test)]
fn truncate_arg_preview(value: &str) -> String {
    // Canonical helper: hard 60-char budget with "..." reserving its own width.
    vtcode_commons::formatting::truncate_within(value, 60, "...")
}

fn shell_command_preview_lines(tool_name: &str, tool_args: Option<&Value>) -> Option<Vec<String>> {
    let command = extract_shell_command_text(tool_name, tool_args)?;
    let command = command.trim();
    (!command.is_empty()).then(|| command.lines().map(str::to_string).collect())
}

/// Sandbox posture row for shell approvals (`Environment: ...`), mirroring
/// the reference approval UX. Labels describe the *requested* posture only —
/// the execution boundary enforces the policy — so `UseDefault` never
/// claims a sandbox this layer cannot verify. `None` for non-shell tools,
/// which have no shell execution environment to review.
fn shell_environment_row(tool_name: &str, tool_args: Option<&Value>) -> Option<String> {
    let args = shell_run_args(tool_name, tool_args)?;
    let posture = match parse_shell_sandbox_permissions(args) {
        CoreSandboxPermissions::UseDefault => "default policy",
        CoreSandboxPermissions::WithAdditionalPermissions => "default policy + extra grants",
        CoreSandboxPermissions::RequireEscalated => "escalated privileges",
        CoreSandboxPermissions::BypassSandbox => "no sandbox",
    };
    let mut row = format!("Environment: {posture}");
    for (name, value) in shell_launch_overrides(args) {
        row.push_str(&format!(", {name} {value}"));
    }
    Some(row)
}

/// Full, untruncated URL for web-fetch approval modals. The modal description
/// must show the exact fetch target (not just the domain) so approval is
/// informed. No truncation is applied here; modal wrapping handles width.
fn web_fetch_approval_url(tool_name: &str, tool_args: Option<&Value>) -> Option<String> {
    let is_web_fetch = tool_name == tools::WEB_FETCH
        || tool_name == tools::FETCH_URL
        || tool_name == tools::FETCH
        || tool_name == tools::FETCH;
    if !is_web_fetch {
        return None;
    }
    tool_args?
        .as_object()?
        .get("url")?
        .as_str()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(ToOwned::to_owned)
}

/// Max logical command lines shown in the approval modal; longer scripts
/// collapse their middle lines behind an explicit omission count so the
/// popup fits its 8-row viewport while head and tail stay reviewable.
const MAX_COMMAND_PREVIEW_LINES: usize = 8;
/// Max chars for persistent-approval display labels embedded in option
/// subtitles; the dedicated command block carries the reviewable invocation.
const MAX_APPROVAL_LABEL_CHARS: usize = 60;
/// Max chars per context row (modal wrapping handles visual width).
const MAX_CONTEXT_LINE_CHARS: usize = 160;
const MAX_RISK_LINE_CHARS: usize = 32;

mod preview;
use preview::*;

/// Overlay title for the approval popup. Shell commands ask the plain
/// question directly; every other tool keeps the generic title.
fn tool_permission_title(has_command_preview: bool) -> &'static str {
    if has_command_preview {
        "Would you like to run the following command?"
    } else {
        "Tool permission required"
    }
}

/// Intro rows for the approval popup, written as plain permission language.
/// Shell commands need no intro sentence: the overlay title already asks
/// the question and the command block follows. Other tools reuse the
/// human-friendly action summary directly in the intro sentence.
fn tool_permission_header_lines(
    tool_name: &str,
    display_name: &str,
    has_command_preview: bool,
    source_thread_label: Option<&str>,
) -> Vec<String> {
    let mut lines = Vec::new();
    if has_command_preview {
        // Title carries the question; fall through to the source row only.
    } else if !display_name.trim().is_empty() {
        let trimmed = display_name.trim();
        // `describe_tool_action` prefixes MCP tools with "MCP " (e.g. "MCP Search
        // code for docs"); move it to a trailing "via MCP" so the sentence keeps
        // verb agreement and the acronym is never lowercased mid-word.
        if let Some(rest) = trimmed.strip_prefix("MCP ") {
            lines.push(format!("The agent wants to {} via MCP and needs your approval.", lowercase_first_action(rest)));
        } else {
            lines.push(format!("The agent wants to {} and needs your approval.", lowercase_first_action(trimmed)));
        }
    } else {
        lines.push(format!("The agent wants to use {tool_name} and needs your approval."));
    }
    if let Some(source_label) = source_thread_label {
        lines.push(format!("Requested from: {source_label}"));
    }
    lines
}

/// Lowercase the initial of a Titlecase action ("Edit file" → "edit file") so
/// it fits mid-sentence. Leading acronyms ("MCP", "URL") are left alone so
/// they are never mangled into "mCP"/"uRL".
fn lowercase_first_action(action: &str) -> String {
    let mut chars = action.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let rest = chars.as_str();
            let next_is_upper = rest.chars().next().is_some_and(|next| next.is_uppercase());
            if first.is_uppercase() && !next_is_upper {
                first.to_lowercase().collect::<String>() + rest
            } else {
                action.to_string()
            }
        }
    }
}

/// Context rows explaining what the agent is trying to do and the risk level.
/// Pure helper so the dedup/fallback rules stay unit-testable without a UI
/// session: at most one agent-goal row (an explicit reason wins over the
/// ledger justification), plus a safety reason and `Risk` when present. Empty
/// when nothing was given: a row that only says so tells the reviewer nothing.
fn build_permission_context_lines(
    approval_reason: Option<&str>,
    shell_justification: Option<&str>,
    justification: Option<&vtcode_core::tools::ToolJustification>,
    safety_reason: Option<&str>,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut goal_emitted = false;

    if let Some(reason) = approval_reason {
        goal_emitted = push_context_line(&mut lines, AGENT_GOAL_LABEL, reason);
    } else if let Some(shell_reason) = shell_justification {
        goal_emitted = push_context_line(&mut lines, AGENT_GOAL_LABEL, shell_reason);
    }

    if let Some(just) = justification {
        // `compact_justification_lines` emits the agent goal + Risk only; skip
        // a duplicate goal row when an explicit reason already covers it.
        for line in compact_justification_lines(just) {
            if line.starts_with(AGENT_GOAL_LABEL) && goal_emitted {
                continue;
            }
            lines.push(line);
        }
    }

    if let Some(reason) = safety_reason {
        push_context_line(&mut lines, SAFETY_REASON_LABEL, reason);
    }

    lines
}

fn build_tool_permission_options(
    prompt_kind: ToolPermissionPromptKind,
    persistent_approval_target: Option<&PersistentApprovalTarget>,
    safety_requires_prompt: bool,
    allow_persistent_skill_approval: bool,
    allow_domain_scoped_approval: bool,
) -> Vec<vtcode_ui::tui::app::InlineListItem> {
    use vtcode_ui::tui::app::InlineListSelection;

    // A named skill approval is the user's own review of that skill's content,
    // so it remains offerable even when the gateway demanded this prompt.
    // A named web-fetch domain approval is likewise offerable: the user is
    // approving one named destination (host or parent domain), not the whole
    // tool. Saved approvals stay inert for every other safety-flagged tool.
    let skill_scoped_allow = allow_persistent_skill_approval
        && matches!(persistent_approval_target, Some(PersistentApprovalTarget::ExactInvocation { .. }));
    let domain_scoped_allow = allow_domain_scoped_approval
        && persistent_approval_target.is_some_and(super::shell_approval::is_web_fetch_domain_persistent_target);

    let mut options = vec![
        ui_list::action(
            "Approve once",
            "Allow this time only",
            None,
            Tone::Neutral,
            Some(InlineListSelection::ToolApproval(true)),
        )
        .with_search_value("approve yes allow once y 1".to_string()),
    ];
    // Inert under a safety flag: saved approvals can never satisfy that
    // review, so session/permanent ALLOW rows are hidden — except for the
    // named scopes above, where the grant itself is the review. Skill
    // approvals stay permanent-only (their reuse path is persisted-only);
    // a domain Session grant is meaningful because the session cache is
    // consulted for safety-flagged fetches.
    // Deny rows stay: denials apply regardless of the flag.
    if !safety_requires_prompt || domain_scoped_allow {
        // Scope badge is load-bearing: "Always" rows persist, "Session" does not.
        options.push(
            ui_list::action(
                if prompt_kind == ToolPermissionPromptKind::Mcp {
                    "Approve this session"
                } else {
                    "Allow for session"
                },
                if prompt_kind == ToolPermissionPromptKind::Mcp {
                    "Remember for this session"
                } else {
                    "For the current session"
                },
                Some("Session".to_string()),
                Tone::Neutral,
                Some(InlineListSelection::ToolApprovalSession),
            )
            .with_search_value("session temporary temp 2".to_string()),
        );
    }

    if let Some(target) = persistent_approval_target
        && (!safety_requires_prompt || skill_scoped_allow || domain_scoped_allow)
    {
        let short_label = match target {
            PersistentApprovalTarget::ToolLevel => "this tool".to_string(),
            PersistentApprovalTarget::ExactInvocation { display_label }
            | PersistentApprovalTarget::LearnedPattern { display_label, .. }
            | PersistentApprovalTarget::PrefixRule { display_label, .. } => {
                // Middle-truncation keeps both the executable prefix and the
                // trailing flags/destinations that can change what is
                // remembered — head-truncation would hide the dangerous
                // suffix behind the option-row budget.
                vtcode_commons::formatting::truncate_middle(display_label, MAX_APPROVAL_LABEL_CHARS)
            }
        };
        let subtitle = format!("Remember {short_label} in this workspace");
        options.push(
            ui_list::action(
                "Always approve",
                subtitle,
                Some("Permanent".to_string()),
                Tone::Neutral,
                Some(InlineListSelection::ToolApprovalPermanent),
            )
            .with_search_value("always permanent forever save 3".to_string()),
        );
    }

    options.push(ui_list::group_divider());

    options.push(
        ui_list::action(
            if prompt_kind == ToolPermissionPromptKind::Mcp {
                "Cancel"
            } else {
                "Deny once"
            },
            if prompt_kind == ToolPermissionPromptKind::Mcp {
                "Cancel this tool call"
            } else {
                "Ask again next time"
            },
            None,
            Tone::Neutral,
            Some(InlineListSelection::ToolApprovalDenyOnce),
        )
        .with_search_value(if prompt_kind == ToolPermissionPromptKind::Mcp {
            "cancel stop reject decline 4".to_string()
        } else {
            "deny no reject once temporary 4".to_string()
        }),
    );

    if matches!(persistent_approval_target, Some(PersistentApprovalTarget::ToolLevel))
        && prompt_kind != ToolPermissionPromptKind::Mcp
    {
        options.push(
            ui_list::action(
                "Always deny",
                "Block this tool until policy is changed",
                Some("Persistent".to_string()),
                Tone::Neutral,
                Some(InlineListSelection::ToolApproval(false)),
            )
            .with_search_value("deny no reject cancel never always 5".to_string()),
        );
    }

    options
}

pub(super) async fn prompt_tool_permission<S: UiSession + ?Sized>(
    display_name: &str,
    tool_name: &str,
    tool_args: Option<&Value>,
    learning_target: &ApprovalLearningTarget,
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    session: &mut S,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    default_placeholder: Option<String>,
    approval_reason: Option<&str>,
    justification: Option<&vtcode_core::tools::ToolJustification>,
    persistent_approval_target: Option<&PersistentApprovalTarget>,
    approval_recorder: Option<&vtcode_core::tools::ApprovalRecorder>,
    source_thread_label: Option<&str>,
    safety_requires_prompt: bool,
) -> Result<HitlDecision> {
    // Auto-approve if the approval recorder indicates high-frequency approval
    // history (≥3 approvals with >80% approval rate) for the exact invocation
    // OR any broader learned pattern (e.g. safe `find <subdir>` family).
    // Safety-flagged prompts always show: learned patterns must never
    // silently satisfy a review the safety gateway demanded.
    if learned_auto_approval_decision(approval_recorder, learning_target, tool_name, safety_requires_prompt).await {
        return Ok(HitlDecision::Approved);
    }
    let prompt_kind = tool_permission_prompt_kind(tool_name);
    let command_preview = shell_command_preview_lines(tool_name, tool_args);
    let has_command_preview = command_preview.is_some();
    let diff_preview = command_preview
        .is_none()
        .then(|| tool_args_diff_preview(tool_name, tool_args))
        .flatten();
    let mut description_lines =
        tool_permission_header_lines(tool_name, display_name, has_command_preview, source_thread_label);

    if has_command_preview && let Some(environment_row) = shell_environment_row(tool_name, tool_args) {
        description_lines.push(environment_row);
    }

    if let Some(url) = web_fetch_approval_url(tool_name, tool_args) {
        let url_line = format!("URL: {url}");
        if !description_lines.iter().any(|line| line.contains(&url)) {
            description_lines.push(url_line);
        }
    }
    description_lines.extend(computer_use_approval_lines(tool_name, tool_args));

    if let Some(command_lines) = command_preview {
        description_lines.extend(format_command_preview_lines(command_lines));
    }

    if let Some(diff_lines) = diff_preview {
        description_lines.extend(diff_lines);
    }

    let shell_justification = extract_shell_approval_justification(tool_name, tool_args);
    // Skills may carry executable or native-backed content; say why this
    // particular tool needs a fresh review instead of showing a generic
    // "no additional details" fallback.
    let skill_safety_reason =
        (tool_name == tools::LOAD_SKILL).then_some("Skill content may be executable or native-backed.");
    description_lines.extend(build_permission_context_lines(
        approval_reason,
        shell_justification.as_deref(),
        justification,
        skill_safety_reason,
    ));

    description_lines.push(choose_handling_line("this run"));
    let mut navigation_hint = if prompt_kind == ToolPermissionPromptKind::Mcp {
        APPROVAL_NAVIGATE_CANCEL.to_string()
    } else {
        APPROVAL_NAVIGATE_DENY.to_string()
    };
    if source_thread_label.is_some() {
        navigation_hint.push_str(" • o inspect source thread");
    }

    let allow_persistent_skill_approval = tool_name == tools::LOAD_SKILL
        && matches!(persistent_approval_target, Some(PersistentApprovalTarget::ExactInvocation { .. }));
    // Typed on the learning target's approval key (tool prefix + parsed
    // host), never on the display label: a shell target whose label reads
    // "fetch from …" must not inherit the domain exception.
    let allow_domain_scoped_approval = learning_target.is_web_fetch_domain()
        && persistent_approval_target.is_some_and(super::shell_approval::is_web_fetch_domain_persistent_target);
    let options = build_tool_permission_options(
        prompt_kind,
        persistent_approval_target,
        safety_requires_prompt,
        allow_persistent_skill_approval,
        allow_domain_scoped_approval,
    );
    let hotkeys = source_thread_label
        .map(|_| {
            vec![TransientHotkey {
                key: TransientHotkeyKey::Char('o'),
                action: TransientHotkeyAction::OpenSourceThread,
            }]
        })
        .unwrap_or_default();

    use vtcode_ui::tui::app::InlineListSelection;
    let default_selection = InlineListSelection::ToolApproval(true);
    handle.set_progress_phase(vtcode_commons::ui_protocol::ProgressPhase::WaitingForApproval);
    let _placeholder_guard = PlaceholderGuard::new(handle, default_placeholder);
    let outcome = show_permission_and_wait(
        handle,
        session,
        TransientRequest::List(ListOverlayRequest {
            title: tool_permission_title(has_command_preview).to_string(),
            lines: description_lines,
            footer_hint: Some(navigation_hint),
            items: options,
            selected: Some(default_selection),
            search: None,
            hotkeys,
    status: None,
    plan_markdown: None,
}),
        ctrl_c_state,
        ctrl_c_notify,
        |submission| match submission {
            TransientSubmission::Hotkey(TransientHotkeyAction::OpenSourceThread) => {
                handle.set_input("/agent".to_string());
                let _ = renderer.line(
                    vtcode_tui_runtime::utils::ansi::MessageStyle::Info,
                    "Switched focus to thread selector command. Run /agent to inspect the source thread, then retry the tool action.",
                );
                Some(HitlDecision::DeniedOnce)
            }
            TransientSubmission::Selection(InlineListSelection::ToolApproval(true)) => {
                Some(HitlDecision::Approved)
            }
            TransientSubmission::Selection(InlineListSelection::ToolApprovalSession) => {
                Some(HitlDecision::ApprovedSession)
            }
            TransientSubmission::Selection(InlineListSelection::ToolApprovalPermanent) => {
                Some(HitlDecision::ApprovedPermanent)
            }
            TransientSubmission::Selection(InlineListSelection::ToolApprovalDenyOnce) => {
                Some(HitlDecision::DeniedOnce)
            }
            TransientSubmission::Selection(InlineListSelection::ToolApproval(false)) => {
                Some(HitlDecision::Denied)
            }
            TransientSubmission::Selection(_) => Some(HitlDecision::Denied),
            _ => None,
        },
    )
    .await?;

    match outcome {
        OverlayWaitOutcome::Submitted(decision) => Ok(decision),
        OverlayWaitOutcome::Cancelled | OverlayWaitOutcome::Deferred => Ok(cancelled_prompt_decision(prompt_kind)),
        OverlayWaitOutcome::Interrupted => Ok(HitlDecision::Interrupt),
        OverlayWaitOutcome::Exit => Ok(HitlDecision::Exit),
    }
}

/// Show a HITL prompt for a tool that was denied by policy config.
/// Offers an "Enable tool" option that updates the tool policy to Allow,
/// and a "Deny once" option to skip this invocation.
pub(super) async fn prompt_policy_denied_tool<S: UiSession + ?Sized>(
    tool_name: &str,
    tool_args: Option<&Value>,
    diagnostic: Option<Value>,
    _renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    session: &mut S,
) -> Result<HitlDecision> {
    use vtcode_ui::tui::app::InlineListSelection;

    let mut description_lines = vec![
        format!("Tool: {tool_name}"),
        "## Policy".to_string(),
        "This tool is currently denied by tool policy configuration.".to_string(),
    ];

    if let Some(url) = web_fetch_approval_url(tool_name, tool_args) {
        description_lines.push(format!("URL: {url}"));
    }

    if let Some(diag) = &diagnostic {
        if let Some(impact) = diag["impact"].as_str() {
            push_context_line(&mut description_lines, "Impact", impact);
        }
        if let Some(fix_action) = diag["fix"]["action"].as_str() {
            push_context_line(&mut description_lines, "Fix", fix_action);
        }
        if let Some(files) = diag["fix"]["files"].as_array() {
            for file in files {
                if let Some(f) = file.as_str() {
                    description_lines.push(format!("  - {f}"));
                }
            }
        }
    }

    description_lines.push(choose_handling_line("this run"));

    let options = vec![
        ui_list::action(
            "Enable tool",
            "Allow and continue execution",
            None,
            Tone::Neutral,
            Some(InlineListSelection::ToolApprovalEnable),
        )
        .with_search_value("enable allow fix policy continue yes 1".to_string()),
        ui_list::group_divider(),
        ui_list::action(
            "Deny once",
            "Ask again next time",
            None,
            Tone::Neutral,
            Some(InlineListSelection::ToolApprovalDenyOnce),
        )
        .with_search_value("deny no reject skip once 2".to_string()),
    ];

    let navigation_hint = APPROVAL_NAVIGATE_DENY.to_string();

    let request = ListOverlayRequest {
        title: format!("Tool Policy: {tool_name}"),
        lines: description_lines,
        footer_hint: Some(navigation_hint),
        items: options,
        selected: None,
        search: None,
        hotkeys: Vec::new(),
        status: None,
        plan_markdown: None,
    };

    let overlay = TransientRequest::List(request);

    handle.set_progress_phase(vtcode_commons::ui_protocol::ProgressPhase::WaitingForApproval);
    let result =
        show_permission_and_wait(
            handle,
            session,
            overlay,
            ctrl_c_state,
            ctrl_c_notify,
            |submission| match submission {
                TransientSubmission::Selection(InlineListSelection::ToolApprovalEnable) => Some(HitlDecision::Enable),
                TransientSubmission::Selection(InlineListSelection::ToolApprovalDenyOnce) => {
                    Some(HitlDecision::DeniedOnce)
                }
                TransientSubmission::Selection(_) => Some(HitlDecision::DeniedOnce),
                _ => None,
            },
        )
        .await?;

    match result {
        OverlayWaitOutcome::Submitted(decision) => Ok(decision),
        OverlayWaitOutcome::Cancelled | OverlayWaitOutcome::Deferred => Ok(HitlDecision::DeniedOnce),
        OverlayWaitOutcome::Interrupted => Ok(HitlDecision::Interrupt),
        OverlayWaitOutcome::Exit => Ok(HitlDecision::Exit),
    }
}

#[cfg(test)]
mod tests;
