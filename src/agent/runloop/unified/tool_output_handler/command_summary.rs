//! Compact command summary rendering for completed command outcomes.

use super::*;
use crate::agent::runloop::unified::tool_pipeline::status::command_left_running;
use vtcode_commons::formatting::RAN_COMMAND_FIRST_WIDTH;
use vtcode_commons::tool_headlines::{command_headline_single_line, command_headline_with_args, session_poll_key};
use vtcode_core::tools::recovery_guidance::{FALLBACK_TOOL_ARGS_KEY, FALLBACK_TOOL_KEY, NEXT_ACTION_KEY};

/// Extract the command string from tool call arguments for display.
///
/// Uses display-safe joining (bare `|`, `>`, `;`; quotes only whitespace) so
pub(super) fn extract_command_line(args: &serde_json::Value) -> Option<String> {
    display_command_text(args)
}

/// Compact display headline for `• Ran …` rows; the viewer keeps full text.
///
/// One-line surfaces must still identify the executed arguments, so this
/// keeps both ends of a long command instead of dropping everything after the
/// program name.
pub(super) fn compact_command_preview(args: &serde_json::Value, workspace_root: Option<&Path>) -> Option<String> {
    display_command_text(args)
        .map(|command| relativize_command_paths(&command, workspace_root))
        .map(|command| command_headline_single_line(&command, RAN_COMMAND_FIRST_WIDTH))
        .filter(|command| !command.is_empty())
}

pub(super) fn compact_command_text(name: &str, args: &serde_json::Value, workspace_root: Option<&Path>) -> String {
    // The collapsed row uses the same concise headline as other surfaces.
    compact_command_preview(args, workspace_root).unwrap_or_else(|| name.to_string())
}

pub(super) fn compact_hidden_line_count(output: &serde_json::Value, complete_capture: Option<&str>) -> usize {
    if let Some(capture) = complete_capture {
        return normalize_terminal_output_lines(capture).len();
    }

    canonical_pipe_streams(output)
        .into_iter()
        .map(|stream| {
            if stream.label == Some("stderr") {
                return 0;
            }

            let line_count = normalize_terminal_output_lines(stream.text).len();
            if stream.label.is_none()
                && let Some(stderr) = output_text(output, "stderr")
                && streams_are_aliases(stream.text, stderr)
            {
                return line_count.saturating_sub(normalize_terminal_output_lines(stderr).len());
            }
            line_count
        })
        .sum()
}

/// Returns whether the completed body still needs a transcript block. Live
/// PTY streams already show the body in place, so their completion only adds
/// poll ticks (or a final status header on failures).
pub(super) fn render_command_summary(
    renderer: &mut AnsiRenderer,
    name: &str,
    args_val: &serde_json::Value,
    output: &serde_json::Value,
    command_success: bool,
    workspace_root: Option<&Path>,
    viewer_id: Option<ToolOutputId>,
    force_expanded: bool,
    live_header: bool,
) -> Result<bool> {
    if let Some(viewer_id) = viewer_id {
        // Carry the identity on the summary command itself. Text/order
        // matching is ambiguous when async calls run the same command.
        renderer.set_next_tool_output_anchor(viewer_id);
    }
    let stream_label = crate::agent::runloop::unified::tool_summary::stream_label_from_output(output, command_success);
    let summary_ctx = crate::agent::runloop::unified::tool_summary::ToolSummaryRenderContext { workspace_root };
    let status = ToolDisplayStatus::from_command_output(output, command_success);
    let status_color = status.color(ColorPalette::default());
    // Consecutive session polls/waits for one run share a single header
    // (desktop parity, same shared predicate): follow-ups print a compact
    // progress tick instead of a full repeat, but only for clean successes —
    // failures and diagnostic stream labels keep their header as the failure
    // signal, and break the run.
    let poll_key = session_poll_key(name, args_val);
    let clean = matches!(status, ToolDisplayStatus::Success) && stream_label.is_none_or(|label| label == "output");
    if poll_key.as_ref().is_some_and(|key| renderer.session_poll_continues(key)) && clean {
        if let Some(tick) = renderer.note_session_poll_followup(waited_seconds(output)) {
            // A tick would break the trailing PTY block that the next poll
            // must replace; the live output itself is the progress signal.
            if !live_header {
                crate::agent::runloop::tool_output::render_tree_detail(renderer, &tick)?;
            }
        }
        return Ok(false);
    }
    if live_header
        && clean
        && let Some(key) = poll_key
    {
        // The live PTY block is the body; the launch header above already
        // identifies the session, so only track the poll run here.
        renderer.start_session_poll_run(key, waited_seconds(output));
        return Ok(false);
    }
    renderer.end_session_poll_run();
    let result = if force_expanded {
        crate::agent::runloop::unified::tool_summary::render_expanded_tool_call_summary(
            renderer,
            name,
            args_val,
            stream_label,
            &summary_ctx,
            status_color,
        )
    } else {
        crate::agent::runloop::unified::tool_summary::render_tool_call_summary(
            renderer,
            name,
            args_val,
            stream_label,
            &summary_ctx,
            status_color,
        )
    };
    if result.is_ok() && clean {
        if let Some(key) = poll_key {
            renderer.start_session_poll_run(key, waited_seconds(output));
        }
    }
    result.map(|()| true)
}

/// Actual seconds the session call waited, when the result reports it.
fn waited_seconds(output: &serde_json::Value) -> f64 {
    output.get("waited_seconds").and_then(serde_json::Value::as_f64).unwrap_or(0.0)
}

pub(super) fn value_has_content(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(value) => *value,
        serde_json::Value::String(value) => !value.trim().is_empty(),
        serde_json::Value::Array(values) => !values.is_empty(),
        serde_json::Value::Object(values) => !values.is_empty(),
        serde_json::Value::Number(_) => true,
    }
}

