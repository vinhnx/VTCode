//! Coarse verb for a tool call, shared by every surface that sums calls up.

use serde_json::Value;

use crate::tool_headlines::strip_mcp_prefix;
use crate::tool_intent::{command_session_action, file_operation_action};

/// Coarse verb for one tool call, driving the group summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolCategory {
    Read,
    Edit,
    Run,
    Search,
    Tracker,
    Other,
}

impl ToolCategory {
    /// Classify a call by its tool name and, for the unified tools, its action.
    ///
    /// The mapping mirrors the service-side `tool_action_label`
    /// (`vtcode-core/src/tools/registry/labels.rs`) at summary granularity.
    /// Canonical names are matched literally against
    /// `vtcode-config/src/constants/tools.rs`; unknown names — including
    /// future tools — fall through to `Other`, so a registry addition can
    /// never break the summary.
    #[must_use]
    pub fn from_tool_name(tool_name: &str, args: Option<&Value>) -> Self {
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
