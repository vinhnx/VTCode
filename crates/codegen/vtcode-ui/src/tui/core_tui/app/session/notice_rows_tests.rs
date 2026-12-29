//! Rows printed beside a running turn stay out of the turn's live block.

use super::*;
use crate::tui::core_tui::types::{InlineTextStyle, InlineTheme, InlineTranscriptLine};

fn row(text: &str) -> Vec<InlineSegment> {
    vec![InlineSegment {
        text: text.to_string(),
        style: Arc::new(InlineTextStyle::default()),
    }]
}

fn texts(session: &AppSession) -> Vec<String> {
    session
        .core
        .lines
        .iter()
        .map(|line| line.segments.iter().map(|segment| segment.text.as_str()).collect())
        .collect()
}

fn aside(session: &mut AppSession, text: &str) {
    session.handle_command(InlineCommand::AppendAside {
        lines: vec![InlineTranscriptLine { kind: InlineMessageKind::Info, segments: row(text) }],
    });
}

fn replace(session: &mut AppSession, count: usize, kind: InlineMessageKind, rows: &[&str]) {
    session.handle_command(InlineCommand::ReplaceLast {
        count,
        kind,
        lines: rows.iter().map(|text| row(text)).collect(),
        link_ranges: None,
    });
}

#[test]
fn a_live_block_grows_above_a_row_printed_beside_it() {
    for kind in [InlineMessageKind::Agent, InlineMessageKind::Pty] {
        let mut session = AppSession::new(InlineTheme::default(), None, 20);
        session.core.lines.clear();
        replace(&mut session, 0, kind, &["one", "two"]);
        aside(&mut session, "Stopped session 7.");
        replace(&mut session, 2, kind, &["one", "two", "three"]);

        assert_eq!(texts(&session), ["one", "two", "three", "Stopped session 7."], "{kind:?}");
    }
}

#[test]
fn a_new_block_starts_below_the_row() {
    let mut session = AppSession::new(InlineTheme::default(), None, 20);
    session.core.lines.clear();
    aside(&mut session, "Stopped session 7.");
    replace(&mut session, 0, InlineMessageKind::Pty, &["$ ls"]);
    replace(&mut session, 1, InlineMessageKind::Pty, &["$ ls", "a.rs"]);

    assert_eq!(texts(&session), ["Stopped session 7.", "$ ls", "a.rs"]);
}

#[test]
fn a_polled_session_keeps_one_block_above_the_row() {
    let mut session = AppSession::new(InlineTheme::default(), None, 20);
    session.core.lines.clear();
    let poll = |session: &mut AppSession, rows: &[&str]| {
        session.handle_command(InlineCommand::ReplaceTrailingPty {
            owner: Some("s1".to_string()),
            lines: rows.iter().map(|text| row(text)).collect(),
            link_ranges: None,
        });
    };
    poll(&mut session, &["$ watch"]);
    aside(&mut session, "Tool summaries: expanded");
    poll(&mut session, &["$ watch", "tick"]);

    assert_eq!(texts(&session), ["$ watch", "tick", "Tool summaries: expanded"]);
}
