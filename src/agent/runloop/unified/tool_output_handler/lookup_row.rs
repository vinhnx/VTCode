//! Compact activity rows for successful file reads and searches.
//!
//! These calls join the command group above them, as they do in the desktop
//! app. What their own rows used to show moves to the review capture.

use super::*;
use vtcode_commons::activity_summary::{CallActivity, ToolCategory};
use vtcode_commons::tool_headlines::{mcp_tool_display_name, relativize_to_workspace};
use vtcode_commons::tool_intent::{is_read_file_style_call, read_file_path_arg};

/// Render the call as a grouped row. Returns `false` when it needs its own
/// row: it is another kind of call, or its result has something to say.
pub(super) fn render_lookup_row(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    name: &str,
    args: &serde_json::Value,
    output: &serde_json::Value,
    status: ToolDisplayStatus,
    workspace_root: Option<&Path>,
) -> bool {
    if !renderer.supports_inline_ui()
        || !renderer.is_compact_display()
        || !matches!(status, ToolDisplayStatus::Success)
        || output.get("error").is_some_and(value_has_content)
        || has_compact_command_artifact(output, None)
    {
        return false;
    }
    let Some(call) = lookup_activity(name, args, output, workspace_root) else {
        return false;
    };
    let mut lines = crate::agent::runloop::unified::tool_summary::tool_summary_lines(name, args, workspace_root);
    let mut hidden_lines = 0;
    if matches!(call, CallActivity::Read(_)) {
        lines.extend(
            crate::agent::runloop::tool_output::read_file_summary(output).map(|summary| format!("  └ {summary}")),
        );
    } else {
        for stream in canonical_pipe_streams(output) {
            let stream_lines = normalize_terminal_output_lines(stream.text);
            hidden_lines += stream_lines.len();
            append_merged_output_lines(&mut lines, stream_lines);
        }
        append_structured_command_context(&mut lines, output);
    }
    append_follow_up_capture_lines(&mut lines, output, None);
    let capture = handle.record_tool_output(lines);
    renderer.render_compact_lookup_activity(call, hidden_lines, Some(capture));
    true
}

fn lookup_activity(
    name: &str,
    args: &serde_json::Value,
    output: &serde_json::Value,
    workspace_root: Option<&Path>,
) -> Option<CallActivity<'static>> {
    // Provider tools show their own output.
    if mcp_tool_display_name(name).is_some() {
        return None;
    }
    match ToolCategory::from_tool_name(name, Some(args)) {
        // A batch read lists its files and which of them failed.
        ToolCategory::Read if is_read_file_style_call(name, args) && output.get("items").is_none() => {
            let path = relativize_to_workspace(read_file_path_arg(args)?, workspace_root);
            Some(CallActivity::Read(path.into_owned().into()))
        }
        ToolCategory::Search => Some(CallActivity::Search),
        _ => None,
    }
}
