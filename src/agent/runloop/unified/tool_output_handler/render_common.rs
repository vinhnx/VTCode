//! `render_tool_output_common`: the central inline-render dispatcher.

use super::*;
use crate::agent::runloop::unified::tool_pipeline::status::command_left_running;
use vtcode_commons::activity_summary::{TESTS_FAILED, is_test_command};

/// Suffix of a successful compact row whose command still runs.
fn background_suffix(output: &serde_json::Value) -> Option<String> {
    command_left_running(output).then(|| vtcode_commons::tool_headlines::IN_BACKGROUND.to_owned())
}

/// Status suffix carried by a finalized non-success compact row.
pub(super) fn non_success_row_suffix(
    args: &serde_json::Value,
    output: &serde_json::Value,
    status: ToolDisplayStatus,
) -> String {
    match status {
        ToolDisplayStatus::Failure => match output.get("exit_code").and_then(serde_json::Value::as_i64) {
            Some(code) if code != 0 && display_command_text(args).is_some_and(|command| is_test_command(&command)) => {
                format!("✗ {TESTS_FAILED} (exit {code})")
            }
            Some(code) if code != 0 => format!("✗ exit {code}"),
            _ => "✗ failed".to_string(),
        },
        ToolDisplayStatus::Warning => "⚠ warnings".to_string(),
        ToolDisplayStatus::Success => String::new(),
    }
}

/// Evidence rows painted after a finalized non-success compact row: the
/// warning line, the critical note, and (Balanced command tools) up to three
/// extracted error lines. Hidden extras trail in plain text instead of
/// painting, so Review and exports stay complete.
fn render_finalize_evidence(
    renderer: &mut AnsiRenderer,
    output: &serde_json::Value,
    status: ToolDisplayStatus,
    complete_capture: Option<&str>,
    workspace_root: Option<&Path>,
    extras_visible: bool,
    evidence_rows_visible: bool,
) -> Result<()> {
    if let Some(message) = warning_message(output)
        && message != "completed with warnings"
    {
        if extras_visible {
            renderer.line(MessageStyle::Warning, &format!("⚠ {message}"))?;
        } else {
            transcript::append(&format!("⚠ {message}"));
        }
    }
    renderer.end_session_poll_run();
    if let Some(note) = output_text(output, "critical_note") {
        if evidence_rows_visible {
            renderer.evidence_line(MessageStyle::ToolError, note)?;
        } else {
            transcript::append(note);
        }
    }
    if extras_visible {
        let mut excerpt_text = complete_capture.map_or_else(|| ordered_stream_texts(output).join("\n"), str::to_owned);
        if let Some(stderr) = stderr_for_inline_display(output) {
            // Ordered streams and spool captures already carry stderr; only
            // append it when the excerpt text does not prove it is present,
            // so a distinct stderr line never paints (or displaces) twice.
            let stderr = stderr.trim();
            if !stderr.is_empty() && !excerpt_text.contains(stderr) {
                excerpt_text.push('\n');
                excerpt_text.push_str(stderr);
            }
        }
        for line in vtcode_commons::preview::error_excerpt_lines(&excerpt_text, 3) {
            let line = relativize_workspace_paths(line, workspace_root);
            renderer.evidence_line(completion_line_style(status), &format!("    {line}"))?;
        }
    } else if let Some(stderr) = stderr_for_inline_display(output) {
        // Quiet paints no excerpt; keep the full stderr in the trail.
        let stderr_lines = normalize_terminal_output_lines(stderr);
        if !stderr_lines.is_empty() {
            if evidence_rows_visible {
                renderer.evidence_line(MessageStyle::ToolError, &format!("stderr: {}", stderr_lines.join("\n")))?;
            } else {
                transcript::append(&format!("stderr: {}", stderr_lines.join("\n")));
            }
        }
    }
    Ok(())
}

