//! Deterministic failure classification and safe fallback guidance.

use serde_json::Value;
use vtcode_commons::ErrorCategory;
use vtcode_core::config::constants::tools as tool_names;
use vtcode_core::core::agent::hypothesis::{MismatchEvidence, MismatchKind, classify_mismatch};
use vtcode_core::tools::names::is_apply_patch_shell_collision_command;
use vtcode_core::tools::registry::ToolExecutionError;

use super::ToolFailureDiagnosis;
use super::evidence::bounded_field;
use crate::agent::runloop::unified::turn::tool_outcomes::is_grep_style_no_match;

/// Audience class of a tool failure: who needs to see the diagnosis.
///
/// The class selects the persisted `Diagnostic` code (`tool.execution_failed`
/// vs `tool.command_failed` vs `tool.policy_denied`), which is the only signal
/// both the TUI and desktop need to apply the shared
/// [`diagnostic_is_user_visible`](vtcode_commons::diagnostics::diagnostic_is_user_visible)
/// rule. [`ToolFailureClass::Routine`] is agent-internal evidence (preflight,
/// validation, retries); [`ToolFailureClass::Command`] backs a user-visible
/// command launch; [`ToolFailureClass::Policy`] needs user action on
/// permissions, policy, credentials, or sandbox configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ToolFailureClass {
    /// Agent-internal failure the model can retry or route around.
    #[default]
    Routine,
    /// A launched command failed; the user asked for this work.
    Command,
    /// Blocked by a safeguard the user must address.
    Policy,
}

/// Classify a structured tool error. Safeguard failures (policy, permission,
/// auth, sandbox, circuit, exhaustion, preflight markers) are
/// [`ToolFailureClass::Policy`]; launched commands are
/// [`ToolFailureClass::Command`]; malformed arguments and everything else are
/// [`ToolFailureClass::Routine`] since the model can correct and retry.
/// Whether a tool call launches user-direct execution work (a command run or
/// a code-execution run whose failure the user asked to see). Mirrors the
/// extras gate's command-output predicate so a failing launch never paints
/// stderr while hiding its diagnosis, or vice versa.
fn is_user_direct_launch(tool_name: &str, args: &Value) -> bool {
    tool_name == vtcode_core::config::constants::tools::EXECUTE_CODE
        || vtcode_core::tools::tool_intent::is_command_run_tool_call(tool_name, args)
}

/// Safeguard-denial markers shared by the error and output classifiers so a
/// denial stays Policy-visible no matter which path surfaces it.
const SAFEGUARD_MESSAGE_MARKERS: &[&str] = &[
    "policy",
    "permission denied",
    "operation not permitted",
    "authentication",
    "unauthorized",
    "forbidden",
    "circuit breaker",
    "sandbox",
    "safety validation",
];

fn message_indicates_safeguard(message: &str) -> bool {
    let message = without_path_tokens(&bounded_field(message).to_ascii_lowercase());
    let Some(marker) = SAFEGUARD_MESSAGE_MARKERS.iter().find(|marker| message.contains(**marker)) else {
        return false;
    };
    // Typed refusals (`SafeguardDenial`) never reach this matcher. A hit means
    // a producer without a typed kind, so surface it: when this stays quiet the
    // marker table can be deleted.
    tracing::debug!(
        target: "vtcode.turn.metrics",
        prose_fallback = "safeguard_markers",
        marker = *marker,
        "safeguard classified from message text"
    );
    true
}

/// Whether a failure's category is a policy or planning-workflow refusal.
///
/// This is intentionally category-based: both typed `SafeguardDenial`s and
/// message-inferred policy failures end autonomous continuation, because
/// repeating a refused action is futile. Callers that need to distinguish the
/// two must downcast the original `anyhow::Error` themselves.
pub(crate) fn is_policy_category_refusal(error: &ToolExecutionError) -> bool {
    matches!(error.category, ErrorCategory::PolicyViolation | ErrorCategory::PlanningPolicyViolation)
}

