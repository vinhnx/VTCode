use super::*;

#[tokio::test]
async fn unavailable_spool_capture_remains_visible_and_does_not_collapse_pty() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::RUN_PTY_CMD,
        &serde_json::json!({"command": "printf preview"}),
        &serde_json::json!({"spool_path": null, "output": "preview output"}),
        true,
        None,
        None,
    )
    .await
    .expect("unavailable spool result should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    assert!(commands.iter().any(|command| {
        matches!(command, InlineCommand::Diagnostic(diagnostic)
            if diagnostic.summary.contains("capture unavailable"))
    }));
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, InlineCommand::CollapsePtyBlock(_)))
    );
}
#[tokio::test]
async fn compact_pty_completion_emits_grouped_activity_without_live_preview() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::RUN_PTY_CMD,
        &serde_json::json!({"command": "printf first"}),
        &serde_json::json!({"stdout": "first\nsecond"}),
        true,
        None,
        None,
    )
    .await
    .expect("compact PTY output should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, InlineCommand::CollapsePtyBlock(_)))
    );
    assert!(
        !commands.iter().any(|command| {
            matches!(
                command,
                InlineCommand::AppendLine { .. } | InlineCommand::Inline { .. } | InlineCommand::ReplaceLast { .. }
            )
        }),
        "compact PTY completion must not flash a live output block"
    );
}
#[tokio::test]
async fn compact_pty_attention_keeps_command_summary_and_stderr_visible() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::RUN_PTY_CMD,
        &serde_json::json!({"command": "printf diagnostic"}),
        &serde_json::json!({"stdout": "normal output", "stderr": "diagnostic output"}),
        true,
        None,
        None,
    )
    .await
    .expect("compact PTY diagnostics should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        !commands.iter().any(|command| {
            matches!(command, InlineCommand::AppendToolOutputLine { segments, .. }
                if segments.iter().map(|segment| segment.text.as_str()).collect::<String>() == "• Ran printf")
        }),
        "the live header already names the command"
    );
    assert!(commands.iter().any(|command| {
        matches!(command, InlineCommand::Diagnostic(diagnostic)
            if diagnostic.summary.contains("stderr: diagnostic output"))
    }));
}
#[test]
fn compact_pty_failure_reuses_live_header_instead_of_duplicating_it() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let mut stats = SessionStats::default();
    let mut mcp = McpPanelState::default();
    let mut output_ctx = OutcomeContext {
        workspace_root: None,
        session_stats: &mut stats,
        renderer: &mut renderer,
        handle: &handle,
        mcp_panel_state: &mut mcp,
        vt_config: None::<&VTCodeConfig>,
    };
    let status = ToolExecutionStatus::Failure {
        error: ToolExecutionError::from_anyhow(
            tools::RUN_PTY_CMD,
            &anyhow::anyhow!("command failed"),
            0,
            false,
            false,
            Some("test"),
        ),
    };

    handle_non_success_common(&mut output_ctx, tools::RUN_PTY_CMD, &serde_json::json!({"command": "false"}), &status)
        .expect("compact PTY failure should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        !commands.iter().any(|command| {
            matches!(command, InlineCommand::AppendToolOutputLine { segments, .. }
                if segments.iter().map(|segment| segment.text.as_str()).collect::<String>().contains("• Ran false"))
        }),
        "the live header already names the failed command"
    );
    assert!(
        commands.iter().any(|command| {
            matches!(command, InlineCommand::Diagnostic(diagnostic) if diagnostic.summary.contains("command failed"))
        }),
        "the failure marker must stay visible"
    );
}
fn painted_text_excluding_captures(commands: &[InlineCommand]) -> String {
    fn segments_text(segments: &[InlineSegment]) -> String {
        segments.iter().map(|segment| segment.text.as_str()).collect()
    }
    let mut painted = String::new();
    for command in commands {
        match command {
            InlineCommand::RecordToolOutput { .. } => {}
            InlineCommand::Diagnostic(diagnostic) => {
                painted.push_str(&diagnostic.summary);
                painted.push('\n');
                painted.push_str(&diagnostic.agent_details);
            }
            InlineCommand::AppendLine { segments, .. } | InlineCommand::AppendToolOutputLine { segments, .. } => {
                painted.push_str(&segments_text(segments));
            }
            InlineCommand::Inline { segment, .. } => painted.push_str(&segment.text),
            InlineCommand::AppendLines { lines } => {
                for line in lines {
                    painted.push_str(&segments_text(&line.segments));
                }
            }
            InlineCommand::ReplaceLast { lines, .. } | InlineCommand::ReplaceTrailingPty { lines, .. } => {
                for line in lines {
                    painted.push_str(&segments_text(line));
                }
            }
            _ => {}
        }
        painted.push('\n');
    }
    painted
}