pub(super) async fn render_tool_output_common(
    renderer: &mut AnsiRenderer,
    handle: &InlineHandle,
    name: &str,
    args_val: &serde_json::Value,
    output: &serde_json::Value,
    command_success: bool,
    vt_config: Option<&VTCodeConfig>,
    workspace_root: Option<&Path>,
) -> Result<()> {
    let inline_run_tool = renderer.supports_inline_ui() && streams_pty_output(name, args_val);
    let git_diff_payload = is_git_diff_payload(output);
    let status = ToolDisplayStatus::from_command_output(output, command_success);
    // Inline warning/stderr/critical-note rows beyond the owning tool row are
    // user-direct command evidence; hidden routine extras stay in the
    // canonical tool-output event and the plain-text trail instead of
    // becoming transcript incidents.
    let extras_visible = renderer.inline_failure_extras_visible(is_command_output_call(name, args_val));
    // Failed results tighten the gate for their evidence rows (stderr,
    // critical note): the compact failed marker plus the diagnosis headline
    // carry the failure in the transcript, and hidden evidence stays in the
    // canonical event, the plain-text trail, and Review. Successful results
    // keep the extras policy — stderr there is ordinary output.
    let evidence_rows_visible = if matches!(status, ToolDisplayStatus::Failure) {
        renderer.failure_evidence_visible()
    } else {
        extras_visible
    };
    // Hidden extras still join the plain-text transcript trail so text
    // exports stay complete; only the interactive paint is gated.
    let render_extras_line = |renderer: &mut AnsiRenderer, style: MessageStyle, text: &str| -> Result<()> {
        if extras_visible {
            renderer.line(style, text)
        } else {
            transcript::append(text);
            Ok(())
        }
    };
    let render_evidence_line = |renderer: &mut AnsiRenderer, style: MessageStyle, text: &str| -> Result<()> {
        if evidence_rows_visible {
            renderer.line(style, text)
        } else {
            transcript::append(text);
            Ok(())
        }
    };
    let has_spool_path = vtcode_core::tools::spool_reference::result_has_spool_reference(output);
    let complete_capture = if renderer.supports_inline_ui()
        && is_command_output_call(name, args_val)
        && (inline_run_tool || has_spool_path)
    {
        load_complete_output(output, workspace_root).await
    } else {
        None
    };

    // Every streamed inline PTY tool renders a bounded live block that is
    // replaced in place and collapsed on success. The complete capture lives
    // in the viewer. Compact mode paints only the one-line header while
    // running (output rows suppressed), so the block never changes height.
    let inline_pty_command = inline_run_tool && is_command_output_call(name, args_val);
    if inline_pty_command && !git_diff_payload {
        // Prefer the complete PTY spool (or the complete inline result) for
        // the session-local tool-output viewer. The live PTY block, when
        // enabled, remains bounded separately.
        let viewer_id = if let Some(capture) = complete_capture.as_deref() {
            let mut viewer_lines =
                build_merged_command_output_lines(name, args_val, capture, workspace_root, output, status);
            append_capture_status_line(&mut viewer_lines, output, complete_capture.as_deref());
            append_follow_up_capture_lines(&mut viewer_lines, output, Some(capture));
            Some(handle.record_tool_output(viewer_lines))
        } else {
            // A rejected or unavailable spool must not fall back to a
            // potentially untrusted path. Keep the command call visible in
            // the viewer while retaining fail-closed spool handling.
            let mut viewer_lines = if has_spool_path {
                build_merged_command_output_lines(name, args_val, "", workspace_root, output, status)
            } else {
                build_pipe_command_output_lines(name, args_val, output, workspace_root, status)
            };
            append_capture_status_line(&mut viewer_lines, output, complete_capture.as_deref());
            append_follow_up_capture_lines(&mut viewer_lines, output, complete_capture.as_deref());
            Some(handle.record_tool_output(viewer_lines))
        };

        let compact_success = renderer.is_compact_display()
            && is_command_output_call(name, args_val)
            && matches!(status, ToolDisplayStatus::Success)
            && !has_compact_command_artifact(output, complete_capture.as_deref());
        if compact_success {
            renderer.collapse_pty_block_to_compact_activity(
                compact_command_text(name, args_val, workspace_root),
                compact_hidden_line_count(output, complete_capture.as_deref()),
                None,
                viewer_id,
            )?;
            return Ok(());
        }

        // A successful result with attention-worthy metadata (distinct
        // stderr, a critical note, recovery guidance) still collapses the
        // live block: one compact row, flushed as its own group, plus the
        // bounded evidence lines below. The complete capture stays in the
        // viewer. Degraded captures keep the frozen block further down so
        // no evidence is silently dropped.
        if renderer.is_compact_display()
            && matches!(status, ToolDisplayStatus::Success)
            && has_compact_command_artifact(output, complete_capture.as_deref())
            && !complete_capture_unavailable(output, complete_capture.as_deref())
            && !(has_spool_path && complete_capture.is_none())
        {
            renderer.flush_compact_command_group();
            renderer.collapse_pty_block_to_compact_activity(
                compact_command_text(name, args_val, workspace_root),
                compact_hidden_line_count(output, complete_capture.as_deref()),
                background_suffix(output),
                viewer_id,
            )?;
            renderer.flush_compact_command_group();
            if let Some(message) = warning_message(output) {
                render_extras_line(renderer, MessageStyle::Warning, &format!("⚠ {message}"))?;
            }
            renderer.end_session_poll_run();
            if let Some(note) = output_text(output, "critical_note") {
                render_evidence_line(renderer, MessageStyle::ToolError, note)?;
            }
            if let Some(stderr) = stderr_for_inline_display(output) {
                let stderr_lines = normalize_terminal_output_lines(stderr);
                if !stderr_lines.is_empty() {
                    render_evidence_line(
                        renderer,
                        MessageStyle::ToolError,
                        &format!("stderr: {}", stderr_lines.join("\n")),
                    )?;
                }
            }
            return Ok(());
        }

        // Completion finalizes the transient live block to the same shape
        // the pipe path paints: one compact row carrying the failure suffix,
        // plus (Balanced) a short error excerpt. Quiet keeps only the row;
        // Verbose/headless keep the frozen live block as evidence. The
        // complete capture stays in the viewer either way. Non-terminal
        // results (still-running sessions) and degraded captures keep the
        // live block untouched so no evidence is silently dropped.
        let terminal = output.get("exit_code").is_some_and(|code| !code.is_null())
            || output.get("is_exited").and_then(serde_json::Value::as_bool) == Some(true);
        if terminal
            && !matches!(status, ToolDisplayStatus::Success)
            && !renderer.failure_evidence_visible()
            && !complete_capture_unavailable(output, complete_capture.as_deref())
            // `complete_capture_unavailable` only treats an exit-code result
            // as degraded; an `is_exited`-only terminal result whose spool
            // never loaded must also keep its live block.
            && !(has_spool_path && complete_capture.is_none())
        {
            renderer.flush_compact_command_group();
            renderer.collapse_pty_block_to_compact_activity(
                compact_command_text(name, args_val, workspace_root),
                compact_hidden_line_count(output, complete_capture.as_deref()),
                Some(non_success_row_suffix(args_val, output, status)),
                viewer_id,
            )?;
            // A failure row is a hard boundary: a later success must not
            // coalesce into it and erase the suffix. The compact row already
            // trails the `• Ran …` line; recording a second summary headline
            // would duplicate it in the plain trail.
            renderer.flush_compact_command_group();
            render_finalize_evidence(
                renderer,
                output,
                status,
                complete_capture.as_deref(),
                workspace_root,
                extras_visible,
                evidence_rows_visible,
            )?;
            return Ok(());
        }

        // A completed PTY result with a warning, diagnostic, diff, or failed
        // capture is a hard boundary regardless of whether a live preview was
        // shown. The next successful command must start a new group.
        renderer.flush_compact_command_group();

        // Degraded-evidence honesty is never gated: when the viewer capture
        // itself is incomplete, the transcript must say so in every style.
        if complete_capture_unavailable(output, complete_capture.as_deref()) {
            renderer.line(MessageStyle::Warning, "Complete command output capture unavailable.")?;
        }
        if let Some(message) = warning_message(output) {
            render_extras_line(renderer, MessageStyle::Warning, &format!("⚠ {message}"))?;
        }

        // The live PTY block already provides the header in every mode, so the
        // post-execution summary goes to the plain-text trail only.
        renderer.end_session_poll_run();
        record_summary_line(name, args_val, output, command_success);

        if let Some(note) = output_text(output, "critical_note") {
            render_evidence_line(renderer, MessageStyle::ToolError, note)?;
        }

        // A distinct stderr field is not part of the live PTY block. Keep it
        // visible after completion, while alias detection avoids repeating a
        // stderr stream already included in the terminal capture.
        if let Some(stderr) = stderr_for_inline_display(output) {
            let stderr_lines = normalize_terminal_output_lines(stderr);
            if !stderr_lines.is_empty() {
                render_evidence_line(
                    renderer,
                    MessageStyle::ToolError,
                    &format!("stderr: {}", stderr_lines.join("\n")),
                )?;
            }
        }

        if !has_renderable_stream_content(output) && matches!(status, ToolDisplayStatus::Success) {
            if !renderer.is_compact_display() {
                renderer.line(MessageStyle::Info, "(no output)")?;
            }
            return Ok(());
        }

        // Send completion as a status line only when the command needs
        // attention; success needs no words of its own.
        if !matches!(status, ToolDisplayStatus::Success) {
            if let Some(completion) = compact_run_completion_line(output, status) {
                let indented = format!("    {}", completion);
                renderer.line(completion_line_style(status), &indented)?;
                transcript::append(&completion);
            }
        }
        return Ok(());
    }

    if render_lookup_row(renderer, handle, name, args_val, output, status, workspace_root) {
        return Ok(());
    }

    // Session follow-ups need a viewer capture too: the inline body is capped
    // at 10 rows and the expand notice opens this record, so the complete
    // stdin/stdout capture stays reachable without leaving the TUI.
    let is_session_followup = is_exec_session_call(name, args_val);
    // Drop any unused expand anchor from a prior call that did not overflow.
    let _ = renderer.take_session_expand_anchor();
    renderer.set_session_body(is_session_followup);
    let viewer_id = if renderer.supports_inline_ui() && (is_command_output_call(name, args_val) || is_session_followup)
    {
        let mut viewer_lines = if is_session_followup {
            build_pipe_command_output_lines(name, args_val, output, workspace_root, status)
        } else if inline_run_tool || has_spool_path {
            complete_capture.as_deref().map_or_else(
                || build_merged_command_output_lines(name, args_val, "", workspace_root, output, status),
                |capture| build_merged_command_output_lines(name, args_val, capture, workspace_root, output, status),
            )
        } else {
            build_pipe_command_output_lines(name, args_val, output, workspace_root, status)
        };
        append_capture_status_line(&mut viewer_lines, output, complete_capture.as_deref());
        append_follow_up_capture_lines(&mut viewer_lines, output, complete_capture.as_deref());
        let viewer_id = handle.record_tool_output(viewer_lines);
        // Session expand notices consume this when the 10-row body overflows.
        if is_session_followup {
            renderer.set_session_expand_anchor(viewer_id);
        }
        Some(viewer_id)
    } else {
        None
    };

    let compact_command = renderer.supports_inline_ui()
        && is_command_output_call(name, args_val)
        && renderer.is_compact_display()
        && matches!(status, ToolDisplayStatus::Success)
        && !git_diff_payload;
    let compact_file_diff = renderer.supports_inline_ui()
        && renderer.is_compact_display()
        && matches!(status, ToolDisplayStatus::Success)
        && crate::agent::runloop::unified::tool_summary::is_file_modification_tool(name, args_val)
        && has_file_operation_diff(output);
    let compact_artifact = has_compact_command_artifact(output, complete_capture.as_deref());
    if !matches!(status, ToolDisplayStatus::Success) {
        // Warnings and failures are hard boundaries even for command aliases
        // that do not use the live PTY path (for example, `bash`).
        renderer.flush_compact_command_group();
    }
    if git_diff_payload || compact_command && compact_artifact {
        // Attention-worthy output is a hard boundary: do not let a command
        // with visible diagnostics or a diff merge into the preceding group.
        renderer.flush_compact_command_group();
    }
    if compact_file_diff {
        // File changes are glanceable activity, not command-group members.
        // Flush before rendering the file heading so a preceding command row
        // cannot absorb it and the following command starts a fresh group.
        renderer.flush_compact_command_group();
        // The file heading renders outside the summary path: end the run here.
        renderer.end_session_poll_run();
    }
    // Failures and warnings on the pipe path (non-streamed aliases such as
    // `bash`) finalize to the same suffix-row shape as the PTY branch above:
    // one compact row carrying the status suffix, plus (Balanced) a short
    // error excerpt. Verbose/headless and degraded captures keep the
    // expanded evidence shape below so no evidence is silently dropped.
    // Pure git-diff failures land here too — error output is not a
    // glanceable diff — while a streamed git-diff keeps its live header
    // (`inline_run_tool` keeps those on the diff-body path below instead of
    // appending a row under the live block).
    let pipe_terminal = output.get("exit_code").is_some_and(|code| !code.is_null())
        || output.get("is_exited").and_then(serde_json::Value::as_bool) == Some(true);
    if renderer.is_compact_display()
        && is_command_output_call(name, args_val)
        && !inline_run_tool
        && pipe_terminal
        && !matches!(status, ToolDisplayStatus::Success)
        && !renderer.failure_evidence_visible()
        && !complete_capture_unavailable(output, complete_capture.as_deref())
        && !(has_spool_path && complete_capture.is_none())
    {
        renderer.render_compact_command_activity(
            compact_command_text(name, args_val, workspace_root),
            compact_hidden_line_count(output, complete_capture.as_deref()),
            Some(non_success_row_suffix(args_val, output, status)),
            viewer_id,
        )?;
        // A failure/warning row is a hard boundary: a later success must not
        // coalesce into it and erase the suffix.
        renderer.flush_compact_command_group();
        render_finalize_evidence(
            renderer,
            output,
            status,
            complete_capture.as_deref(),
            workspace_root,
            extras_visible,
            evidence_rows_visible,
        )?;
        return Ok(());
    }
    if compact_command {
        renderer.render_compact_command_activity(
            compact_command_text(name, args_val, workspace_root),
            compact_hidden_line_count(output, complete_capture.as_deref()),
            background_suffix(output),
            viewer_id,
        )?;
        if !compact_artifact {
            return Ok(());
        }
    }

    // A streamed PTY tool with a diff keeps its live header; the diff body
    // follows it instead of an anchored completion summary.
    let skip_live_pty_summary = inline_run_tool && git_diff_payload;
    let live_session_body = renderer.live_stream_active() && is_session_followup;
    let mut render_body = true;
    if !(compact_command || skip_live_pty_summary || compact_file_diff) {
        render_body = render_command_summary(
            renderer,
            name,
            args_val,
            output,
            command_success,
            workspace_root,
            if live_session_body { None } else { viewer_id },
            !matches!(status, ToolDisplayStatus::Success) || git_diff_payload,
            live_session_body,
        )?;
    }

    // Degraded-evidence honesty is never gated: when the viewer capture
    // itself is incomplete, the transcript must say so in every style.
    if complete_capture_unavailable(output, complete_capture.as_deref()) {
        renderer.line(MessageStyle::Warning, "Complete command output capture unavailable.")?;
    }
    if let Some(message) = warning_message(output) {
        render_extras_line(renderer, MessageStyle::Warning, &format!("⚠ {message}"))?;
    }

    // The live PTY block already shows this capture; appending the completed
    // body would duplicate every line and reintroduce the poll clutter.
    let result = if render_body {
        crate::agent::runloop::tool_output::render_tool_output(renderer, Some(name), output, vt_config).await
    } else {
        Ok(())
    };
    if result.is_ok() && compact_command && compact_artifact {
        render_structured_command_context(renderer, output)?;
    }
    if !matches!(status, ToolDisplayStatus::Success) {
        // The warning/failure row itself is visible, but it must not remain
        // the active tail that a later successful command could extend.
        renderer.flush_compact_command_group();
    }
    if compact_command && compact_artifact {
        // Some attention-worthy metadata (for example, a critical note) can
        // be rendered without emitting another line. End the active compact
        // tail explicitly so the next command cannot merge into this row.
        renderer.flush_compact_command_group();
    }
    result
}