/// Drop path-like tokens before marker matching: a file named
/// `policy_facade.rs` or `sandbox/mod.rs` in an unrelated error (patch
/// context mismatch, missing file) is not a safeguard denial.
fn without_path_tokens(message: &str) -> String {
    message
        .split_whitespace()
        .filter(|token| {
            let core = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
            let core_without_trailing_dot = core.trim_end_matches('.');
            !(token.contains('/') || token.contains('\\') || core_without_trailing_dot.contains('.'))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether failure-like output carries a safeguard denial (markers or a
/// planning-workflow policy correction) in its conventional error carriers.
fn output_indicates_safeguard(output: &Value) -> bool {
    ["error", "message", "stderr"]
        .iter()
        .filter_map(|field| output.get(field).and_then(Value::as_str))
        .any(|text| {
            message_indicates_safeguard(text)
                || vtcode_core::tools::error_messages::agent_execution::preflight_policy_correction(text).is_some()
        })
}

pub(crate) fn classify_error_failure(tool_name: &str, args: &Value, error: &ToolExecutionError) -> ToolFailureClass {
    if is_safeguard_failure(error) {
        ToolFailureClass::Policy
    } else if is_user_direct_launch(tool_name, args) {
        ToolFailureClass::Command
    } else {
        ToolFailureClass::Routine
    }
}

/// Classify a completed execution with a failure-like result. A safeguard
/// denial surfacing in output stays [`ToolFailureClass::Policy`]; launched
/// commands are [`ToolFailureClass::Command`]; everything else (including
/// grep-style no-match results) is [`ToolFailureClass::Routine`].
pub(crate) fn classify_output_failure(tool_name: &str, args: &Value, output: &Value) -> ToolFailureClass {
    if output_indicates_safeguard(output) {
        ToolFailureClass::Policy
    } else if is_user_direct_launch(tool_name, args) {
        ToolFailureClass::Command
    } else {
        ToolFailureClass::Routine
    }
}

pub(super) fn output_mismatch(tool_name: &str, args: &Value, output: &Value) -> Option<MismatchKind> {
    use vtcode_core::tools::tool_intent::{ShellActivity, classify_shell_activity, shell_args_as_executed};

    let exit_code = output.get("exit_code").and_then(Value::as_i64);
    let executed = shell_args_as_executed(tool_name, args);
    classify_mismatch(&MismatchEvidence {
        exit_code,
        empty_search_no_match: is_grep_style_no_match(tool_name, args, output),
        verifier_failed: exit_code.is_some_and(|code| code != 0)
            && matches!(classify_shell_activity(tool_name, &executed), ShellActivity::Verification),
        ..Default::default()
    })
}

pub(super) fn error_mismatch(error: &ToolExecutionError) -> Option<MismatchKind> {
    classify_mismatch(&MismatchEvidence {
        patch_mismatch: error.patch_context_mismatch_path().is_some(),
        ..Default::default()
    })
}

/// Compose the model-facing next action for a policy denial.
///
/// The policy remedy is preserved. A tripped preflight circuit arms a
/// tool-free recovery pass, so the guidance must also state that tools are
/// disabled; otherwise it invites a tool call that cannot run.
pub(crate) fn policy_denial_next_action(correction: &str, circuit_tripped: bool, planning_active: bool) -> String {
    if !circuit_tripped {
        return correction.to_owned();
    }
    if planning_active {
        format!(
            "{correction} Tools are disabled for the next pass — synthesize exactly one complete <proposed_plan> from the evidence already gathered."
        )
    } else {
        format!(
            "{correction} Tools are disabled for the next pass — synthesize a plain-text response reporting the blocker to the user."
        )
    }
}

fn web_fetch_policy_guidance(error_message: &str) -> Option<(&'static str, &'static str)> {
    let lower = error_message.to_ascii_lowercase();
    let domain_boundary = [
        "domain",
        "allowlist",
        "whitelist",
        "private network",
        "local/private",
        "url is denied",
    ]
    .iter()
    .any(|marker| lower.contains(marker));

    if domain_boundary {
        return Some((
            "The URL was rejected by web_fetch's domain or network safety policy.",
            "Ask the user to approve the target domain or update web_fetch allowed_domains/mode, then retry only with an approved URL; do not bypass URL safety checks.",
        ));
    }

    let tool_boundary = [
        "tool denied by policy",
        "execution denied by policy",
        "tool policy",
        "permission denied",
    ]
    .iter()
    .any(|marker| lower.contains(marker));

    tool_boundary.then_some((
        "The web_fetch tool is denied by the active tool permission policy before URL validation.",
        "Request web_fetch approval or review the active web_fetch tool policy, then retry only after it is allowed; do not bypass policy or URL safety checks.",
    ))
}

/// Strip every "Tool preflight validation failed ..." layer that the kernel
/// and nested hops add, so callers prefix the root cause exactly once.
pub(crate) fn strip_preflight_prefixes<'a>(error: &'a str, tool_name: &str) -> &'a str {
    let tool_prefix = format!("Tool preflight validation failed for '{tool_name}': ");
    let mut inner = error.trim_start();
    while let Some(stripped) = inner
        .strip_prefix(tool_prefix.as_str())
        .or_else(|| inner.strip_prefix("Tool preflight validation failed: "))
    {
        inner = stripped.trim_start();
    }
    inner
}

/// Specific likely cause for a policy denial. The generic
/// "rejected by policy" line restates the summary and leaves the user
/// guessing what to change; name the mechanism the rejection itself
/// reported (session 20261202T043557Z: a backtick fence inside double
/// quotes, where the shell still substitutes).
fn policy_denial_likely_cause(error: &str) -> &'static str {
    let lowered = error.to_ascii_lowercase();
    if vtcode_core::tools::error_messages::agent_execution::is_planning_active_denial(error) {
        "Planning policy permits only recognized read-only command shapes, so this call was denied before execution."
    } else if lowered.contains("backtick") {
        "Backticks run as command substitution everywhere except inside single quotes (or a quoted heredoc body), including inside double quotes, so the pattern was read as dynamic expansion instead of literal text."
    } else if lowered.contains("$(") {
        "The command contains a `$()` command substitution, which the static-command policy rejects because it would run a nested command during expansion."
    } else {
        "The call was rejected before execution by the active planning or command security policy."
    }
}

pub(crate) fn deterministic_preflight_diagnosis(
    tool_name: &str,
    error: &str,
    circuit_tripped: bool,
    planning_active: bool,
) -> ToolFailureDiagnosis {
    let policy_correction = vtcode_core::tools::error_messages::agent_execution::preflight_policy_correction(error);
    // Derive the cause from the unbounded error so the marker that earned
    // the correction cannot be truncated away before it is classified.
    let policy_likely_cause = policy_correction.map(|_| policy_denial_likely_cause(error));
    let tool_name = bounded_field(tool_name);
    let error = bounded_field(error);
    let next_action = if let Some(correction) = policy_correction {
        policy_denial_next_action(correction, circuit_tripped, planning_active)
    } else if circuit_tripped {
        "Stop retrying this malformed call; tools are disabled for the next pass.".to_owned()
    } else {
        "Correct the arguments using the declared schema, then retry once.".to_owned()
    };
    // A policy rejection needs user action; malformed arguments are routine
    // agent-internal evidence the model corrects and retries.
    let failure_class = if policy_correction.is_some() {
        ToolFailureClass::Policy
    } else {
        ToolFailureClass::Routine
    };
    ToolFailureDiagnosis::new(
        format!(
            "Tool preflight validation failed for '{tool_name}': {}",
            strip_preflight_prefixes(&error, &tool_name)
        ),
        policy_likely_cause.unwrap_or(
            "The call was rejected before execution because its arguments or safety preflight were invalid.",
        ),
        next_action,
    )
    .with_failure_class(failure_class)
}

pub(crate) fn deterministic_output_diagnosis(tool_name: &str, args: &Value, output: &Value) -> ToolFailureDiagnosis {
    let grep_no_match = is_grep_style_no_match(tool_name, args, output);
    let tool_name = bounded_field(tool_name);
    let exit_code = output.get("exit_code").and_then(Value::as_i64);
    let stderr = first_text_field(
        output,
        &[
            "stderr",
            "stderr_preview",
            "error",
            "message",
            "critical_note",
            "warning",
        ],
    )
    .map(bounded_field);
    let output_text = first_text_field(output, &["output", "stdout", "preview", "content"]).map(bounded_field);
    let command = args
        .get("command")
        .and_then(Value::as_str)
        .or_else(|| args.get("cmd").and_then(Value::as_str))
        .or_else(|| output.get("command").and_then(Value::as_str))
        .map(bounded_field);

    let command_not_found = diagnostic_fields(output)
        .map(bounded_field)
        .map(|field| field.to_ascii_lowercase())
        .any(|field| field.contains("command not found"));

    let apply_patch_collision = command.as_deref().is_some_and(is_apply_patch_shell_collision_command)
        && (exit_code == Some(127) || command_not_found);

    // Both sides must agree: the zsh EQUALS stderr shape plus an `=`-leading
    // word in the issued command. Either side alone (a quoted separator next
    // to an unrelated failure, or an EQUALS-shaped line the command cannot
    // explain) keeps the generic guidance.
    let zsh_equals_expansion = stderr.as_deref().is_some_and(is_zsh_equals_not_found)
        && command.as_deref().is_some_and(has_equals_leading_word);

    let mismatch_kind = output_mismatch(&tool_name, args, output);

    let mut observed = match exit_code {
        Some(code) => format!("'{tool_name}' returned exit code {code}."),
        None => format!("'{tool_name}' returned a failure-like result."),
    };
    if let Some(command) = command.as_deref() {
        observed.push_str(" Command: ");
        observed.push_str(command);
        observed.push('.');
    }
    if let Some(stderr) = stderr.as_deref() {
        observed.push_str(" Stderr: ");
        observed.push_str(stderr);
    } else if let Some(output_text) = output_text.as_deref() {
        observed.push_str(" Output: ");
        observed.push_str(output_text);
    }

    let likely_cause = if grep_no_match {
        "The search command completed with no matching results; grep-style tools use exit code 1 for no matches."
    } else if apply_patch_collision {
        "`apply_patch` is not a shell binary; it is a core tool. The command was run via `exec_command` instead of calling the `apply_patch` tool."
    } else if zsh_equals_expansion {
        "zsh expands an unquoted `=...` word to a command path (EQUALS option), so the separator or argument was read as a command lookup instead of literal text."
    } else if exit_code == Some(127) || command_not_found {
        "The command or executable was not found in the runtime PATH."
    } else if exit_code.is_some() {
        "The command reported a non-zero exit status; the bounded output does not establish a more specific cause."
    } else {
        "The tool returned a failure-like result; the available evidence does not establish a more specific cause."
    };
    let next_action = if grep_no_match {
        "Treat this as an empty search result within the queried scope. Search again only for a new scope or question; otherwise continue the task."
    } else if apply_patch_collision {
        "Call the `apply_patch` tool with `input` containing the patch (run `search_tools` first if it is deferred); do not run `apply_patch` via `exec_command`."
    } else if zsh_equals_expansion {
        "Quote the `=`-leading word with single quotes (for example `echo '==='`), then retry."
    } else if exit_code == Some(127) || command_not_found {
        "Check the command name and PATH, then retry."
    } else if exit_code.is_some() {
        if is_aborted_grep_chain(command.as_deref(), output) {
            "A `grep` no-match (exit 1) aborts `&&` chains; later checks did not run and this does not establish they passed. Rerun remaining checks with `;` or append `|| true` to no-match searches."
        } else {
            "Inspect the reported error and retry with corrected arguments or a narrower scope."
        }
    } else {
        "Review the returned error and retry with corrected arguments."
    };

    let mut diagnosis =
        ToolFailureDiagnosis::new(observed, likely_cause, next_action).with_revision_guidance(mismatch_kind);
    diagnosis.no_matches = grep_no_match;
    diagnosis
}

pub(crate) fn deterministic_error_diagnosis(error: &ToolExecutionError, failure_kind: &str) -> ToolFailureDiagnosis {
    let tool_name = bounded_field(&error.tool_name);
    let failure_kind = bounded_field(failure_kind);
    let error_message = bounded_field(&error.message);
    let mut observed = format!(
        "The '{}' tool reported a {failure_kind} failure ({}): {}",
        tool_name,
        error.category.user_label(),
        error_message
    );
    // Surface the same actionable detail the TUI shows as its Details line.
    // Skipped when it merely repeats the message so the observation stays
    // deduplicated; `ToolFailureDiagnosis::new` still bounds the whole field.
    if let Some(detail) = error
        .original_error
        .as_deref()
        .map(str::trim)
        .filter(|detail| !detail.is_empty() && *detail != error.message.trim())
    {
        observed.push_str(" Detail: ");
        observed.push_str(&bounded_field(detail));
    }
    let mismatch_kind = error_mismatch(error);
    if error.is_redacted_patch_context() {
        return ToolFailureDiagnosis::new(
            observed,
            "The patch matches a redacted view of source, but the hidden content cannot be matched safely.",
            "Repeated reads will show the same redaction. Split the edit around the hidden line if possible; ask the user for help if it must change.",
        );
    }
    if error.edit_failure.is_some() {
        return ToolFailureDiagnosis::new(
            observed,
            "The literal source was absent or ambiguous at the selected matching level.",
            "Use edit_failure read/search arguments to locate current source, then correct the bounded edit or use anchored apply_patch. Do not retry unchanged input.",
        ).with_revision_guidance(mismatch_kind);
    }
    if error.patch_context_mismatch_path().is_some() {
        return ToolFailureDiagnosis::new(
            observed,
            "The patch context or deletion lines do not match the current file exactly.",
            "Use one fresh file read (1-200 lines) or single sed -n range of the affected path, then retry apply_patch with exact current context.",
        ).with_revision_guidance(mismatch_kind);
    }
    if error.is_exec_session_not_found() {
        return ToolFailureDiagnosis::new(
            observed,
            "The supplied exec session ID is absent from this runtime; this does not establish the command's outcome.",
            "Recover the exact session ID from the original response. If completion is recorded, reuse its output. Rerun only if fresh execution is still needed.",
        ).with_revision_guidance(mismatch_kind);
    }
    if let Some(correction) =
        vtcode_core::tools::error_messages::agent_execution::preflight_policy_correction(&error_message)
    {
        return ToolFailureDiagnosis::new(observed, policy_denial_likely_cause(&error_message), correction);
    }
    if error_message.contains("all requested code_search result categories are unavailable") {
        return ToolFailureDiagnosis::new(
            observed,
            "All requested code_search backends failed for this query/path combination.",
            "Do not retry the identical query/path. Drop file_types, broaden path, or use exec_command rg for literal text. Revise the hypothesis from the bounded evidence before retrying.",
        )
        .with_revision_guidance(mismatch_kind);
    }
    if matches!(error.tool_name.as_str(), tool_names::WEB_FETCH | tool_names::FETCH_URL)
        && matches!(
            error.category,
            ErrorCategory::PermissionDenied | ErrorCategory::PolicyViolation | ErrorCategory::PlanningPolicyViolation
        )
        && let Some((likely_cause, next_action)) = web_fetch_policy_guidance(&error_message)
    {
        return ToolFailureDiagnosis::new(observed, likely_cause, next_action);
    }
    let likely_cause = match error.category {
        ErrorCategory::Authentication => "The provider rejected the configured credentials or authentication state.",
        ErrorCategory::PermissionDenied | ErrorCategory::PolicyViolation | ErrorCategory::PlanningPolicyViolation => {
            "The requested tool action is blocked by the active permission or policy configuration."
        }
        ErrorCategory::CircuitOpen => "The tool circuit breaker is open after repeated failures.",
        ErrorCategory::InvalidParameters => "The supplied tool arguments do not match the required schema or values.",
        ErrorCategory::ResourceNotFound => "The requested file or resource was not found at the supplied location.",
        ErrorCategory::Timeout => "The operation exceeded its configured time limit.",
        ErrorCategory::Network | ErrorCategory::ServiceUnavailable | ErrorCategory::RateLimit => {
            "The external service or network was temporarily unavailable."
        }
        ErrorCategory::SandboxFailure => "The operation failed inside the execution sandbox.",
        ErrorCategory::ResourceExhausted => "A required runtime resource or quota was exhausted.",
        ErrorCategory::ToolNotFound => "The requested tool is not available in the current runtime.",
        ErrorCategory::Cancelled => "The operation was cancelled before it completed.",
        ErrorCategory::ExecutionError if is_safeguard_failure(error) => {
            "The requested tool action was blocked by an active policy, permission, authentication, or sandbox safeguard."
        }
        ErrorCategory::ExecutionError => {
            "The tool reported an execution error without enough evidence for a narrower cause."
        }
    };
    let next_action = match error.category {
        ErrorCategory::Authentication
        | ErrorCategory::PermissionDenied
        | ErrorCategory::PolicyViolation
        | ErrorCategory::PlanningPolicyViolation
        | ErrorCategory::CircuitOpen
        | ErrorCategory::SandboxFailure
        | ErrorCategory::ResourceExhausted => {
            "Review the active policy and permission configuration; do not bypass safeguards."
        }
        ErrorCategory::InvalidParameters | ErrorCategory::ToolNotFound => {
            "Correct the tool name or arguments using the declared schema, then retry once."
        }
        _ if is_preflight_failure(error) => {
            "Correct the arguments using the declared schema, then retry once; do not bypass safety checks."
        }
        _ if is_safeguard_failure(error) => {
            "Review the active policy and permission configuration; do not bypass safeguards."
        }
        ErrorCategory::ResourceNotFound => "Verify the requested path or resource, then retry with a valid target.",
        ErrorCategory::Timeout => "Inspect the bounded evidence and retry with a narrower scope or shorter operation.",
        ErrorCategory::Network | ErrorCategory::ServiceUnavailable | ErrorCategory::RateLimit => {
            "Inspect the bounded error and retry after the external service is available."
        }
        ErrorCategory::Cancelled => "Wait for a new turn and retry only if the requested operation is still needed.",
        ErrorCategory::ExecutionError => "Inspect the bounded error evidence and retry with corrected arguments.",
    };
    let diagnosis = ToolFailureDiagnosis::new(observed, likely_cause, next_action);
    if is_safeguard_failure(error) || error.category == ErrorCategory::Cancelled {
        diagnosis
    } else {
        diagnosis.with_revision_guidance(mismatch_kind)
    }
}

pub(super) fn is_policy_sensitive(category: ErrorCategory) -> bool {
    matches!(
        category,
        ErrorCategory::Authentication
            | ErrorCategory::PermissionDenied
            | ErrorCategory::PolicyViolation
            | ErrorCategory::PlanningPolicyViolation
            | ErrorCategory::CircuitOpen
            | ErrorCategory::SandboxFailure
            | ErrorCategory::ResourceExhausted
    )
}

pub(super) fn is_deterministic_only_error(error: &ToolExecutionError) -> bool {
    error.patch_failure.is_some()
        || error.category == ErrorCategory::Cancelled
        || error.is_exec_session_not_found()
        || is_safeguard_failure(error)
        || matches!(error.category, ErrorCategory::InvalidParameters | ErrorCategory::ToolNotFound)
}

fn is_safeguard_failure(error: &ToolExecutionError) -> bool {
    if is_policy_sensitive(error.category) || is_preflight_failure(error) {
        return true;
    }
    // Structured patch/edit failures are content mismatches, never denials.
    if error.patch_context_mismatch_path().is_some() {
        return false;
    }

    message_indicates_safeguard(&error.message)
}

pub(super) fn is_preflight_failure(error: &ToolExecutionError) -> bool {
    let message = bounded_field(&error.message).to_ascii_lowercase();
    ["preflight", "pre-flight", "command security check", "safety validation"]
        .iter()
        .any(|marker| message.contains(marker))
}

fn first_text_field<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| value.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .find(|text| !text.is_empty())
}

