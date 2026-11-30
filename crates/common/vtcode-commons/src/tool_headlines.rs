//! Shared tool-call headlines and transcript detail lines.
//!
//! Single home for the display phrases both transcript surfaces render — the
//! CLI (`src/agent/runloop/unified/tool_summary*`) and the desktop app
//! (`vtcode-desktop/src/desktop/transcript/`) — so a headline or skip list can
//! never drift between them. String-based by design (same contract as
//! [`crate::tracker_title`]): callers walk their own payload shapes and
//! converge here for the humanization, truncation, and fallback rules.
//!
//! Surface composition stays local: the CLI keeps its `(headline, used)`
//! dispatcher, `MCP ` prefix policy, and TUI renderers; the desktop keeps its
//! verb categories, single-line collapse, and GPUI renderers. Only the pure
//! phrase builders live here.

use std::borrow::Cow;
use std::path::Path;

use serde_json::Value;

use crate::formatting::{collapse_whitespace, truncate_middle, truncate_path_middle};
use crate::tool_types::tool_names;

/// First non-blank string under a single key, trimmed.
#[must_use]
pub fn lookup_string(args: &Value, key: &str) -> Option<String> {
    lookup_first_string(args, &[key])
}

/// First non-blank string under the given keys, trimmed.
///
/// Blank and mistyped values are skipped so a headline never phrases
/// whitespace: trimming here (not at each caller) keeps every describer
/// total over messy agent payloads.
#[must_use]
pub fn lookup_first_string(args: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .filter_map(|key| args.get(key).and_then(Value::as_str))
        .find_map(|text| {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
}

/// Display a path relative to the workspace root when it lies within it.
///
/// Returns the path unchanged when `workspace_root` is `None`, the path is
/// not absolute, or it does not lie within the root (including the
/// degenerate path-equals-root case, kept in its original form).
#[must_use]
pub fn relativize_to_workspace<'a>(path: &'a str, workspace_root: Option<&Path>) -> Cow<'a, str> {
    let Some(root) = workspace_root else {
        return Cow::Borrowed(path);
    };
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        if let Ok(rel) = candidate.strip_prefix(root) {
            if !rel.as_os_str().is_empty() {
                return Cow::Owned(rel.to_string_lossy().into_owned());
            }
        }
    }
    Cow::Borrowed(path)
}

/// Keys whose values are file-system paths, shown relative to the workspace.
#[must_use]
pub fn is_path_key(key: &str) -> bool {
    matches!(key, "path" | "file_path" | "filename" | "destination" | "source")
}

/// Humanize a parameter key (`timeout_secs` → `Timeout secs`).
///
/// Only the first letter is capitalized: detail lines read as labels, not
/// titles. Tool *names* take [`humanize_tool_name`] instead, which splits
/// word boundaries per word.
#[must_use]
pub fn humanize_key(key: &str) -> String {
    let replaced = key.replace('_', " ");
    if replaced.is_empty() {
        return replaced;
    }
    let mut chars = replaced.chars();
    let first = chars.next().unwrap_or_default();
    let mut result = first.to_uppercase().collect::<String>();
    result.push_str(&chars.collect::<String>());
    result
}

/// Human fallback for tool names the headline readers cannot phrase.
///
/// Strips MCP prefixes, then splits `snake_case` and `PascalCase`/`camelCase`
/// boundaries into capitalized words (`DiagramCommand` → `Diagram Command`,
/// `diagram_render` → `Diagram Render`). Only the first letter of each word
/// is touched, so acronyms (`MCP`) and versions (`v2`) survive. Never
/// returns blank: a name with no word characters falls back to itself.
#[must_use]
pub fn humanize_tool_name(tool_name: &str) -> String {
    let bare = strip_mcp_prefix(tool_name);
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut previous: Option<char> = None;
    // Single char walk, no slicing: `_` always breaks, and a new word starts
    // before an uppercase letter that follows a lowercase letter or digit.
    // Acronym runs (`MCPTool`) stay whole rather than guessing.
    for c in bare.chars() {
        if c == '_' {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        } else {
            let boundary = previous.is_some_and(|prev| c.is_uppercase() && (prev.is_lowercase() || prev.is_numeric()));
            if boundary && !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            current.push(c);
        }
        previous = Some(c);
    }
    if !current.is_empty() {
        words.push(current);
    }
    if words.is_empty() {
        return tool_name.to_string();
    }
    for word in &mut words {
        // Only the first letter is touched, so acronyms (`MCP`) and versions
        // (`v2`) survive; the rest keeps its original casing.
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            let mut pretty = first.to_uppercase().collect::<String>();
            pretty.push_str(chars.as_str());
            *word = pretty;
        }
    }
    words.join(" ")
}

