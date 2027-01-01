//! Silent host-session renderer: interactions survive, line rendering does not.

use super::*;
use crate::ui::InlineCommand;
use crate::utils::transcript;
use std::sync::{Arc, Mutex};
use vtcode_commons::diagnostics::{Diagnostic, DiagnosticSeverity};

fn silent_renderer() -> (AnsiRenderer, tokio::sync::mpsc::UnboundedReceiver<InlineCommand>) {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let renderer = AnsiRenderer::with_inline_ui_silent(InlineHandle::new_for_tests(sender), Default::default());
    (renderer, receiver)
}

#[test]
#[serial_test::serial(transcript_state)]
fn silent_renderer_suppresses_line_and_markdown_commands_but_records_transcript() {
    transcript::clear();
    let (mut renderer, mut receiver) = silent_renderer();

    assert!(renderer.supports_inline_ui());
    assert!(renderer.prefers_untruncated_output());
    assert!(renderer.writes_to_inline_sink());
    assert!(
        !renderer.supports_streaming_markdown(),
        "silent host sessions must accumulate deltas and render one final body"
    );

    renderer.begin_turn_message_timestamp();
    renderer
        .line(MessageStyle::Response, "**final** answer\nwith a second line")
        .unwrap();
    renderer.line(MessageStyle::Output, "tool body").unwrap();
    renderer.line(MessageStyle::User, "prompt").unwrap();
    renderer.push("buffered");
    renderer.flush(MessageStyle::Info).unwrap();
    renderer.hyperlink_line(MessageStyle::Info, "https://example.com").unwrap();
    renderer.inline_with_style(MessageStyle::Info, "inline").unwrap();
    renderer
        .line_with_override_style(MessageStyle::Info, MessageStyle::Tool.style(), "custom")
        .unwrap();
    renderer.render_markdown_output(MessageStyle::ToolDetail, "**detail**").unwrap();
    renderer
        .transcript_batch(|renderer| renderer.line(MessageStyle::Info, "batched silent row"))
        .unwrap();
    renderer
        .line(MessageStyle::Info, "bell\u{7}backspace\u{8}formfeed\u{c}delete\u{7f}")
        .unwrap();
    assert_eq!(renderer.stream_markdown_response("streamed **snapshot**", 2).unwrap(), 0);
    renderer.finish_streamed_response().unwrap();
    renderer.render_compact_command_activity("cargo check", None, None).unwrap();
    renderer
        .collapse_pty_block_to_compact_activity("cargo build", None, None)
        .unwrap();
    renderer.clear_screen();
    renderer.record_diff_review(vtcode_commons::ui_protocol::DiffReviewAnchor {
        file_path: "src/lib.rs".into(),
        unified: "diff".into(),
        omitted_lines: 0,
        notice: "view diff".into(),
    });
    renderer.finish_turn_message_timestamp().unwrap();

    assert!(
        receiver.try_recv().is_err(),
        "silent renderer must not queue transcript line, markdown, compact, or footer commands"
    );
    let log = transcript::snapshot();
    assert!(log.iter().any(|line| line.contains("**final** answer\nwith a second line")), "{log:?}");
    assert!(log.iter().any(|line| line.contains("tool body")), "{log:?}");
    assert!(log.iter().any(|line| line == "prompt"), "{log:?}");
    assert!(log.iter().any(|line| line.contains("https://example.com")), "{log:?}");
    assert!(log.iter().any(|line| line.contains("**detail**")), "{log:?}");
    assert!(log.iter().any(|line| line == "batched silent row"), "{log:?}");
    assert!(
        log.iter().any(|line| line == "bellbackspaceformfeeddelete"),
        "silent transcript entries must strip residual C0/DEL controls: {log:?}"
    );
    let compact_rows = log.iter().filter(|line| line.contains("Ran ")).collect::<Vec<_>>();
    assert_eq!(compact_rows.len(), 1, "compact activity must replace the prior transcript row: {log:?}");
    assert!(compact_rows[0].contains("Ran 2 commands"), "{log:?}");
    assert!(!compact_rows[0].contains("lines"), "compact summaries omit output-size counters: {log:?}");
    assert!(log.iter().all(|line| !line.contains("Ran a command")), "{log:?}");
    transcript::clear();
}

#[test]
#[serial_test::serial(transcript_state)]
fn silent_renderer_preserves_modals_and_diagnostic_persistence() {
    transcript::clear();
    let (mut renderer, mut receiver) = silent_renderer();
    let persisted = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&persisted);
    renderer.set_diagnostic_sink(Arc::new(move |diagnostic| {
        sink.lock().unwrap().push(diagnostic.clone());
        Ok(())
    }));

    renderer.show_list_modal("Pick", vec!["One".into()], Vec::new(), None, None);
    assert!(
        matches!(receiver.try_recv(), Ok(InlineCommand::ShowTransient { .. })),
        "list modal interaction must reach the host pump"
    );
    renderer.show_secure_prompt_modal("Secret", vec!["Enter token".into()], "Token".into());
    assert!(
        matches!(receiver.try_recv(), Ok(InlineCommand::ShowTransient { .. })),
        "secure prompt interaction must reach the host pump"
    );
    renderer.close_modal();
    assert!(
        matches!(receiver.try_recv(), Ok(InlineCommand::CloseTransient)),
        "modal close must reach the host pump"
    );

    let diagnostic = Diagnostic {
        severity: DiagnosticSeverity::Warning,
        code: "host.warning".into(),
        summary: "Host warning".into(),
        agent_details: "password=private-value".into(),
        correlation_id: "host-1".into(),
        actions: Vec::new(),
    };
    renderer.diagnostic(&diagnostic).unwrap();

    assert_eq!(persisted.lock().unwrap().len(), 1, "diagnostic must still persist");
    assert!(!persisted.lock().unwrap()[0].agent_details.contains("private-value"));
    assert!(receiver.try_recv().is_err(), "silent renderer must not queue Diagnostic display commands");
    let log = transcript::snapshot();
    assert!(log.iter().any(|line| line.contains("Host warning")), "{log:?}");
    transcript::clear();
}

#[test]
#[serial_test::serial(transcript_state)]
fn silent_renderer_reports_output_of_a_submission_without_a_turn() {
    use vtcode_ui::tui::app::SubmissionPhase;

    transcript::clear();
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut renderer = AnsiRenderer::with_inline_ui_silent(handle.clone(), Default::default());

    handle.set_submission_phase(SubmissionPhase::Accepted);
    renderer.line(MessageStyle::Info, "Model: x\nTrust: y").unwrap();
    renderer.line(MessageStyle::Error, "Failed to reload configuration").unwrap();
    handle.set_submission_phase(SubmissionPhase::TurnStarted);
    renderer.line(MessageStyle::Response, "answer").unwrap();

    let reported: Vec<_> = std::iter::from_fn(|| receiver.try_recv().ok())
        .filter_map(|command| match command {
            InlineCommand::AppendLines { lines } => Some(lines),
            _ => None,
        })
        .flatten()
        .map(|line| (line.kind, line.segments.iter().map(|segment| segment.text.as_str()).collect::<String>()))
        .collect();
    assert_eq!(
        reported,
        [
            (InlineMessageKind::Info, "Model: x".to_string()),
            (InlineMessageKind::Info, "Trust: y".to_string()),
            (InlineMessageKind::Error, "Failed to reload configuration".to_string()),
        ]
    );
    transcript::clear();
}
