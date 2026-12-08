//! Present-continuous phrasing for tools that are still running.

use super::*;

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
    if let Some((verb, object)) = agent::agent_call(name, args) {
        return activity(verb.present(), object);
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