/// Bare tool name from an MCP-qualified one (`None` for non-MCP names).
///
/// Accepts the `mcp__server__tool`, `mcp::provider::tool`, and legacy
/// `mcp_tool` spellings. Canonical MCP name parser — do not fork the
/// prefix/segment handling per call site, so every surface labels the same
/// tool identically. Surfaces that drop the prefix unconditionally take
/// [`strip_mcp_prefix`] instead.
#[must_use]
pub fn mcp_tool_display_name(tool_name: &str) -> Option<&str> {
    if tool_name.starts_with("mcp__") {
        return Some(tool_name.split("__").last().unwrap_or(tool_name));
    }
    if tool_name.starts_with("mcp::") {
        return Some(tool_name.split("::").last().unwrap_or(tool_name));
    }
    if let Some(rest) = tool_name.strip_prefix("mcp_") {
        return Some(rest);
    }
    None
}

/// MCP prefixes stripped, or the name itself when it carries none.
///
/// Total form of [`mcp_tool_display_name`] for surfaces that never show the
/// prefix. The legacy single-underscore arm runs last, so it cannot misfire
/// on the qualified `mcp__` form.
#[must_use]
pub fn strip_mcp_prefix(tool_name: &str) -> &str {
    mcp_tool_display_name(tool_name).unwrap_or(tool_name)
}

/// Raw content keys too verbose for a summary row (commands, file bodies).
#[must_use]
pub fn is_verbose_key(key: &str) -> bool {
    matches!(
        key,
        "command"
            | "raw_command"
            | "bash_command"
            | "cmd"
            | "old_str"
            | "new_str"
            | "content"
            | "new_content"
            | "text"
            | "patch"
            | "code"
    )
}

/// Whether `text` is an accepted query alias for this tool rather than a body.
///
/// `code_search` phrases `text` as a last-resort query alias, so an
/// unconsumed `text` value shows instead of hiding as verbose content;
/// everywhere else (edits, unknown tools) `text` stays a hidden body.
fn text_is_search_query(tool_name: &str, key: &str) -> bool {
    key == "text" && strip_mcp_prefix(tool_name) == tool_names::CODE_SEARCH
}

/// Parameter keys that are infrastructure/plumbing noise, omitted from the
/// human-facing summary. Session plumbing (`session_id`, `chars`, wait
/// deadlines) is not noise: [`exec_session_param_detail`] folds it into one
/// identity row instead. Search strings (`query`) are content, never
/// plumbing: they hide only when the headline consumed them.
#[must_use]
pub fn is_noise_param(key: &str) -> bool {
    matches!(
        key,
        // Timeouts and size limits
        "timeout_secs"
            | "timeout"
            | "max_bytes"
            | "max_matches"
            // Search plumbing
            | "debug_query"
            | "strictness"
            | "case_sensitive"
            | "literal"
            | "context_lines"
            // Execution plumbing
            | "shell"
            | "login"
            | "tty"
            | "sandbox_permissions"
            | "additional_permissions"
            | "justification"
            | "prefix_rule"
            | "workdir"
            | "cwd"
            | "language"
            | "spool_path"
            // Tool identity / routing
            | "type"
            | "tool_call_id"
            | "call_type"
            // Redundant with summary headline (e.g., "Read file" already implies action=read)
            | "action"
            // Output caps, same plumbing class as the size limits above.
            | "max_output_tokens"
            | "max_tokens"
    )
}