fn failed_clippy_payload() -> serde_json::Value {
    serde_json::json!({
        "exit_code": 101,
        "output": "Checking vtcode-safety v0.189.2\nerror[E0277]: `Vec<_>` is not a future\nerror: could not compile `vtcode-safety` (lib test) due to 2 previous errors\nwarning: build failed, waiting for other jobs to finish"
    })
}

#[tokio::test]
async fn compact_pty_failure_finalizes_to_suffix_row_with_error_excerpt() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::RUN_PTY_CMD,
        &serde_json::json!({"command": "cargo clippy --locked"}),
        &failed_clippy_payload(),
        false,
        None,
        None,
    )
    .await
    .expect("failed PTY result should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    let metadata = commands.iter().find_map(|command| match command {
        InlineCommand::CollapsePtyBlock(metadata) => Some(metadata),
        _ => None,
    });
    let metadata = metadata.expect("terminal PTY failure must finalize the live block");
    assert_eq!(metadata.suffix.as_deref(), Some("✗ exit 101"));

    let painted = painted_text_excluding_captures(&commands);
    assert!(painted.contains("error[E0277]"), "excerpt keeps the diagnostic: {painted}");
    assert!(painted.contains("could not compile"), "excerpt keeps the summary error: {painted}");
    assert!(!painted.contains("Checking vtcode-safety"), "excerpt drops progress lines: {painted}");
    assert!(!painted.contains("run error"), "no duplicate completion line: {painted}");
}

#[tokio::test]
async fn compact_pty_failure_under_quiet_finalizes_without_excerpt() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    renderer.set_communication_style(vtcode_commons::ui_protocol::CommunicationStyle::Quiet);

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::RUN_PTY_CMD,
        &serde_json::json!({"command": "cargo clippy --locked"}),
        &failed_clippy_payload(),
        false,
        None,
        None,
    )
    .await
    .expect("failed PTY result should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, InlineCommand::CollapsePtyBlock(metadata)
                if metadata.suffix.as_deref() == Some("✗ exit 101"))),
        "Quiet still collapses to the failure row"
    );
    let painted = painted_text_excluding_captures(&commands);
    assert!(!painted.contains("error[E0277]"), "Quiet paints no excerpt: {painted}");
}

#[tokio::test]
async fn compact_pty_failure_under_verbose_keeps_live_block() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    renderer.set_communication_style(vtcode_commons::ui_protocol::CommunicationStyle::Verbose);

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::RUN_PTY_CMD,
        &serde_json::json!({"command": "cargo clippy --locked"}),
        &failed_clippy_payload(),
        false,
        None,
        None,
    )
    .await
    .expect("failed PTY result should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, InlineCommand::CollapsePtyBlock(_))),
        "Verbose keeps the frozen live block as evidence"
    );
}

#[tokio::test]
async fn compact_command_output_emits_group_metadata_and_complete_capture() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let output = serde_json::json!({"stdout": "first\nsecond"});

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::EXECUTE_CODE,
        &serde_json::json!({"command": "printf first"}),
        &output,
        true,
        None,
        None,
    )
    .await
    .expect("compact command output should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    let capture_id = commands.iter().find_map(|command| match command {
        InlineCommand::RecordToolOutput { id, .. } => Some(*id),
        _ => None,
    });
    let activity = commands.iter().find_map(|command| match command {
        InlineCommand::AppendCompactActivity(activity) => Some(activity),
        _ => None,
    });

    let capture_id = capture_id.expect("complete command capture should be retained");
    let activity = activity.expect("compact command activity should be emitted");
    assert_eq!(activity.review_anchor, Some(capture_id));
    assert_eq!(activity.hidden_line_count, 2);
    assert_eq!(activity.display_text(), "• Ran a command · +2 lines");
    assert!(
        commands
            .iter()
            .all(|command| { !matches!(command, InlineCommand::AppendLine { .. } | InlineCommand::Inline { .. }) })
    );
}

