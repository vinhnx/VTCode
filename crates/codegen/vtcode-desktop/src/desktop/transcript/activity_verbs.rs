//! Verb categories and titles for tool rows.
//!
//! A category is assigned once at projection from the typed event details and
//! never changes afterwards. Group headers read the rows themselves
//! (`activity_digest`), so no counter can drift from the rows' states.

use std::borrow::Cow;
use std::path::Path;

use vtcode_commons::activity_summary::{attempted_verb, live_verb};
use vtcode_commons::tool_headlines::{
    describe_computer_use, describe_grep_file, describe_list_files, search_headline, session_followup_title,
    strip_mcp_prefix, verb_callout_headline,
};
use vtcode_commons::tool_intent::{command_session_action, file_operation_action};
use vtcode_exec_events::{ThreadItemDetails, ToolInvocationItem};

use super::ActivityState;

/// Coarse verb for one tool row, driving the group summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolCategory {
    Read,
    Edit,
    Run,
    Search,
    Tracker,
    Other,
}

impl ToolCategory {
    /// Classify a tool item from its event details. Returns `None` for rows
    /// that carry no classifiable action of their own: follow-up output
    /// (which shares its invocation's id and keeps that row's category) and
    /// non-tool variants.
    ///
    /// The tool-name mapping mirrors the service-side `tool_action_label`
    /// (`vtcode-core/src/tools/registry/labels.rs`) at summary granularity.
    /// Canonical names are matched literally against
    /// `vtcode-config/src/constants/tools.rs`; unknown names — including
    /// future tools — fall through to `Other`, so a registry addition can
    /// never break the summary.
    pub(crate) fn from_details(details: &ThreadItemDetails) -> Option<Self> {
        let category = match details {
            ThreadItemDetails::CommandExecution(_) => Self::Run,
            ThreadItemDetails::WebSearch(_) => Self::Search,
            ThreadItemDetails::McpToolCall(_) | ThreadItemDetails::Harness(_) | ThreadItemDetails::Error(_) => {
                Self::Other
            }
            ThreadItemDetails::ToolInvocation(tool) => Self::from_tool_name(&tool.tool_name, tool.arguments.as_ref()),
            ThreadItemDetails::ToolOutput(_)
            | ThreadItemDetails::AgentMessage(_)
            | ThreadItemDetails::UserMessage(_)
            | ThreadItemDetails::Plan(_)
            | ThreadItemDetails::Reasoning(_)
            | ThreadItemDetails::Decision(_)
            | ThreadItemDetails::FileChange(_) => return None,
        };
        Some(category)
    }

    pub(super) fn from_tool_name(tool_name: &str, args: Option<&serde_json::Value>) -> Self {
        match strip_mcp_prefix(tool_name) {
            "read_file" | "read_pty_session" | "web_fetch" | "fetch_url" | "fetch" | "get_errors" | "list_files" => {
                Self::Read
            }
            "edit_file" | "write_file" | "create_file" | "delete_file" | "apply_patch" | "search_replace" => Self::Edit,
            // Command launches render and merge like `exec_command`, mirroring
            // `tool_intent::is_command_run_tool_call` (its `EXEC_COMMAND` arm needs a
            // command field; these four are launches unconditionally).
            "exec_command" | "run_pty_cmd" | "create_pty_session" | "shell" | "bash" => Self::Run,
            "code_search" | "grep" | "grep_file" => Self::Search,
            // Canonical `task_tracker` (`vtcode-config/src/constants/tools.rs`).
            // Own category (not `Other`) so tracker rows render the inline
            // task block and group summaries name the verb.
            "task_tracker" => Self::Tracker,
            // Internal unified tools dispatch on their action arg; a missing
            // action reads (file) or runs (exec), matching `tool_action_label`.
            "file_operation_internal" => match args.and_then(file_operation_action).unwrap_or("read") {
                op if op.eq_ignore_ascii_case("read") => Self::Read,
                op if ["write", "edit", "patch", "delete", "move", "copy"]
                    .iter()
                    .any(|known| op.eq_ignore_ascii_case(known)) =>
                {
                    Self::Edit
                }
                _ => Self::Other,
            },
            "command_session_internal" => match args.and_then(command_session_action).unwrap_or("run") {
                op if op.eq_ignore_ascii_case("run") || op.eq_ignore_ascii_case("code") => Self::Run,
                op if op.eq_ignore_ascii_case("poll") => Self::Read,
                _ => Self::Other,
            },
            _ => Self::Other,
        }
    }
}