/// Human `Key: value` lines for the arguments a headline does not consume.
///
/// Verbose content keys, plumbing noise, and the caller-supplied `skipped`
/// keys (headline-consumed) stay out; strings truncate to 60 columns, paths
/// relativize against the workspace, lists summarize to two items, and only
/// `true` flags and non-zero numbers render. Key order follows
/// `serde_json::Map` iteration. An empty `skipped` slice shows every
/// displayable key — no separate include-all flag needed. `tool_name` (MCP
/// prefixes accepted) decides the `text` exemption below.
#[must_use]
pub fn collect_param_details(
    tool_name: &str,
    args: &Value,
    skipped: &[&str],
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let mut details = Vec::new();
    let Some(map) = args.as_object() else {
        return details;
    };
    for (key, value) in map {
        let verbose_hidden = is_verbose_key(key) && !text_is_search_query(tool_name, key);
        if is_noise_param(key) || verbose_hidden || skipped.contains(&key.as_str()) {
            continue;
        }
        match value {
            Value::String(s) if !s.is_empty() => {
                // Render file-system path values relative to the workspace root.
                let display: Cow<'_, str> = if is_path_key(key) {
                    relativize_to_workspace(s, workspace_root)
                } else {
                    Cow::Borrowed(s.as_str())
                };
                details.push(format!("{}: {}", humanize_key(key), truncate_middle(&display, 60)))
            }
            Value::Bool(true) => {
                details.push(humanize_key(key));
            }
            Value::Array(items) => {
                let strings: Vec<String> =
                    items.iter().filter_map(|item| item.as_str().map(|s| s.to_string())).collect();
                if !strings.is_empty() {
                    details.push(format!("{}: {}", humanize_key(key), summarize_list(&strings)));
                }
            }
            Value::Number(num) => {
                // Skip zero-valued numbers — they are defaults and add no information.
                if num.as_f64().is_some_and(|n| n == 0.0) {
                    continue;
                }
                details.push(format!("{}: {}", humanize_key(key), num));
            }
            _ => {}
        }
    }
    details
}

/// One row for an exec-session follow-up: session identity plus an explicit
/// wait deadline.
///
/// Output-token caps, yield windows, and the raw stdin payload are
/// deliberately dropped: the model receives the arguments unchanged, and the
/// reader only needs the session at a glance. Returns `None` when the call
/// carries neither, so non-session tools keep their normal detail rows.
#[must_use]
pub fn exec_session_param_detail(args: &Value) -> Option<String> {
    let session = lookup_string(args, "session_id").map(|id| format!("Session {id}"));
    let wait = ["wait_timeout_seconds", "timeout_seconds"]
        .iter()
        .find_map(|key| args.get(key).and_then(Value::as_u64))
        .filter(|secs| *secs > 0)
        .map(|secs| format!("wait up to {secs}s"));

    let parts = [session, wait].into_iter().flatten().collect::<Vec<_>>();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

mod descriptors;
pub use descriptors::{
    COMPUTER_USE_RUNNING_STATUS_PREFIX, describe_code_search, describe_computer_use, describe_fetch_action,
    describe_grep_file, describe_list_files, status_is_computer_use_running, summarize_list,
};

/// Exact flag tokens that introduce an inline script for a runner.
/// Token-exact (not substring) so `grep -c` / `--code-review` never match.
const SCRIPT_RUNNER_FLAGS: &[&str] = &["-c", "-e", "--code"];

/// Program-only label for callers that intentionally hide arguments.
///
/// User-visible `Ran …` surfaces use [`command_headline_with_args`] instead so
/// the transcript identifies what was actually executed.
///
/// Multi-line commands preview their first non-empty line; long commands
/// are head-truncated at a word boundary with a trailing ellipsis. The
/// mid-string ellipsis of `truncate_middle` is avoided on purpose: cutting
/// `checkpoints/turn_1032` into `tur…ool_calls` reads as a rendering bug.
///
/// When the first line is only a script-runner prefix (`python3 -c "`,
/// bare `python3 -c`, or an unclosed quote on a `-c`/`-e`/`--code` runner),
/// the following lines are folded in so the header shows real script content
/// (`python3 -c "import json …`) instead of a dangling `python3 -c "`.
#[must_use]
pub fn preview_command(command: &str, max_len: usize) -> String {
    if max_len == 0 {
        return String::new();
    }
    let lines: Vec<&str> = command.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let Some((first, rest)) = lines.split_first() else {
        return String::new();
    };
    let mut first_line = collapse_whitespace(first);
    if is_script_prefix_only(&first_line) && !rest.is_empty() {
        // Bounded: only fold enough continuation lines to fill the preview
        // budget instead of materializing a 100-line script into one String.
        let need = max_len.saturating_sub(first_line.chars().count()).saturating_add(16);
        let mut rest_parts = Vec::new();
        let mut rest_len = 0usize;
        for line in rest {
            let collapsed = collapse_whitespace(line);
            if collapsed.is_empty() {
                continue;
            }
            rest_len += collapsed.chars().count() + 1;
            rest_parts.push(collapsed);
            if rest_len >= need {
                break;
            }
        }
        if !rest_parts.is_empty() {
            let rest = rest_parts.join(" ");
            if first_line.ends_with('"') || first_line.ends_with('\'') {
                // `python3 -c "` + `import json` -> `python3 -c "import json`
                // (no extra space: the newline after the opening quote is
                // insignificant, and `collapse_whitespace` would leave a
                // distracting `" import` gap).
                first_line.push_str(&rest);
            } else {
                first_line.push(' ');
                first_line.push_str(&rest);
            }
        }
    }
    if first_line.chars().count() <= max_len {
        return first_line;
    }

    let budget = max_len.saturating_sub(1);
    let mut head: String = first_line.chars().take(budget).collect();
    if let Some(last_space) = head.rfind(char::is_whitespace) {
        // Only honor the word boundary when it keeps at least half the budget,
        // so a late first space does not collapse the preview to almost nothing.
        if last_space >= budget / 2 {
            head.truncate(last_space);
        }
    }
    format!("{}…", head.trim_end())
}

/// Full-length variant of [`preview_command`] for transcript surfaces.
///
/// Keeps the first-line selection and script-runner prefix folding (so
/// `python3 -c "` still pulls in script content) but applies no length cap:
/// the selected line shows in full, with viewport-aware wrapping owning the
/// overflow instead of a `…` truncation.
#[must_use]
pub fn preview_full_command(command: &str) -> String {
    preview_command(command, usize::MAX)
}

/// Command text for user-visible `Ran …` rows, arguments included.
///
/// Reuses [`preview_full_command`] so script-runner prefixes (for example
/// `python3 -c "`) still fold into readable content. Unlike
/// [`compact_command_headline`], this keeps every argument of the first
/// command: users must be able to tell what was actually executed from the
/// transcript, not only which program was launched.
#[must_use]
pub fn command_headline_with_args(command: &str) -> String {
    let full = preview_full_command(command);
    let collapsed = collapse_whitespace(&full);
    if collapsed.is_empty() {
        "command".to_string()
    } else {
        collapsed
    }
}

/// Single-line variant of [`command_headline_with_args`] for one-row slots
/// (desktop titles and compact activity rows). Both ends survive truncation
/// so a long command still exposes its distinguishing arguments.
#[must_use]
pub fn command_headline_single_line(command: &str, max_len: usize) -> String {
    truncate_middle(&command_headline_with_args(command), max_len)
}

/// Whether `program` names a known inline-script runner (`python3`, `bash`,
/// `node`, …). Compared against the path basename so `/usr/bin/python3` and
/// Windows-style `C:\Python\python.exe` both match, keeping the check
/// token-exact instead of substring-based.
fn is_script_runner_program(program: &str) -> bool {
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program).to_ascii_lowercase();
    base.starts_with("python")
        || matches!(
            base.as_str(),
            "bash" | "sh" | "zsh" | "node" | "ruby" | "perl" | "php" | "deno" | "bun" | "pwsh" | "powershell"
        )
}