fn compact_activities(commands: &[InlineCommand]) -> Vec<vtcode_commons::ui_protocol::CompactActivityMetadata> {
    commands
        .iter()
        .filter_map(|command| match command {
            InlineCommand::AppendCompactActivity(activity) | InlineCommand::ReplaceCompactActivity(activity) => {
                Some(activity.clone())
            }
            _ => None,
        })
        .collect()
}

/// Screenshot replay (2026-12-11): a pipe-backed `exec_command` whose shell
/// fragment fails on an unquoted `===…===` marker must finalize to one
/// suffix row instead of freezing the whole live block.
#[tokio::test]
async fn compact_exec_command_pipe_failure_finalizes_to_suffix_row() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let mut output = (0..50).map(|i| format!("src/file_{i}.rs:1")).collect::<Vec<_>>().join("\n");
    output.push_str("\nzsh:1: ===TOTAL_TOKIO_FILES=== not found");
    let command = "rg -c \"tokio::sync::Mutex\" --type rust | head -n 100; echo ===TOTAL_TOKIO_FILES===; rg -l \"Mutex<\" --type rust | wc -l";

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::EXEC_COMMAND,
        &serde_json::json!({"cmd": command, "command": command, "action": "run"}),
        &serde_json::json!({"output": output, "exit_code": 1}),
        false,
        None,
        None,
    )
    .await
    .expect("failed pipe exec result should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    let metadata = commands.iter().find_map(|command| match command {
        InlineCommand::CollapsePtyBlock(metadata) => Some(metadata),
        _ => None,
    });
    let metadata = metadata.expect("terminal pipe failure must finalize to a suffix row");
    assert_eq!(metadata.suffix.as_deref(), Some("✗ exit 1"));
    assert_eq!(metadata.facts.commands, 1);

    let painted = painted_text_excluding_captures(&commands);
    assert!(painted.contains("===TOTAL_TOKIO_FILES=== not found"), "excerpt keeps the shell error: {painted}");
    assert!(!painted.contains("src/file_0.rs:1"), "body head must not repaint: {painted}");
    assert!(!painted.contains("run error"), "no duplicate completion line: {painted}");
}

/// Non-PTTY command aliases (for example `bash`) reach the pipe branch, which
/// must finalize failures to the same suffix-row shape instead of painting
/// an expanded summary plus body.
#[tokio::test]
async fn compact_pipe_alias_failure_finalizes_to_suffix_row_and_flushes_group() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());

    render_tool_output_common(
        &mut renderer,
        &handle,
        "bash",
        &serde_json::json!({"command": "rg -c pattern --type rust | head -n 5; echo ===TOTAL===; exit 3"}),
        &serde_json::json!({
            "stdout": "first line\nerror: boom\nlast line",
            "stderr": "zsh:1: ===TOTAL=== not found",
            "exit_code": 3,
        }),
        false,
        None,
        None,
    )
    .await
    .expect("failed alias result should render");
    render_tool_output_common(
        &mut renderer,
        &handle,
        "bash",
        &serde_json::json!({"command": "printf second"}),
        &serde_json::json!({"stdout": "second output", "exit_code": 0}),
        true,
        None,
        None,
    )
    .await
    .expect("following alias result should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    let activities = compact_activities(&commands);
    assert_eq!(activities.len(), 2, "failure row and following success stay separate: {activities:?}");
    assert_eq!(activities[0].suffix.as_deref(), Some("✗ exit 3"));
    assert_eq!(activities[0].facts.commands, 1);
    assert_eq!(activities[1].suffix, None);
    assert_eq!(activities[1].facts.commands, 1, "success must not coalesce into the failure row");

    let painted = painted_text_excluding_captures(&commands);
    assert!(painted.contains("error: boom"), "excerpt keeps the diagnostic: {painted}");
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, InlineCommand::AppendToolOutputLine { segments, .. }
            if segments.iter().map(|segment| segment.text.as_str()).collect::<String>().contains("• Ran rg"))),
        "finalized failure must not also paint an expanded summary: {painted}"
    );
}