/// The workspace file a read call names. `None` for calls that read something
/// else, and for a path outside the workspace, which the viewer refuses.
pub(crate) fn read_file_path(details: &ThreadItemDetails, workspace: Option<&Path>) -> Option<String> {
    let call = named_file(details, ToolCategory::Read)?;
    if call.tool.ends_with("list_files") {
        return None;
    }
    workspace_file(call.path, workspace)
}

/// Identity of the file an edit call names: its workspace path, or the path as
/// written for a file elsewhere. `None` for a call that names no single file.
pub(crate) fn edit_target(details: &ThreadItemDetails, workspace: Option<&Path>) -> Option<String> {
    let path = named_file(details, ToolCategory::Edit)?.path;
    workspace_file(path, workspace).or_else(|| (!path.is_empty()).then(|| path.to_owned()))
}

/// A call and the file that its arguments name.
struct NamedFile<'a> {
    tool: &'a str,
    path: &'a str,
}

fn named_file(details: &ThreadItemDetails, category: ToolCategory) -> Option<NamedFile<'_>> {
    let (tool, args) = match details {
        ThreadItemDetails::ToolInvocation(tool) => (tool.tool_name.as_str(), tool.arguments.as_ref()?),
        ThreadItemDetails::McpToolCall(call) => (call.tool_name.as_str(), call.arguments.as_ref()?),
        _ => return None,
    };
    if ToolCategory::from_details(details) != Some(category) {
        return None;
    }
    let path = ["path", "file_path", "filepath", "target_path"]
        .into_iter()
        .find_map(|key| args.get(key)?.as_str())?;
    Some(NamedFile { tool, path: path.trim() })
}

/// `path` relative to `workspace`. `None` when it lies outside.
fn workspace_file(path: &str, workspace: Option<&Path>) -> Option<String> {
    let path = Path::new(path);
    let path = if path.is_absolute() {
        path.strip_prefix(workspace?).ok()?
    } else {
        path
    };
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            std::path::Component::Normal(part) => parts.push(part.to_str()?),
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// A tool title whose verb agrees with the call's state: "Running cargo test"
/// while it runs, and "Edit main.rs" when the edit did not happen.
pub(crate) fn title_in_state(title: &str, state: ActivityState, awaiting_approval: bool) -> Cow<'_, str> {
    let (verb, rest) = split_tool_title_verb(title);
    let verb = match state {
        ActivityState::Running if awaiting_approval => attempted_verb(verb),
        ActivityState::Running => live_verb(verb),
        // A command that failed or was stopped still ran.
        ActivityState::Failed | ActivityState::Interrupted if verb != "Ran" => attempted_verb(verb),
        ActivityState::Failed | ActivityState::Interrupted => None,
        ActivityState::Completed | ActivityState::Other => None,
    };
    match verb {
        Some(verb) if rest.is_empty() => Cow::Borrowed(verb),
        Some(verb) => Cow::Owned(format!("{verb} {rest}")),
        None => Cow::Borrowed(title),
    }
}

/// Action-aware title for exec-session follow-up calls ("Wait for command session").
///
/// Delegates to the shared builder (`vtcode_commons::tool_headlines`).
/// `None` arguments behave like empty args: a bare `write_stdin` polls, while
/// a bare command-session launch falls through to its argument gist. `Some`
/// also doubles as the session predicate for detail lines: a titled call
/// renders the one-line session row.
pub(super) fn session_tool_title(tool_name: &str, args: Option<&serde_json::Value>) -> Option<String> {
    let empty = serde_json::Value::Null;
    session_followup_title(tool_name, args.unwrap_or(&empty))
}

