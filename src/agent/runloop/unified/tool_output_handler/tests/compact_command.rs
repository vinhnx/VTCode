use super::*;

#[tokio::test]
async fn compact_command_capture_keeps_follow_up_guidance() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let output = serde_json::json!({
        "stdout": "command output",
        "next_action": "Review the result before continuing."
    });

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::EXECUTE_CODE,
        &serde_json::json!({"command": "printf guidance"}),
        &output,
        true,
        None,
        None,
    )
    .await
    .expect("guidance-bearing command output should render");

    let capture = std::iter::from_fn(|| receiver.try_recv().ok()).find_map(|command| match command {
        InlineCommand::RecordToolOutput { lines, .. } => Some(lines),
        _ => None,
    });
    let capture = capture.expect("complete command capture should be retained");
    assert!(capture.iter().any(|line| line.contains("Review the result before continuing.")));
}
#[tokio::test]
async fn compact_command_capture_keeps_structured_result_metadata() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let output = serde_json::json!({
        "stdout": "command output",
        "generated_files": {
            "count": 1,
            "files": ["src/generated.rs"],
            "summary": "Generated one file"
        },
        "metadata_flag": false,
        "metadata_count": 0,
        "fallback_tool": tools::CODE_SEARCH,
        "fallback_tool_args": {"query": "generated"},
        "stderr_preview": "no stderr was emitted"
    });

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::EXECUTE_CODE,
        &serde_json::json!({"command": "generate"}),
        &output,
        true,
        None,
        None,
    )
    .await
    .expect("structured command output should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    let capture = commands.iter().find_map(|command| match command {
        InlineCommand::RecordToolOutput { lines, .. } => Some(lines.join("\n")),
        _ => None,
    });
    let capture = capture.expect("complete command capture should be retained");
    assert!(capture.contains("structured output"));
    assert!(capture.contains("generated_files"));
    assert!(capture.contains("src/generated.rs"));
    assert!(capture.contains("metadata_flag"));
    assert!(capture.contains("metadata_count"));
    assert!(capture.contains("fallback_tool"));
    assert!(capture.contains("fallback_tool_args"));
    assert!(capture.contains("stderr_preview"));

    let visible_text = commands
        .iter()
        .filter_map(|command| match command {
            InlineCommand::AppendLine { segments, .. } => {
                Some(segments.iter().map(|segment| segment.text.as_str()).collect::<String>())
            }
            InlineCommand::Inline { segment, .. } => Some(segment.text.clone()),
            InlineCommand::Diagnostic(diagnostic) => Some(diagnostic.summary.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(visible_text.contains("generated_files"));
    assert!(visible_text.contains("src/generated.rs"));
}
#[tokio::test]
async fn expanded_command_summary_carries_capture_identity() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    renderer.set_tool_display_mode(vtcode_core::config::ToolDisplayMode::Expanded);

    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::EXECUTE_CODE,
        &serde_json::json!({"command": "printf identity"}),
        &serde_json::json!({"stdout": "captured output"}),
        true,
        None,
        None,
    )
    .await
    .expect("expanded command output should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    let capture_id = commands.iter().find_map(|command| match command {
        InlineCommand::RecordToolOutput { id, .. } => Some(*id),
        _ => None,
    });
    let summary_id = commands.iter().find_map(|command| match command {
        InlineCommand::AppendToolOutputLine { id, .. } => Some(*id),
        _ => None,
    });

    assert_eq!(summary_id, capture_id);
}
#[tokio::test]
async fn routine_tool_warning_extras_follow_communication_style() {
    use vtcode_commons::ui_protocol::CommunicationStyle;
    // (style, tool, warning visible): routine tools keep warning rows only
    // under Verbose; command tools keep them under Balanced and Verbose.
    for (style, tool, args, visible) in [
        (CommunicationStyle::Balanced, tools::TASK_TRACKER, serde_json::json!({}), false),
        (CommunicationStyle::Verbose, tools::TASK_TRACKER, serde_json::json!({}), true),
        (
            CommunicationStyle::Balanced,
            tools::EXECUTE_CODE,
            serde_json::json!({"command": "printf warn"}),
            true,
        ),
        (CommunicationStyle::Quiet, tools::EXECUTE_CODE, serde_json::json!({"command": "printf warn"}), false),
    ] {
        let (sender, mut receiver) = unbounded_channel();
        let handle = InlineHandle::new_for_tests(sender);
        let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
        renderer.set_communication_style(style);
        render_tool_output_common(
            &mut renderer,
            &handle,
            tool,
            &args,
            &serde_json::json!({"warning": "stale cache"}),
            true,
            None,
            None,
        )
        .await
        .expect("warning-bearing output should render");
        let visible_text = std::iter::from_fn(|| receiver.try_recv().ok()).fold(String::new(), |mut text, command| {
            match command {
                InlineCommand::AppendLine { segments, .. } => {
                    for segment in segments {
                        text.push_str(segment.text.as_str());
                    }
                }
                InlineCommand::Inline { segment, .. } => text.push_str(segment.text.as_str()),
                // Warning extras route through the legacy diagnostic
                // adapter, so visible warnings arrive as incidents.
                InlineCommand::Diagnostic(diagnostic) => {
                    text.push_str(&diagnostic.summary);
                    text.push_str(&diagnostic.agent_details);
                }
                _ => {}
            }
            text
        });
        assert_eq!(visible_text.contains("stale cache"), visible, "{style:?} {tool} warning visible={visible}");
    }
}

