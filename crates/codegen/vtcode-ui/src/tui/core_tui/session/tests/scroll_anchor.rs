#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use super::helpers::*;
use crate::tui::core_tui::types::InlineTranscriptLine;
use vtcode_commons::diagnostics::{DiagnosticSeverity, legacy_diagnostic};

fn anchored_session() -> AppSession {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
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
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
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

/// Metrics invalidated between scrolling and appending (the steady-state
/// streaming sequence) must not corrupt the captured anchor; the next
/// append re-pins by content, not by height delta.
#[test]
fn scroll_anchor_push_line_after_metrics_invalidation_preserves_view() {
    let mut session = anchored_session();
    let before = visible_transcript(&mut session);

    session.invalidate_scroll_metrics();
    session.push_line(InlineMessageKind::Agent, vec![make_segment("new event")]);

    let after = visible_transcript(&mut session);
    assert_eq!(before, after, "append after metrics invalidation must not move a scrolled-up reader");
}

/// Growth/shrinkage *above* the viewport must not move the viewed content:
/// expanding a diagnostic above the reader changes total height without
/// touching the viewed lines.
#[test]
fn scroll_anchor_diagnostic_toggle_above_view_preserves_view() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.handle_command(InlineCommand::Diagnostic(Box::new(legacy_diagnostic(
        DiagnosticSeverity::Info,
        "diagnostic event\ndiagnostic details line one\ndiagnostic details line two",
        "scroll-anchor-test".to_string(),
    ))));
    for index in 0..40 {
        session.push_line(InlineMessageKind::Agent, vec![make_segment(&format!("line-{index}"))]);
    }
    let _ = visible_transcript(&mut session);
    session.scroll_page_up();
    let before = visible_transcript(&mut session);

    assert!(session.toggle_diagnostic(0), "precondition: diagnostic at line 0 toggles");

    let after = visible_transcript(&mut session);
    assert_eq!(before, after, "expanding content above the viewport must not move a scrolled-up reader");
}

/// Front-eviction while anchored mid-transcript must keep the exact viewed
/// lines, not merely the numeric offset-from-bottom.
#[test]
fn scroll_anchor_eviction_preserves_exact_view_when_scrolled_up() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    for index in 0..ui::TUI_TRANSCRIPT_MAX_MSGS {
        session.push_line(InlineMessageKind::Agent, vec![make_segment(&format!("line-{index}"))]);
    }
    let _ = visible_transcript(&mut session);
    session.scroll_page_up();
    let before = visible_transcript(&mut session);

    session.push_line(InlineMessageKind::Agent, vec![make_segment("triggers eviction")]);

    assert!(session.evicted_message_count > 0, "precondition: eviction ran");
    let after = visible_transcript(&mut session);
    assert_eq!(before, after, "front eviction must not move a scrolled-up reader's exact view");
}

/// When the anchored line itself is evicted, the view clamps to the first
/// surviving line and follow state stays derived from the offset (no
/// stale `user_scrolled` at offset 0, no silent re-pin to the tail).
#[test]
fn scroll_anchor_evicted_anchor_clamps_to_first_surviving_line() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    for index in 0..ui::TUI_TRANSCRIPT_MAX_MSGS {
        session.push_line(InlineMessageKind::Agent, vec![make_segment(&format!("line-{index}"))]);
    }
    let _ = visible_transcript(&mut session);
    // Scroll all the way to the top: anchor sits on line-0, which the next
    // eviction batch removes.
    session.scroll_to_top();
    let at_top = visible_transcript(&mut session);
    assert!(at_top.iter().any(|row| row.trim() == "line-0"), "precondition: viewing line-0, got: {at_top:?}");

    session.push_line(InlineMessageKind::Agent, vec![make_segment("triggers eviction")]);

    assert!(session.evicted_message_count > 0, "precondition: eviction ran");
    let after = visible_transcript(&mut session);
    let first_surviving = format!("line-{}", session.evicted_message_count);
    assert!(
        after.iter().any(|row| row.trim() == first_surviving),
        "evicted anchor must clamp to first surviving line {first_surviving}, got: {after:?}"
    );
    assert_eq!(
        session.user_scrolled,
        session.scroll_manager.offset() != 0,
        "user_scrolled must stay derived from offset"
    );
}
