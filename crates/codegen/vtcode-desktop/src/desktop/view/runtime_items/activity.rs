//! Activity row labels derived from tool, command, and output details.

use super::*;

/// Raw invoking tool name for rows that have one, kept verbatim for search
/// keywords. Executions and outputs carry no tool name of their own.
pub(super) fn invocation_tool_name(details: &vtcode_exec_events::ThreadItemDetails) -> Option<&str> {
    match details {
        vtcode_exec_events::ThreadItemDetails::ToolInvocation(tool) => Some(tool.tool_name.as_str()),
        vtcode_exec_events::ThreadItemDetails::McpToolCall(call) => Some(call.tool_name.as_str()),
        _ => None,
    }
}

/// Short status label for a just-started runtime item, shown by the turn
/// activity shimmer until a newer event replaces it. `None` leaves the
/// current status untouched — output rows, messages, plan text, and other
/// items carry no distinct activity of their own (the transcript shows
/// their content right above the label, so it stays terse).
pub(in crate::desktop::view) fn turn_activity_status(
    details: &vtcode_exec_events::ThreadItemDetails,
) -> Option<String> {
    use vtcode_exec_events::ThreadItemDetails;
    let status = match details {
        ThreadItemDetails::Reasoning(_) => rust_i18n::t!("app.activity.thinking").to_string(),
        // Command executions are shell/PTY processes whose command line is
        // caller-supplied; the shimmer stays generic like every other tool
        // call. Detailed commands stay in transcript rows.
        ThreadItemDetails::CommandExecution(_) => rust_i18n::t!("app.activity.tools").to_string(),
        ThreadItemDetails::ToolInvocation(tool) => {
            // Loading shimmer mirrors CLI progress phases ("Running tools"):
            // never leak raw tool arguments (e.g. spool paging commands)
            // into the status line. Detailed headlines stay in transcript rows.
            // Spool reads leave the current status untouched, matching the CLI
            // spinner suppression for the same calls.
            if is_spool_read_call(&tool.tool_name, tool.arguments.as_ref()) {
                return None;
            }
            rust_i18n::t!("app.activity.tools").to_string()
        }
        ThreadItemDetails::McpToolCall(_) => {
            // Loading shimmer mirrors CLI progress phases ("Running tools"):
            // MCP names are open-ended and caller-chosen, so they never leak
            // into the status line. Detailed names stay in transcript rows.
            rust_i18n::t!("app.activity.tools").to_string()
        }
        ThreadItemDetails::WebSearch(_) => rust_i18n::t!("app.activity.web_search").to_string(),
        ThreadItemDetails::FileChange(_) => rust_i18n::t!("app.activity.file_change").to_string(),
        _ => return None,
    };
    Some(status)
}

/// Human title and lifecycle summary for a non-message activity item.
///
/// Titles render in a single-line slot, but agent commands, queries, and
/// messages routinely span lines — so the title collapses here, once, rather
/// than in each reader. (A multi-line title used to overflow its row,
/// clipping to a bare middle line with ghosted neighbors and hiding the
/// `Ran` prefix on its clipped first line.)
pub(in crate::desktop::view) fn describe_activity(
    details: &vtcode_exec_events::ThreadItemDetails,
    workspace_root: Option<&Path>,
) -> (String, String) {
    use vtcode_exec_events::ThreadItemDetails;
    let (title, status) = match details {
        ThreadItemDetails::ToolInvocation(tool) => {
            (tool_row_gist(tool, workspace_root), tool_status_label(&tool.status))
        }
        ThreadItemDetails::ToolOutput(output) => {
            let label = status_with_exit_code(tool_status_label(&output.status), output.exit_code);
            (rust_i18n::t!("app.transcript.tool_output_title").to_string(), label)
        }
        ThreadItemDetails::CommandExecution(command) => {
            let label = status_with_exit_code(command_status_label(&command.status), command.exit_code);
            // Blank commands are degenerate (real executions always name one);
            // fall back to the CLI's own placeholder instead of a "Ran " stub.
            // Non-blank commands preview like invocation gists so a pending
            // row and its completed row title identically.
            let title = if command.command.trim().is_empty() {
                "Ran command".to_string()
            } else {
                format!("Ran {}", command_headline_single_line(&command.command, RAN_COMMAND_FIRST_WIDTH))
            };
            (title, label)
        }
        ThreadItemDetails::McpToolCall(call) => {
            let label = match call.status {
                Some(vtcode_exec_events::McpToolCallStatus::Started) => tool_status::STARTED,
                Some(vtcode_exec_events::McpToolCallStatus::Completed) => tool_status::COMPLETED,
                Some(vtcode_exec_events::McpToolCallStatus::Failed) => tool_status::FAILED,
                None => tool_status::ACTIVITY,
            }
            .to_string();
            (format!("MCP · {}", call.tool_name), label)
        }
        ThreadItemDetails::WebSearch(search) => {
            let label = match search.provider.as_deref() {
                Some(provider) => rust_i18n::t!("app.transcript.web_search_via", provider = provider).to_string(),
                None => rust_i18n::t!("app.transcript.web_search").to_string(),
            };
            (search.query.clone(), label)
        }
        ThreadItemDetails::Harness(event) => {
            let label = event.message.clone().unwrap_or_else(|| "harness activity".to_string());
            // Verification commands title like execution rows (`Ran <program>
            // <file>`), never as the raw shell expression; artifact paths
            // relativize to the workspace. Blank commands fall through so the
            // row never titles empty.
            let title = event
                .command
                .as_deref()
                .filter(|command| !command.trim().is_empty())
                .map(|command| format!("Ran {}", command_headline_single_line(command, RAN_COMMAND_FIRST_WIDTH)))
                .or_else(|| {
                    event
                        .path
                        .as_deref()
                        .map(|path| relativize_to_workspace(path, workspace_root).into_owned())
                })
                .unwrap_or_else(|| "Harness".to_string());
            (title, label)
        }
        ThreadItemDetails::Error(error) => {
            (rust_i18n::t!("app.transcript.runtime_error").to_string(), error.message.clone())
        }
        ThreadItemDetails::AgentMessage(_)
        | ThreadItemDetails::UserMessage(_)
        | ThreadItemDetails::Plan(_)
        | ThreadItemDetails::Reasoning(_)
        | ThreadItemDetails::Decision(_)
        | ThreadItemDetails::FileChange(_) => ("Activity".to_string(), tool_status::ACTIVITY.to_string()),
    };
    (collapse_whitespace(&title), status)
}

fn status_with_exit_code(status: String, exit_code: Option<i32>) -> String {
    if status == tool_status::FAILED
        && let Some(code) = exit_code
    {
        format!("{}{code})", tool_status::FAILED_EXIT_PREFIX)
    } else {
        status
    }
}

fn tool_status_label(status: &vtcode_exec_events::ToolCallStatus) -> String {
    match status {
        vtcode_exec_events::ToolCallStatus::Completed => tool_status::COMPLETED,
        vtcode_exec_events::ToolCallStatus::Failed => tool_status::FAILED,
        vtcode_exec_events::ToolCallStatus::InProgress => tool_status::IN_PROGRESS,
    }
    .to_string()
}

fn command_status_label(status: &vtcode_exec_events::CommandExecutionStatus) -> String {
    match status {
        vtcode_exec_events::CommandExecutionStatus::Completed => tool_status::COMPLETED,
        vtcode_exec_events::CommandExecutionStatus::Failed => tool_status::FAILED,
        vtcode_exec_events::CommandExecutionStatus::InProgress => tool_status::RUNNING,
    }
    .to_string()
}
