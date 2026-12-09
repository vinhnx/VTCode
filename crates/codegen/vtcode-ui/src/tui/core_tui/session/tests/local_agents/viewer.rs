//! Subagent transcript viewer opened from the local agents panel.

use super::*;
use crate::tui::core_tui::types::InlineTranscriptLine;

fn rows(prefix: &str, count: usize) -> Vec<InlineTranscriptLine> {
    (0..count)
        .map(|index| InlineTranscriptLine {
            kind: InlineMessageKind::Agent,
            segments: vec![make_segment(&format!("{prefix} {index}"))],
        })
        .collect()
}

fn stream(session: &mut AppSession, id: &str, lines: Vec<InlineTranscriptLine>) {
    session.handle_command(app_types::InlineCommand::SetSubagentTranscript { id: id.to_string(), lines });
}

/// A busy turn with the panel open on one delegated child, as while the
/// parent agent waits on it.
fn busy_session_with_child() -> AppSession {
    let mut session = app_session_with_input("", 0);
    session.handle_command(app_types::InlineCommand::SetActivityState(ActivityState::Building));
    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Delegated)],
    });
    assert!(session.local_agents_visible(), "a new child auto-opens the panel");
    session
}

fn open_viewer(session: &mut AppSession) {
    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(&event, Some(app_types::InlineEvent::WatchSubagentTranscript(Some(id))) if id == "agent-1"),
        "Enter asks the host to stream the child, never submits a queued command: {event:?}"
    );
}

#[test]
fn enter_opens_the_viewer_immediately_during_a_busy_turn() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);

    assert_eq!(session.subagent_viewer_probe(), Some(("agent-1".to_string(), 0, 0)));
    let lines = rendered_app_session_lines(&mut session, 30);
    assert!(
        lines
            .iter()
            .any(|line| line.contains("Subagent") && line.contains("rust-engineer") && line.contains("running")),
        "title names the child and its status: {lines:?}"
    );
    assert!(lines.iter().any(|line| line.contains("Loading transcript…")), "{lines:?}");
}

#[test]
fn streamed_rows_render_like_the_main_transcript_and_other_children_are_ignored() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);

    stream(&mut session, "agent-other", rows("foreign", 3));
    assert_eq!(session.subagent_viewer_probe().map(|probe| probe.1), Some(0), "rows for another child are dropped");

    stream(&mut session, "agent-1", rows("child row", 3));
    assert_eq!(session.subagent_viewer_probe().map(|probe| probe.1), Some(3));
    let lines = rendered_app_session_lines(&mut session, 30);
    assert!(lines.iter().any(|line| line.contains("child row 2")), "{lines:?}");
    assert!(!lines.iter().any(|line| line.contains("Loading transcript")), "{lines:?}");
}

#[test]
fn appended_rows_keep_the_readers_scroll_and_rewrites_rebuild() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);
    stream(&mut session, "agent-1", rows("row", 80));
    let _ = rendered_app_session_lines(&mut session, 30);

    assert!(
        session
            .process_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE))
            .is_none()
    );
    let scrolled = session.subagent_viewer_probe().map(|probe| probe.2).unwrap_or_default();
    assert!(scrolled > 0, "PageUp scrolls the child transcript");

    let mut grown = rows("row", 80);
    grown.extend(rows("new", 4));
    stream(&mut session, "agent-1", grown);
    let (_, count, offset) = session.subagent_viewer_probe().unwrap();
    assert_eq!(count, 84, "only the new rows are appended");
    assert!(offset >= scrolled, "a reader scrolled up stays on the rows they read");

    stream(&mut session, "agent-1", rows("rewritten", 5));
    assert_eq!(session.subagent_viewer_probe().map(|probe| probe.1), Some(5), "a rewrite rebuilds the view");
}

#[test]
fn escape_closes_the_viewer_back_to_the_panel_and_stops_the_stream() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);

    let typed = session.process_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert!(typed.is_none(), "the viewer is modal: keys never reach the composer");
    assert_eq!(session.core.input_manager.content(), "");

    let closed = session.process_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(matches!(closed, Some(app_types::InlineEvent::WatchSubagentTranscript(None))), "{closed:?}");
    assert_eq!(session.subagent_viewer_probe(), None);
    assert!(session.local_agents_visible(), "closing returns to the local agents panel");

    stream(&mut session, "agent-1", rows("late", 2));
    assert_eq!(session.subagent_viewer_probe(), None, "late rows never reopen a closed viewer");
}

#[test]
fn enter_on_a_background_row_still_inspects_through_the_command() {
    let mut session = app_session_with_input("", 0);
    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![sample_local_agent_entry(app_types::LocalAgentKind::Background)],
    });
    session.handle_command(app_types::InlineCommand::ShowTransient {
        request: Box::new(app_types::TransientRequest::LocalAgents(app_types::LocalAgentsTransientRequest {
            visible: Some(true),
        })),
    });

    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(&event, Some(app_types::InlineEvent::Submit(value)) if value == "/subprocesses inspect agent-1"),
        "{event:?}"
    );
    assert_eq!(session.subagent_viewer_probe(), None);
}

#[test]
fn a_host_close_after_an_answered_prompt_keeps_the_viewer_open() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);

    // The parent turn asks for input over the viewer; the viewer is hidden
    // beneath the prompt, not closed.
    session.handle_command(app_types::InlineCommand::ShowTransient {
        request: Box::new(app_types::TransientRequest::Modal(app_types::ModalOverlayRequest {
            title: "Approve".to_string(),
            lines: vec!["Run the command?".to_string()],
            secure_prompt: None,
            is_help_modal: false,
        })),
    });
    assert_eq!(session.subagent_viewer_probe(), None, "the prompt is on top");

    // The UI closes the prompt as it is answered, then the host sends its own
    // close for that prompt. The viewer the user opened must survive it.
    assert!(session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).is_none());
    session.handle_command(app_types::InlineCommand::CloseTransient);
    assert_eq!(session.subagent_viewer_probe().map(|probe| probe.0), Some("agent-1".to_string()));
}