pub(super) const STRUCTURED_COMMAND_OUTPUT_FIELDS: &[&str] = &[
    "output",
    "stdout",
    "stderr",
    "content",
    "command",
    "critical_note",
    NEXT_ACTION_KEY,
    "exit_code",
];

pub(super) const COMPACT_COMMAND_ARTIFACT_FIELDS: &[&str] = &[
    "generated_files",
    "json_result",
    "modified_files",
    "diff",
    "diff_preview",
    "failure_diagnostics",
    "security_notice",
    "artifacts",
];

pub(super) fn structured_command_context(output: &serde_json::Value) -> Option<String> {
    let object = output.as_object()?;
    let metadata = object
        .iter()
        .filter(|(key, value)| {
            !STRUCTURED_COMMAND_OUTPUT_FIELDS.contains(&key.as_str()) && !matches!(value, serde_json::Value::Null)
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect::<serde_json::Map<_, _>>();

    if metadata.is_empty() {
        return None;
    }

    serde_json::to_string_pretty(&serde_json::Value::Object(metadata)).ok()
}

pub(super) fn append_structured_command_context(lines: &mut Vec<String>, output: &serde_json::Value) {
    let Some(context) = structured_command_context(output) else {
        return;
    };

    lines.push("  structured output:".to_string());
    lines.extend(context.lines().map(|line| format!("    {line}")));
}

pub(super) fn render_structured_command_context(renderer: &mut AnsiRenderer, output: &serde_json::Value) -> Result<()> {
    let Some(context) = structured_command_context(output) else {
        return Ok(());
    };

    renderer.line(MessageStyle::ToolDetail, "structured output:")?;
    for line in context.lines() {
        renderer.line(MessageStyle::ToolDetail, &format!("  {line}"))?;
    }
    Ok(())
}

/// Whether the transcript must report degraded command evidence.
///
/// An explicit `"spool_path": null` is a failed capture and always counts. A
/// spool path that exists is only "unavailable" for a terminal command
/// result (carrying `exit_code`) whose capture could not be loaded: the
/// renderer loads captures for command-output calls alone, and a running
/// session's spool is still growing. Spooled non-shell results (apply_patch,
/// load_skill, code_search) and in-progress polls must not claim degradation.
pub(super) fn complete_capture_unavailable(output: &serde_json::Value, complete_capture: Option<&str>) -> bool {
    if complete_capture.is_some() {
        return false;
    }
    match output.get("spool_path") {
        Some(serde_json::Value::Null) => true,
        Some(_) => output.get("exit_code").is_some_and(|code| !code.is_null()),
        None => false,
    }
}

pub(super) fn has_compact_command_artifact(output: &serde_json::Value, complete_capture: Option<&str>) -> bool {
    command_left_running(output)
        || output_text(output, "critical_note").is_some()
        || stderr_for_inline_display(output).is_some()
        || complete_capture_unavailable(output, complete_capture)
        || COMPACT_COMMAND_ARTIFACT_FIELDS
            .iter()
            .any(|key| output.get(*key).is_some_and(value_has_content))
        || [
            "security_notice",
            NEXT_ACTION_KEY,
            "next_continue_args",
            "next_read_args",
            FALLBACK_TOOL_KEY,
            FALLBACK_TOOL_ARGS_KEY,
        ]
        .iter()
        .any(|key| output.get(*key).is_some_and(value_has_content))
        || output.get("loop_detected").and_then(serde_json::Value::as_bool) == Some(true)
}

pub(super) fn has_file_operation_diff(output: &serde_json::Value) -> bool {
    !vtcode_core::tools::file_ops::canonical_diff_previews(output).is_empty()
}

pub(super) fn warning_message(output: &serde_json::Value) -> Option<String> {
    let warning = output.get("warning")?;
    match warning {
        serde_json::Value::String(message) => {
            let message = message.trim();
            (!message.is_empty()).then(|| message.to_string())
        }
        serde_json::Value::Number(number) if number.as_f64().is_some_and(|value| value != 0.0) => {
            Some(format!("warning count: {number}"))
        }
        serde_json::Value::Bool(true) => Some("completed with warnings".to_string()),
        serde_json::Value::Array(values) if !values.is_empty() => Some("completed with warnings".to_string()),
        serde_json::Value::Object(values) if !values.is_empty() => {
            let message = warning
                .as_object()
                .and_then(|fields| fields.get("message"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|message| !message.is_empty());
            Some(message.unwrap_or("completed with warnings").to_string())
        }
        _ => None,
    }
}

pub(super) fn append_warning_line(lines: &mut Vec<String>, output: &serde_json::Value) {
    if let Some(message) = warning_message(output) {
        lines.push(format!("    ⚠ {message}"));
    }
}

pub(super) fn append_capture_status_line(
    lines: &mut Vec<String>,
    output: &serde_json::Value,
    complete_capture: Option<&str>,
) {
    if complete_capture_unavailable(output, complete_capture) {
        lines.push("    Complete command output capture unavailable.".to_string());
    }
}

/// Record the tool-call summary line ("• Ran ...") to the transcript only.
pub(super) fn record_summary_line(
    name: &str,
    args: &serde_json::Value,
    _output: &serde_json::Value,
    _command_success: bool,
) {
    let action_label = if tool_intent::is_command_run_tool_call(name, args) {
        "Run command"
    } else {
        name
    };
    let headline = if action_label == "Run command" {
        if let Some(cmd) = extract_command_line(args) {
            format!("Ran {}", command_headline_with_args(&cmd))
        } else {
            "Ran command".to_string()
        }
    } else {
        format!("• {action_label}")
    };
    transcript::append(&headline);
}