/// Session-891943 (events 618-619): a `grep` no-match (exit 1) as the first
/// segment of an `&&` chain aborts the chain, so later checks never run.
/// Diagnosis-only hint: the verdict stays failure-like; only the next action
/// changes. Deliberately narrow (exit 1, `&&`, grep/rg token, no stderr) so
/// real compound failures keep generic guidance.
fn is_aborted_grep_chain(command: Option<&str>, output: &Value) -> bool {
    let Some(cmd) = command else {
        return false;
    };
    if output.get("exit_code").and_then(Value::as_i64) != Some(1) {
        return false;
    }
    if !(cmd.contains("&&") && (cmd.contains("grep") || cmd.contains("rg "))) {
        return false;
    }
    first_text_field(output, &["stderr", "stderr_preview", "error", "message"]).is_none()
}

/// zsh EQUALS-expansion failure (session 20261202T043557Z: unquoted
/// `echo ===`): zsh resolves an unquoted `=...` word as a command path and
/// prints `zsh:<n>: <name> not found` with exit 1. A plain missing command
/// instead prints `zsh:<n>: command not found: <name>` with exit 127, so the
/// exclusion below is what keeps the two shapes apart.
fn is_zsh_equals_not_found(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("zsh:") && lower.contains("not found") && !lower.contains("command not found")
}

/// Whether `command` mentions a word starting with `=` (e.g. an unquoted
/// `===` separator). Word splitting strips quotes, so a quoted `'==='` also
/// matches here — the stderr side of the caller is what disambiguates, since
/// a properly quoted separator never produces the EQUALS failure shape.
/// `FOO=bar` assignments and `2>&1` plumbing do not start with `=`.
fn has_equals_leading_word(command: &str) -> bool {
    let is_trigger = |word: &str| word.len() > 1 && word.starts_with('=');
    shell_words::split(command)
        .map_or_else(|_| command.split_whitespace().any(is_trigger), |words| words.iter().any(|word| is_trigger(word)))
}

fn diagnostic_fields(value: &Value) -> impl Iterator<Item = &str> {
    [
        "stdout",
        "output",
        "preview",
        "content",
        "stderr",
        "stderr_preview",
        "error",
        "message",
        "critical_note",
        "warning",
        "hint",
    ]
    .into_iter()
    .filter_map(|key| value.get(key).and_then(Value::as_str))
    .map(str::trim)
    .filter(|text| !text.is_empty())
}