/// One-line outcome gist for a tool row ("Read Cargo.toml", "Ran cargo check").
///
/// Delegates to the shared verb router (`vtcode_commons::tool_headlines`) so
/// desktop rows, CLI callouts, and completed summaries cannot drift apart.
/// An absent argument object behaves like `Null` and falls back to the
/// prettified tool name, never a raw identifier.
pub(crate) fn tool_row_gist(tool: &ToolInvocationItem, workspace_root: Option<&Path>) -> String {
    let empty = serde_json::Value::Null;
    let args = tool.arguments.as_ref().unwrap_or(&empty);
    verb_callout_headline(&tool.tool_name, args, workspace_root)
}

/// Split a tool-row title into its leading action verb and the remainder
/// (`"Ran cargo check"` into `("Ran", "cargo check")`).
///
/// Titles are single-line verb-first headlines ([`tool_row_gist`]), so the
/// first whitespace run is the boundary; single-word titles return an empty
/// remainder. The transcript renders the verb in the UI font and the
/// command/object in mono, both dim, Codex-style, so the eye can tell the
/// action from its target without color.
pub(crate) fn split_tool_title_verb(title: &str) -> (&str, &str) {
    let title = title.trim();
    let mut parts = title.splitn(2, char::is_whitespace);
    let verb = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("").trim_start_matches(char::is_whitespace);
    (verb, rest)
}