async fn painted_capture_text(
    style: vtcode_commons::ui_protocol::CommunicationStyle,
    tool: &str,
    args: serde_json::Value,
    output: serde_json::Value,
) -> String {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    renderer.set_communication_style(style);
    render_tool_output_common(&mut renderer, &handle, tool, &args, &output, true, None, None)
        .await
        .expect("capture should render");
    std::iter::from_fn(|| receiver.try_recv().ok()).fold(String::new(), |mut text, command| {
        match command {
            InlineCommand::Diagnostic(diagnostic) => {
                text.push_str(&diagnostic.summary);
                text.push_str(&diagnostic.agent_details);
            }
            InlineCommand::AppendLine { segments, .. } => {
                for segment in segments {
                    text.push_str(segment.text.as_str());
                }
            }
            _ => {}
        }
        text
    })
}

#[tokio::test]
async fn degraded_capture_notice_paints_in_every_style() {
    use vtcode_commons::ui_protocol::CommunicationStyle;
    for style in [
        CommunicationStyle::Balanced,
        CommunicationStyle::Quiet,
        CommunicationStyle::Verbose,
    ] {
        // Terminal command whose spool cannot be loaded: degraded evidence.
        let painted = painted_capture_text(
            style,
            tools::EXEC_COMMAND,
            serde_json::json!({"cmd": "cargo check"}),
            serde_json::json!({"spool_path": "/tmp/vtcode-spool/missing-output.txt", "exit_code": 0}),
        )
        .await;
        assert!(
            painted.contains("Complete command output capture unavailable."),
            "{style:?} must keep the degraded-evidence notice"
        );
    }
}

/// Sessions 20261121T151315Z, 20261123T073213Z, 20261125T033140Z,
/// 20261127T101930Z: spooled non-shell results and every poll of a running
/// command claimed the capture was unavailable.
#[tokio::test]
async fn spooled_non_shell_results_and_running_polls_do_not_claim_degraded_capture() {
    use vtcode_commons::ui_protocol::CommunicationStyle;
    for (tool, args, output) in [
        (
            tools::TASK_TRACKER,
            serde_json::json!({}),
            serde_json::json!({"spool_path": "/tmp/vtcode-spool/output.jsonl"}),
        ),
        (
            tools::EXEC_COMMAND,
            serde_json::json!({"cmd": "cargo check"}),
            serde_json::json!({"spool_path": "/tmp/vtcode-spool/missing-output.txt", "session_id": "run-1"}),
        ),
    ] {
        let painted = painted_capture_text(CommunicationStyle::Balanced, tool, args, output).await;
        assert!(!painted.contains("Complete command output capture unavailable."), "{tool}: {painted}");
    }
}

#[tokio::test]
async fn compact_warning_remains_visible_and_flushes_command_group() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());

    renderer
        .render_compact_command_activity("printf first", 0, None, None)
        .expect("seed compact command should render");
    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::EXECUTE_CODE,
        &serde_json::json!({"command": "printf warning"}),
        &serde_json::json!({"warning": "no results"}),
        true,
        None,
        None,
    )
    .await
    .expect("warning command should render");
    render_tool_output_common(
        &mut renderer,
        &handle,
        tools::EXECUTE_CODE,
        &serde_json::json!({"command": "printf second"}),
        &serde_json::json!({"stdout": "second output"}),
        true,
        None,
        None,
    )
    .await
    .expect("following command should render");

    let commands = std::iter::from_fn(|| receiver.try_recv().ok()).collect::<Vec<_>>();
    let activities = commands
        .iter()
        .filter_map(|command| match command {
            InlineCommand::AppendCompactActivity(activity) | InlineCommand::ReplaceCompactActivity(activity) => {
                Some(activity)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let visible_text = commands
        .iter()
        .filter_map(|command| match command {
            InlineCommand::AppendLine { segments, .. } => {
                Some(segments.iter().map(|segment| segment.text.as_str()).collect::<String>())
            }
            InlineCommand::Inline { segment, .. } => Some(segment.text.clone()),
            InlineCommand::Diagnostic(diagnostic) => Some(diagnostic.summary.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");

    assert_eq!(activities.len(), 2);
    assert!(activities.iter().all(|activity| activity.facts.commands == 1));
    assert!(visible_text.contains("no results"));
}
#[tokio::test]
async fn compact_warning_flushes_non_pty_command_alias_group() {
    let (sender, mut receiver) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());

    renderer
        .render_compact_command_activity("printf first", 0, None, None)
        .expect("seed compact command should render");
    render_tool_output_common(
        &mut renderer,
        &handle,
        "bash",
        &serde_json::json!({"command": "printf warning"}),
        &serde_json::json!({"warning": "no results"}),
        true,
        None,
        None,
    )
    .await
    .expect("non-PTY warning command should render");
    render_tool_output_common(
        &mut renderer,
        &handle,
        "bash",
        &serde_json::json!({"command": "printf second"}),
        &serde_json::json!({"stdout": "second output"}),
        true,
        None,
        None,
    )
    .await
    .expect("following command should render");

    let activities = std::iter::from_fn(|| receiver.try_recv().ok())
        .filter_map(|command| match command {
            InlineCommand::AppendCompactActivity(activity) | InlineCommand::ReplaceCompactActivity(activity) => {
                Some(activity)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(activities.len(), 2);
    assert!(activities.iter().all(|activity| activity.facts.commands == 1));
}