/// Whether the first preview line is just a script-runner prefix with no
/// usable script content (e.g. `python3 -c "` or bare `python3 -c`).
///
/// Rendering such a prefix alone reads as broken (`• Ran python3 -c "`).
/// Token-exact on both program and flag so `grep -c`, `grep -e`, and
/// `--code-review` never match. Unclosed quoting is detected with the
/// canonical `shell_words` parser (not raw `'` counting) so contractions
/// inside a balanced script (`python3 -c "don't …"`) do not misfire.
fn is_script_prefix_only(first_line: &str) -> bool {
    let mut tokens = first_line.split_whitespace();
    let Some(program) = tokens.next() else {
        return false;
    };
    if !is_script_runner_program(program) {
        return false;
    }
    if !tokens.clone().any(|token| SCRIPT_RUNNER_FLAGS.contains(&token)) {
        return false;
    }
    // Bare flag with no script yet: `python3 -c`.
    let token_count = 1 + tokens.clone().count();
    if token_count == 2 {
        return true;
    }
    // Unclosed quoting means the script continues on later lines, e.g.
    // `python3 -c "` or `python3 -c "import json`.
    shell_words::split(first_line).is_err()
}

/// Session follow-up labels that coalesce into one transcript row per run.
///
/// Both surfaces (CLI renderer, desktop app) collapse consecutive polls and
/// waits for one session; matching on these consts (never retyped literals)
/// keeps the run predicate and the row titles in agreement by construction.
pub const WAIT_FOR_COMMAND_SESSION: &str = "Wait for command session";
pub const READ_COMMAND_SESSION: &str = "Read command session";