/// Argument keys the row title consumes beyond its category's gist keys.
///
/// Recomputed from the same shared headline readers the title uses, so a key
/// hides if and only if the title actually phrased it: multi-key calls show
/// the keys the title skipped, and headline-less calls hide nothing.
#[must_use]
pub(crate) fn extra_gist_keys(tool: &ToolInvocationItem) -> &'static [&'static str] {
    let Some(args) = tool.arguments.as_ref() else {
        return &[];
    };
    // Workspace is irrelevant here: consumed keys never depend on display paths.
    match strip_mcp_prefix(&tool.tool_name) {
        "grep_file" => describe_grep_file(args, None).map(|(_, keys)| keys).unwrap_or(&[]),
        "list_files" => describe_list_files(args, None).map(|(_, keys)| keys).unwrap_or(&[]),
        "code_search" | "grep" => search_headline(&tool.tool_name, args).map(|(_, keys)| keys).unwrap_or(&[]),
        "computer_use" => describe_computer_use(args).1,
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_exec_events::ToolCallStatus;

    fn gist_with(name: &str, arguments: Option<serde_json::Value>, workspace: Option<&Path>) -> String {
        tool_row_gist(
            &ToolInvocationItem {
                tool_name: name.into(),
                arguments,
                tool_call_id: None,
                status: ToolCallStatus::Completed,
                outcome: None,
            },
            workspace,
        )
    }

    #[test]
    fn a_read_call_names_its_workspace_file() {
        use serde_json::json;
        let read = |name: &str, args: serde_json::Value| {
            read_file_path(
                &ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
                    tool_name: name.into(),
                    arguments: Some(args),
                    tool_call_id: None,
                    status: ToolCallStatus::Completed,
                    outcome: None,
                })),
                Some(Path::new("/work")),
            )
        };
        assert_eq!(read("read_file", json!({"path": "./src/a.rs"})).as_deref(), Some("src/a.rs"));
        assert_eq!(read("read_file", json!({"file_path": "/work/b.rs"})).as_deref(), Some("b.rs"));
        for (name, args) in [
            ("read_file", json!({"path": "/etc/hosts"})),
            ("read_file", json!({"path": "../secret"})),
            ("read_file", json!({"path": "src/../../secret"})),
            ("read_file", json!({"path": "."})),
            ("list_files", json!({"path": "src"})),
            ("web_fetch", json!({"url": "https://example.test/a.rs"})),
            ("write_file", json!({"path": "src/a.rs"})),
        ] {
            assert_eq!(read(name, args.clone()), None, "{name} {args}");
        }
    }

    #[test]
    fn gist_fallback_prettifies_raw_tool_names() {
        let gist = |name: &str| gist_with(name, None, None);
        // The screenshot's raw identifier plus its naming-shape siblings.
        for (raw, pretty) in [
            ("DiagramCommand", "Diagram Command"),
            ("diagram_render", "Diagram Render"),
            ("diagramRender", "Diagram Render"),
            ("mcp__server__diagram_render", "Diagram Render"),
            ("mcp::server::read_file", "Read File"),
            ("read_file", "Read File"),
        ] {
            assert_eq!(gist(raw), pretty, "{raw} prettifies");
        }
        // Asymmetric: acronyms and versions keep their casing, empties echo.
        assert_eq!(gist("MCPTool"), "MCPTool");
        assert_eq!(gist("task_tracker_v2"), "Task Tracker V2");
        assert_eq!(gist("___"), "___");
        assert_eq!(gist(""), "");
    }

    #[test]
    fn gist_phrases_list_and_grep_headlines_like_cli() {
        use serde_json::json;
        let gist = |name: &str, arguments: serde_json::Value| gist_with(name, Some(arguments), None);
        // list_files: location first, then the pattern fallbacks.
        assert_eq!(gist("list_files", json!({"path": "checkpoints"})), "List files in checkpoints");
        assert_eq!(gist("list_files", json!({"path": "."})), "List files in workspace root");
        assert_eq!(gist("list_files", json!({"name_pattern": "*.rs"})), "Find files named *.rs");
        assert_eq!(gist("list_files", json!({"content_pattern": "TODO"})), "Search files for TODO");
        // Location wins over patterns when both are present.
        assert_eq!(gist("list_files", json!({"path": "src", "name_pattern": "*.rs"})), "List files in src");
        // grep_file: the pattern is required, the scope joins it when present.
        assert_eq!(gist("grep_file", json!({"pattern": "TODO"})), "Grep TODO");
        assert_eq!(gist("grep_file", json!({"pattern": "TODO", "path": "src/main.rs"})), "Grep TODO in src/main.rs");
        // code_search accepts the CLI's alias keys in precedence order.
        assert_eq!(gist("code_search", json!({"pattern": "Widget"})), "Search code for Widget");
        assert_eq!(gist("code_search", json!({"q": "Widget"})), "Search code for Widget");
        assert_eq!(gist("code_search", json!({"query": "A", "pattern": "B"})), "Search code for A");
        // MCP-wrapped builtins phrase identically.
        assert_eq!(gist("mcp__fs__list_files", json!({"path": "checkpoints"})), "List files in checkpoints");
    }

    #[test]
    fn gist_keeps_command_arguments_for_multiline_commands() {
        use serde_json::json;
        let gist = |arguments: serde_json::Value| gist_with("exec_command", Some(arguments), None);
        // Only the first line is previewed, but its arguments and pipeline
        // segments stay visible so the row identifies what actually ran.
        assert_eq!(
            gist(json!({"command": "sed -n '194,230p' README.md | head -n 40\necho \"---NUM---\"\nnl -ba README.md"})),
            "Ran sed -n '194,230p' README.md | head -n 40"
        );
        // Script-runner prefixes fold their inline content into the title.
        assert_eq!(gist(json!({"command": "python3 -c \"\nimport json"})), "Ran python3 -c \"import json");
    }

    #[test]
    fn legacy_mcp_prefix_classifies_and_phrases_like_cli() {
        use serde_json::json;
        assert_eq!(ToolCategory::from_tool_name("mcp_fetch", None), ToolCategory::Read);
        assert_eq!(gist_with("mcp_fetch", Some(json!({"url": "https://x.y/z"})), None), "Fetch https://x.y/z");
        assert_eq!(gist_with("mcp_fetch", None, None), "Fetch");
        // Asymmetric: the qualified form still wins over the legacy fallthrough.
        assert_eq!(ToolCategory::from_tool_name("mcp__fs__read_file", None), ToolCategory::Read);
        assert_eq!(ToolCategory::from_tool_name("mcp_server_tool", None), ToolCategory::Other);
    }

    #[test]
    fn gist_relativizes_headline_paths_against_workspace() {
        use serde_json::json;
        let root = Path::new("/ws");
        let gist_in = |name: &str, arguments: serde_json::Value| gist_with(name, Some(arguments), Some(root));
        assert_eq!(gist_in("list_files", json!({"path": "/ws/checkpoints"})), "List files in checkpoints");
        assert_eq!(
            gist_in("grep_file", json!({"pattern": "TODO", "path": "/ws/src/main.rs"})),
            "Grep TODO in src/main.rs"
        );
        // Asymmetric: outside the workspace the absolute path survives verbatim.
        assert_eq!(gist_with("list_files", Some(json!({"path": "/elsewhere"})), None), "List files in /elsewhere");
    }

    #[test]
    fn title_verb_split_keeps_verb_first_and_rest_verbatim() {
        // Verb-led headlines from every category split after the first word.
        for (title, verb, rest) in [
            ("Ran cargo check --locked", "Ran", "cargo check --locked"),
            ("Read Cargo.toml", "Read", "Cargo.toml"),
            ("Search code for Widget", "Search", "code for Widget"),
            ("List files in src", "List", "files in src"),
            ("Edited error.rs +10 -4", "Edited", "error.rs +10 -4"),
            ("MCP · review", "MCP", "· review"),
        ] {
            assert_eq!(split_tool_title_verb(title), (verb, rest), "{title:?} splits");
        }
        // Single-word titles and empties keep everything in the verb slot.
        assert_eq!(split_tool_title_verb("Activity"), ("Activity", ""));
        assert_eq!(split_tool_title_verb("Harness"), ("Harness", ""));
        assert_eq!(split_tool_title_verb(""), ("", ""));
        // Ragged whitespace collapses at the boundary but never inside the rest.
        assert_eq!(split_tool_title_verb("  Ran   cargo  check  "), ("Ran", "cargo  check"));
        assert_eq!(split_tool_title_verb("   "), ("", ""));
    }

    #[test]
    fn extra_gist_keys_follow_search_consumption() {
        use serde_json::json;
        let keys = |name: &str, arguments: serde_json::Value| {
            extra_gist_keys(&ToolInvocationItem {
                tool_name: name.into(),
                arguments: Some(arguments),
                tool_call_id: None,
                status: ToolCallStatus::Completed,
                outcome: None,
            })
        };
        // code_search reports the matched alias only, whatever its siblings —
        // including noise/verbose keys the details would hide anyway.
        assert_eq!(keys("code_search", json!({"query": "A", "pattern": "B"})), &["query"][..]);
        assert_eq!(keys("code_search", json!({"pattern": "A", "q": "B"})), &["pattern"][..]);
        assert_eq!(keys("code_search", json!({"q": "A", "text": "B"})), &["q"][..]);
        // Bare grep reports the first of pattern/query.
        assert_eq!(keys("grep", json!({"pattern": "A", "query": "B"})), &["pattern"][..]);
        assert_eq!(keys("grep", json!({"query": "A"})), &["query"][..]);
        // Headline-less calls and other tools hide nothing.
        let empty: &[&str] = &[];
        assert_eq!(keys("code_search", json!({"limit": 5})), empty);
        assert_eq!(keys("read_file", json!({"path": "a"})), empty);
    }

    #[test]
    fn computer_use_gist_and_keys_follow_consumption() {
        use serde_json::json;
        // Task gist wins (the merged dispatcher args); batch shape covers
        // approval-shaped payloads; the bare verb consumes nothing.
        assert_eq!(
            gist_with("computer_use", Some(json!({"task": "open settings"})), None),
            "Computer use: open settings"
        );
        assert_eq!(
            gist_with("computer_use", Some(json!({"action_count": 2, "action_kinds": ["click", "type"]})), None),
            "Computer use: 2 actions (click, type)"
        );
        assert_eq!(gist_with("computer_use", Some(json!({"other": 1})), None), "Use computer");
        let keys = |arguments: serde_json::Value| {
            extra_gist_keys(&ToolInvocationItem {
                tool_name: "computer_use".into(),
                arguments: Some(arguments),
                tool_call_id: None,
                status: ToolCallStatus::Completed,
                outcome: None,
            })
        };
        assert_eq!(keys(json!({"task": "a", "action_count": 2})), &["task"][..]);
        assert_eq!(keys(json!({"action_count": 2, "action_kinds": ["click"]})), &["action_count", "action_kinds"][..]);
        assert_eq!(keys(json!({"other": 1})), &[] as &[&str]);
    }
}