/// Regression: with separate stdout/stderr streams and no spool capture, the
/// excerpt must not append stderr a second time (painting it twice and
/// displacing a third distinct diagnostic).
#[tokio::test]
async fn compact_pipe_alias_failure_excerpt_does_not_duplicate_stderr() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());

    render_tool_output_common(
        &mut renderer,
        &handle,
        "bash",
        &serde_json::json!({"command": "printf diag"}),
        &serde_json::json!({
            "stdout": "error: first",
            "stderr": "error: second",
            "exit_code": 1,
        }),
        false,
        None,
        None,
    )
    .await
    .expect("failed alias result should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    let stderr_diagnostics = commands
        .iter()
        .filter(|command| {
            matches!(command, InlineCommand::Diagnostic(diagnostic)
                if diagnostic.summary.contains("error: second"))
        })
        .count();
    assert_eq!(stderr_diagnostics, 1, "stderr excerpt line must paint exactly once");
}

#[tokio::test]
async fn compact_pipe_alias_warning_finalizes_to_suffix_row() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());

    render_tool_output_common(
        &mut renderer,
        &handle,
        "bash",
        &serde_json::json!({"command": "printf warn"}),
        &serde_json::json!({"stdout": "ok output", "warning": "stale cache", "exit_code": 0}),
        true,
        None,
        None,
    )
    .await
    .expect("warning alias result should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    let activities = compact_activities(&commands);
    assert_eq!(activities.len(), 1, "warning must collapse to its own row: {activities:?}");
    assert_eq!(activities[0].suffix.as_deref(), Some("⚠ warnings"));

    let painted = painted_text_excluding_captures(&commands);
    assert!(painted.contains("stale cache"), "warning evidence stays visible: {painted}");
}

#[tokio::test]
async fn compact_pipe_alias_failure_under_verbose_keeps_expanded_summary() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    renderer.set_communication_style(vtcode_commons::ui_protocol::CommunicationStyle::Verbose);

    render_tool_output_common(
        &mut renderer,
        &handle,
        "bash",
        &serde_json::json!({"command": "printf boom"}),
        &serde_json::json!({"stdout": "error: boom", "exit_code": 3}),
        false,
        None,
        None,
    )
    .await
    .expect("verbose failed alias result should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    let activities = compact_activities(&commands);
    assert!(
        activities.iter().all(|activity| activity.suffix.is_none()),
        "Verbose keeps the expanded evidence shape, no suffix row: {activities:?}"
    );
    let painted = painted_text_excluding_captures(&commands);
    assert!(painted.contains("• Ran"), "Verbose keeps the expanded summary: {painted}");
    assert!(painted.contains("error: boom"), "Verbose keeps the failure body: {painted}");
}

/// A successful PTY result with distinct stderr is attention-worthy, but the
/// body still collapses: one compact row plus the stderr evidence line.
#[tokio::test]
async fn compact_pty_success_with_stderr_collapses_to_row_and_keeps_evidence() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::RUN_PTY_CMD,
        &serde_json::json!({"command": "printf diagnostic"}),
        &serde_json::json!({"stdout": "normal output", "stderr": "diagnostic output"}),
        true,
        None,
        None,
    )
    .await
    .expect("successful PTY result with stderr should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, InlineCommand::CollapsePtyBlock(metadata)
            if metadata.suffix.is_none())),
        "successful artifact result must collapse the live block to a compact row"
    );
    let painted = painted_text_excluding_captures(&commands);
    assert!(painted.contains("stderr: diagnostic output"), "stderr evidence stays visible: {painted}");
    assert!(!painted.contains("normal output"), "collapsed body must not repaint: {painted}");
}

#[tokio::test]
async fn a_command_left_running_says_so_in_its_compact_row() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let running = serde_json::json!({
        "output": "listening on 3000",
        "session_id": "run-1",
        "is_exited": false,
        "next_continue_args": {"session_id": "run-1"},
    });
    let exited = serde_json::json!({"output": "done", "is_exited": true, "exit_code": 0});

    for (command, output) in [("npm run dev", &running), ("ls", &exited)] {
        render_tool_output_common(
            &mut renderer,
            &handle,
            tools::RUN_PTY_CMD,
            &serde_json::json!({"command": command}),
            output,
            true,
            None,
            None,
        )
        .await
        .expect("PTY result should render");
    }

    let rows = std::iter::from_fn(|| receiver.try_recv().ok())
        .filter_map(|command| match command {
            InlineCommand::CollapsePtyBlock(activity) => Some(activity.display_text()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(rows, ["• Ran a command · +1 line · in background", "• Ran a command · +1 line"]);
}