/// Action-aware label for `command_session_internal` follow-up calls.
///
/// Canonical home of the session labels: `vtcode-core` re-exports this, and
/// transcript surfaces call it directly. Launches take `Run command` /
/// `Run code`; callers that phrase launches from the command itself (rather
/// than a generic label) resolve [`crate::tool_intent::command_session_action`]
/// first and skip the `run` action.
#[must_use]
pub fn unified_exec_action_label(args: &Value) -> &'static str {
    let action = crate::tool_intent::command_session_action(args).unwrap_or("run");
    if action.eq_ignore_ascii_case("run") {
        "Run command"
    } else if action.eq_ignore_ascii_case("write") {
        "Send command input"
    } else if action.eq_ignore_ascii_case("poll") {
        READ_COMMAND_SESSION
    } else if action.eq_ignore_ascii_case("wait") {
        WAIT_FOR_COMMAND_SESSION
    } else if action.eq_ignore_ascii_case("continue") {
        "Continue command session"
    } else if action.eq_ignore_ascii_case("inspect") {
        "Inspect command output"
    } else if action.eq_ignore_ascii_case("list") {
        "List command sessions"
    } else if action.eq_ignore_ascii_case("close") {
        "Close command session"
    } else if action.eq_ignore_ascii_case("code") {
        "Run code"
    } else {
        "Exec action"
    }
}

/// Verb-led running callout for any tool call (`Read main.rs`, `Ran cargo
/// check`): the surface-neutral form of the headline an already-running
/// call shows so the live status agrees with the completed summary row.
///
/// Falls back to the prettified tool name ([`humanize_tool_name`]) when the
/// call has no ownable headline — never a raw identifier. `command` preview:
/// compact executable and file target, matching the completed-row preview.
/// `workspace_root` relativizes `list_files` and
/// `grep_file` path headlines exactly as those describers do.
#[must_use]
pub fn verb_callout_headline(tool_name: &str, args: &Value, workspace_root: Option<&Path>) -> String {
    let name = strip_mcp_prefix(tool_name);
    // Session follow-ups take the action-aware label first; a `run` launch
    // falls through to the argument gist (the command itself).
    if let Some(label) = session_followup_title(name, args) {
        return label;
    }
    if name == tool_names::LIST_FILES {
        if let Some((title, _)) = describe_list_files(args, workspace_root) {
            return title;
        }
    } else if name == tool_names::GREP_FILE {
        if let Some((title, _)) = describe_grep_file(args, workspace_root) {
            return title;
        }
    } else if name == tool_names::COMPUTER_USE {
        let (title, _) = describe_computer_use(args);
        return title;
    }
    match name {
        tool_names::READ_FILE
        | tool_names::READ_PTY_SESSION
        | tool_names::WEB_FETCH
        | tool_names::FETCH_URL
        | tool_names::FETCH
        | tool_names::GET_ERRORS
        | tool_names::LIST_FILES => {
            if let Some(base) = headline_basename(args) {
                return format!("Read {base}");
            }
            if lookup_first_string(args, &["url"]).is_some() {
                let (title, _) = describe_fetch_action(args);
                return title;
            }
        }
        tool_names::EDIT_FILE
        | tool_names::WRITE_FILE
        | tool_names::CREATE_FILE
        | tool_names::DELETE_FILE
        | tool_names::APPLY_PATCH
        | tool_names::SEARCH_REPLACE => {
            if let Some(base) = headline_basename(args) {
                return format!("Edited {base}");
            }
        }
        tool_names::EXEC_COMMAND
        | tool_names::RUN_PTY_CMD
        | tool_names::CREATE_PTY_SESSION
        | tool_names::SHELL
        | tool_names::BASH_ALIAS => {
            if let Some(command) = command_text(args) {
                return format!("Ran {}", command_headline_with_args(&command));
            }
        }
        tool_names::CODE_SEARCH | tool_names::GREP | tool_names::GREP_FILE => {
            if let Some((title, _)) = search_headline(name, args) {
                return title;
            }
        }
        tool_names::UNIFIED_EXEC => {
            let action = crate::tool_intent::command_session_action(args).unwrap_or("run");
            if !action.eq_ignore_ascii_case("run") {
                return unified_exec_action_label(args).to_string();
            }
            if let Some(command) = command_text(args) {
                return format!("Ran {}", command_headline_with_args(&command));
            }
        }
        tool_names::UNIFIED_FILE => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("read");
            if action.eq_ignore_ascii_case("read") {
                if let Some(base) = headline_basename(args) {
                    return format!("Read {base}");
                }
            } else if ["write", "edit", "patch", "delete", "move", "copy"]
                .iter()
                .any(|known| action.eq_ignore_ascii_case(known))
                && let Some(base) = headline_basename(args)
            {
                return format!("Edited {base}");
            }
        }
        _ => {}
    }
    humanize_tool_name(tool_name)
}

