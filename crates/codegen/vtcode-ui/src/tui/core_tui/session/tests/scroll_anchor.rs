#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use super::helpers::*;
use crate::tui::core_tui::types::InlineTranscriptLine;
use vtcode_commons::diagnostics::{DiagnosticSeverity, legacy_diagnostic};

fn anchored_session() -> Session {
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    for index in 0..40 {
        session.push_line(InlineMessageKind::Agent, vec![make_segment(&format!("line-{index}"))]);
    }
    let _ = visible_transcript(&mut session);
    session.scroll_page_up();
    assert!(session.scroll_offset() > 0, "precondition: reader is scrolled up");
    session
}

#[test]
fn scroll_anchor_push_line_preserves_view_when_scrolled_up() {
    let mut session = anchored_session();
    let before = visible_transcript(&mut session);

    session.push_line(InlineMessageKind::Agent, vec![make_segment("new event")]);

    let after = visible_transcript(&mut session);
    assert_eq!(before, after, "appending a line must not move a scrolled-up reader");
}

#[test]
fn scroll_anchor_append_inline_preserves_view_when_scrolled_up() {
    let mut session = anchored_session();
    let before = visible_transcript(&mut session);

    session.append_inline(InlineMessageKind::Agent, make_segment("\nstreamed growth"));

    let after = visible_transcript(&mut session);
    assert_eq!(before, after, "streamed growth must not move a scrolled-up reader");
}

#[test]
fn scroll_anchor_at_bottom_stays_pinned_after_push_line() {
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    for index in 0..40 {
        session.push_line(InlineMessageKind::Agent, vec![make_segment(&format!("line-{index}"))]);
    }
    assert_eq!(session.scroll_offset(), 0, "precondition: reader is at the bottom");

    session.push_line(InlineMessageKind::Agent, vec![make_segment("tail")]);

    assert_eq!(session.scroll_offset(), 0, "bottom-following reader must stay pinned");
    let visible = visible_transcript(&mut session);
    assert!(visible.iter().any(|line| line.contains("tail")), "new tail line must be visible: {visible:?}");
}

#[test]
fn scroll_anchor_eviction_preserves_offset_when_scrolled_up() {
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    for index in 0..ui::TUI_TRANSCRIPT_MAX_MSGS {
        session.push_line(InlineMessageKind::Agent, vec![make_segment(&format!("line-{index}"))]);
    }
    let _ = visible_transcript(&mut session);
    session.scroll_page_up();
    let before_offset = session.scroll_offset();
    assert!(before_offset > 0, "precondition: reader is scrolled up");

    session.push_line(InlineMessageKind::Agent, vec![make_segment("triggers eviction")]);

    assert!(session.evicted_message_count > 0, "precondition: eviction ran");
    assert_eq!(
        session.scroll_offset(),
        before_offset,
        "front eviction must not change the offset-from-bottom anchor"
    );
}

#[test]
fn scroll_anchor_append_line_command_preserves_view_when_scrolled_up() {
    let mut session = anchored_session();
    let before = visible_transcript(&mut session);

    session.handle_command(InlineCommand::AppendLine {
        kind: InlineMessageKind::Agent,
        segments: vec![make_segment("runtime event")],
    });

    let after = visible_transcript(&mut session);
    assert_eq!(before, after, "AppendLine command must not move a scrolled-up reader");
}

#[test]
fn scroll_anchor_append_lines_command_preserves_view_when_scrolled_up() {
    let mut session = anchored_session();
    let before = visible_transcript(&mut session);

    session.handle_command(InlineCommand::AppendLines {
        lines: vec![
            InlineTranscriptLine {
                kind: InlineMessageKind::Agent,
                segments: vec![make_segment("event-a")],
            },
            InlineTranscriptLine {
                kind: InlineMessageKind::Agent,
                segments: vec![make_segment("event-b")],
            },
        ],
    });

    let after = visible_transcript(&mut session);
    assert_eq!(before, after, "AppendLines command must not move a scrolled-up reader");
}

#[test]
fn scroll_anchor_diagnostic_upsert_preserves_view_when_scrolled_up() {
    let mut session = anchored_session();
    let before = visible_transcript(&mut session);

    session.handle_command(InlineCommand::Diagnostic(Box::new(legacy_diagnostic(
        DiagnosticSeverity::Info,
        "diagnostic event",
        "scroll-anchor-test".to_string(),
    ))));

    let after = visible_transcript(&mut session);
    assert_eq!(before, after, "diagnostic upsert must not move a scrolled-up reader");
}