/// Action-aware title for session follow-up calls; `None` falls through to the
/// argument gist (`run` launches show the command text instead).
#[must_use]
pub fn session_followup_title(name: &str, args: &Value) -> Option<String> {
    match name {
        tool_names::SEND_PTY_INPUT => Some("Send command input".to_string()),
        tool_names::READ_PTY_SESSION => Some(READ_COMMAND_SESSION.to_string()),
        tool_names::WRITE_STDIN => Some(write_stdin_action_label(args).to_string()),
        tool_names::UNIFIED_EXEC => {
            let action = crate::tool_intent::command_session_action(args).unwrap_or("run");
            (!action.eq_ignore_ascii_case("run")).then(|| unified_exec_action_label(args).to_string())
        }
        _ => None,
    }
}

/// Present-continuous activity for a tool that is currently running.
///
/// `callout` is the full shimmer phrase (`Updating task tracker`), `object`
/// is its noun portion for framing such as `Starting <object>...`. Both are
/// English, like the completed-row headlines in this module; surfaces do not
/// re-phrase them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct ToolActivity {
    label: String,
    object: String,
}

impl ToolActivity {
    /// Full running phrase, e.g. `Updating task tracker`.
    #[must_use]
    pub fn callout(&self) -> String {
        self.label.clone()
    }

    /// Noun portion of the phrase, e.g. `task tracker`.
    #[must_use]
    pub fn object(&self) -> &str {
        &self.object
    }
}

fn activity(verb: &'static str, object: impl Into<String>) -> ToolActivity {
    let object = object.into();
    let label = if object.is_empty() {
        verb.to_string()
    } else {
        format!("{verb} {object}")
    };
    ToolActivity { label, object }
}

fn command_activity(args: &Value, noun: &'static str, code: bool) -> ToolActivity {
    let text = if code {
        command_text(args).or_else(|| lookup_string(args, "code"))
    } else {
        command_text(args)
    };
    if let Some(text) = text {
        activity("Running", format!("{noun}: {}", command_headline_with_args(&text)))
    } else {
        activity("Running", noun)
    }
}

fn edit_activity(verb: &'static str, args: &Value) -> ToolActivity {
    activity(verb, headline_basename(args).unwrap_or_else(|| "file".to_string()))
}

fn session_activity_object(label: &str) -> &'static str {
    if label.contains("command input") {
        "command input"
    } else if label.contains("command output") {
        "command output"
    } else {
        "command session"
    }
}

/// Verb-led activity for a running tool call (`Updating task tracker`,
/// `Running command: cargo check`).
///
/// The present-continuous counterpart of [`verb_callout_headline`], which
/// stays past-tense for completed rows. Known tools get an action-aware verb
/// (`task_tracker` create vs list, unified dispatchers by `action`); unknown
/// tools fall back to `Running <humanize_tool_name>` so a raw identifier
/// never reaches the shimmer. MCP prefixes are stripped by the same
/// canonical helper every other headline uses.
pub fn tool_activity(tool_name: &str, args: &Value, workspace_root: Option<&Path>) -> ToolActivity {
    let name = strip_mcp_prefix(tool_name);
    // Session follow-ups keep their canonical action-aware labels.
    if let Some(label) = session_followup_title(name, args) {
        return ToolActivity {
            object: session_activity_object(&label).to_string(),
            label,
        };
    }
    match name {
        tool_names::TASK_TRACKER => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("update");
            if action.eq_ignore_ascii_case("create") {
                activity("Creating", "task tracker")
            } else if action.eq_ignore_ascii_case("list") {
                activity("Reading", "task tracker")
            } else {
                activity("Updating", "task tracker")
            }
        }
        tool_names::EXEC_COMMAND
        | tool_names::RUN_PTY_CMD
        | tool_names::CREATE_PTY_SESSION
        | tool_names::SHELL
        | tool_names::BASH_ALIAS => command_activity(args, "command", false),
        tool_names::EXECUTE_CODE => command_activity(args, "code", true),
        tool_names::READ_FILE | tool_names::READ_PTY_SESSION | tool_names::GET_ERRORS => {
            activity("Reading", headline_basename(args).unwrap_or_else(|| "file".to_string()))
        }
        tool_names::WEB_FETCH | tool_names::FETCH_URL | tool_names::FETCH => {
            if let Some(url) = lookup_string(args, "url") {
                activity("Fetching", collapse_whitespace(&url))
            } else {
                activity("Fetching", "URL")
            }
        }
        tool_names::EDIT_FILE => edit_activity("Editing", args),
        tool_names::WRITE_FILE => edit_activity("Writing", args),
        tool_names::CREATE_FILE | tool_names::MOVE_FILE | tool_names::COPY_FILE => edit_activity("Creating", args),
        tool_names::DELETE_FILE => edit_activity("Deleting", args),
        tool_names::APPLY_PATCH => edit_activity("Patching", args),
        tool_names::SEARCH_REPLACE => edit_activity("Searching and replacing in", args),
        tool_names::CODE_SEARCH | tool_names::GREP | tool_names::GREP_FILE => {
            if let Some((title, _)) = search_headline(name, args) {
                activity("Searching", title.strip_prefix("Search ").unwrap_or(&title))
            } else {
                activity("Searching", "code")
            }
        }
        tool_names::LIST_FILES => {
            if let Some((title, _)) = describe_list_files(args, workspace_root) {
                activity("Listing", title.strip_prefix("List ").unwrap_or(&title))
            } else {
                activity("Listing", "files")
            }
        }
        tool_names::COMPUTER_USE => {
            let (title, _) = describe_computer_use(args);
            if let Some(task) = title.strip_prefix("Computer use: ") {
                activity("Running", format!("Computer use: {task}"))
            } else {
                activity("Running", "computer use")
            }
        }
        tool_names::UNIFIED_EXEC => {
            // `run`/`code` launches carry the command gist; other actions
            // were already labelled by `session_followup_title` above.
            let code = crate::tool_intent::command_session_action(args).is_some_and(|a| a.eq_ignore_ascii_case("code"));
            command_activity(args, if code { "code" } else { "command" }, code)
        }
        tool_names::UNIFIED_FILE => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("read");
            let mapped = if action.eq_ignore_ascii_case("read") {
                tool_names::READ_FILE
            } else if action.eq_ignore_ascii_case("write") {
                tool_names::WRITE_FILE
            } else if action.eq_ignore_ascii_case("edit") {
                tool_names::EDIT_FILE
            } else if action.eq_ignore_ascii_case("patch") || action == tool_names::APPLY_PATCH {
                tool_names::APPLY_PATCH
            } else if action.eq_ignore_ascii_case("delete") {
                tool_names::DELETE_FILE
            } else if action.eq_ignore_ascii_case("move") {
                tool_names::MOVE_FILE
            } else if action.eq_ignore_ascii_case("copy") {
                tool_names::COPY_FILE
            } else {
                return activity("Running", "file operation");
            };
            tool_activity(mapped, args, workspace_root)
        }
        _ => activity("Running", humanize_tool_name(tool_name)),
    }
}

/// Search headline per tool: `code_search` takes the shared describer;
/// anything else phrases a file search over the first of pattern/query.
#[must_use]
pub fn search_headline(name: &str, args: &Value) -> Option<(String, &'static [&'static str])> {
    if name == tool_names::CODE_SEARCH {
        return describe_code_search(args);
    }
    for key in ["pattern", "query"] {
        if let Some(pattern) = lookup_string(args, key) {
            let keys: &'static [&'static str] = if key == "pattern" { &["pattern"] } else { &["query"] };
            return Some((format!("Search files for {}", truncate_middle(&pattern, 40)), keys));
        }
    }
    None
}

/// Basename of the path argument, in service display order.
fn headline_basename(args: &Value) -> Option<String> {
    lookup_first_string(args, &["path", "file_path", "filepath", "target_path"])
        .as_deref()
        .and_then(|path| path.split(['/', '\\']).rfind(|segment| !segment.is_empty()))
        .map(str::to_string)
}

/// Full command text from a launch's string or argument-array form.
#[must_use]
pub fn command_text(args: &Value) -> Option<String> {
    let text = if let Some(text) = ["command", "cmd", "raw_command", "bash_command"]
        .iter()
        .filter_map(|key| args.get(key).and_then(Value::as_str))
        .find(|text| !text.trim().is_empty())
    {
        text.to_owned()
    } else {
        let parts: Vec<&str> = args.get("command")?.as_array()?.iter().filter_map(Value::as_str).collect();
        if parts.iter().all(|part| part.trim().is_empty()) {
            return None;
        }
        let joined = shell_words::join(parts);
        (!joined.trim().is_empty()).then_some(joined)?
    };
    Some(text)
}

/// A quiet command headline that never exposes the full shell expression.
#[must_use]
pub fn compact_command_headline(command: &str) -> String {
    let line = command.lines().next().unwrap_or_default().trim();
    let words = shell_words::split(line).unwrap_or_default();
    let program = words
        .first()
        .map(String::as_str)
        .or_else(|| line.split_whitespace().next())
        .unwrap_or("command");
    let first_word = program;
    let first_program = first_word.split(['|', '&', ';', '<', '>']).next().unwrap_or("command");
    let program = first_program
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or("command");
    if first_word.len() != first_program.len() {
        return program.to_string();
    }
    let target = words
        .iter()
        .skip(1)
        .take_while(|word| !word.contains(['|', '&', ';', '<', '>']))
        .filter(|word| !word.starts_with('-'))
        .find_map(|word| {
            let base = word.rsplit(['/', '\\']).next()?;
            (base.contains('.')
                && !base.starts_with('.')
                && !base.ends_with('.')
                && base.chars().all(|ch| ch.is_alphanumeric() || matches!(ch, '.' | '_' | '-')))
            .then_some(base)
        });
    target.map_or_else(|| program.to_string(), |target| format!("{program} {target}"))
}
/// otherwise input sniffing decides send vs read so pure waits never
/// misrender as sends.
#[must_use]
pub fn write_stdin_action_label(args: &Value) -> &'static str {
    if let Some(action) = args.get("action").and_then(Value::as_str) {
        if action.eq_ignore_ascii_case("wait") {
            return WAIT_FOR_COMMAND_SESSION;
        }
        if action.eq_ignore_ascii_case("poll") {
            return READ_COMMAND_SESSION;
        }
        if action.eq_ignore_ascii_case("inspect") {
            return "Inspect command output";
        }
        if action.eq_ignore_ascii_case("close") {
            return "Close command session";
        }
        if action.eq_ignore_ascii_case("terminate") {
            return "Terminate command session";
        }
        if action.eq_ignore_ascii_case("write") {
            // Match `write_stdin_dispatch`: explicit write with empty/missing
            // input polls instead of sending, so label it as a read.
            return if has_session_input(args) {
                "Send command input"
            } else {
                READ_COMMAND_SESSION
            };
        }
    }
    if has_session_input(args) {
        "Send command input"
    } else {
        // A session_id-only follow-up polls output; calling it "Send" misleads
        // (screenshot 2026-10-02: pure waits rendered as sends).
        READ_COMMAND_SESSION
    }
}

/// Whether the call carries a non-empty stdin payload under the input keys.
#[must_use]
pub fn has_session_input(args: &Value) -> bool {
    ["chars", "input", "text"]
        .iter()
        .any(|key| args.get(key).and_then(Value::as_str).is_some_and(|s| !s.is_empty()))
}

/// Whether a harness event belongs in the user-visible transcript.
///
/// Routine telemetry — latency records, lifecycle starts and passes,
/// per-turn snapshots, delegation observations, mailbox plumbing — stays out:
/// the transcript is a conversation surface, and the canonical event still
/// carries the complete evidence for forensics. Failures, blocks, losses
/// (including an expired undelivered mailbox message), recoveries, rewinds,
/// background completions, and limit grants stay: the user can act on them.
/// Exhaustive on purpose — a new `HarnessEventKind` must make a conscious
/// display choice here at compile time instead of silently inheriting
/// visibility.
///
/// Conversational surfaces (CLI transcript, desktop transcript) filter
/// through this; forensic surfaces (log viewers, event exports) keep the
/// complete stream.
pub use vtcode_exec_events::harness_is_user_visible;

mod session_poll;

pub use session_poll::{SessionPollKey, poll_run_tick, session_poll_key};

#[cfg(test)]
mod tests;
