//! Live transcript viewer opened from the background panel.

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
    let target = app_types::BackgroundTarget {
        kind: app_types::LocalAgentKind::Delegated,
        id: id.to_string(),
    };
    session.handle_command(app_types::InlineCommand::SetBackgroundTranscript { target, lines });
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
        matches!(&event, Some(app_types::InlineEvent::WatchBackgroundTranscript(Some(target))) if target.id == "agent-1"),
        "Enter asks the host to stream the child, never submits a queued command: {event:?}"
    );
}

#[test]
fn enter_opens_the_viewer_immediately_during_a_busy_turn() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);

    assert_eq!(session.background_viewer_probe(), Some(("agent-1".to_string(), 0, 0)));
    let lines = rendered_app_session_lines(&mut session, 30);
    assert!(
        lines
            .iter()
            .any(|line| line.contains("rust-engineer · running") && line.contains("Esc back to main")),
        "the header names the child, its status, and the way back: {lines:?}"
    );
    assert!(lines.iter().any(|line| line.contains("Loading…")), "{lines:?}");
    assert!(lines.iter().any(|line| line.contains("Subagents · 1 running")), "the panel stays docked: {lines:?}");
}

#[test]
fn streamed_rows_render_like_the_main_transcript_and_other_children_are_ignored() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);

    stream(&mut session, "agent-other", rows("foreign", 3));
    assert_eq!(
        session.background_viewer_probe().map(|probe| probe.1),
        Some(0),
        "rows for another child are dropped"
    );

    stream(&mut session, "agent-1", rows("child row", 3));
    assert_eq!(session.background_viewer_probe().map(|probe| probe.1), Some(3));
    let lines = rendered_app_session_lines(&mut session, 30);
    assert!(lines.iter().any(|line| line.contains("child row 2")), "{lines:?}");
    assert!(!lines.iter().any(|line| line.contains("Loading…")), "{lines:?}");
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
    let scrolled = session.background_viewer_probe().map(|probe| probe.2).unwrap_or_default();
    assert!(scrolled > 0, "PageUp scrolls the child transcript");

    let mut grown = rows("row", 80);
    grown.extend(rows("new", 4));
    stream(&mut session, "agent-1", grown);
    let (_, count, offset) = session.background_viewer_probe().unwrap();
    assert_eq!(count, 84, "only the new rows are appended");
    assert!(offset >= scrolled, "a reader scrolled up stays on the rows they read");

    stream(&mut session, "agent-1", rows("rewritten", 5));
    assert_eq!(session.background_viewer_probe().map(|probe| probe.1), Some(5), "a rewrite rebuilds the view");
}

#[test]
fn escape_closes_the_viewer_back_to_the_panel_and_stops_the_stream() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);

    let typed = session.process_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert!(typed.is_none(), "the viewer is modal: keys never reach the composer");
    assert_eq!(session.core.input_manager.content(), "");

    let closed = session.process_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(matches!(closed, Some(app_types::InlineEvent::WatchBackgroundTranscript(None))), "{closed:?}");
    assert_eq!(session.background_viewer_probe(), None);
    assert!(session.local_agents_visible(), "closing returns to the panel");

    stream(&mut session, "agent-1", rows("late", 2));
    assert_eq!(session.background_viewer_probe(), None, "late rows never reopen a closed viewer");
}

fn press(session: &mut AppSession, code: KeyCode) -> Option<app_types::InlineEvent> {
    session.process_key(KeyEvent::new(code, KeyModifiers::NONE))
}

#[test]
fn a_changing_last_row_keeps_the_readers_place() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);
    let with_tail = |tail: &str| {
        let mut lines = rows("row", 80);
        lines.extend(rows(tail, 6));
        lines
    };
    stream(&mut session, "agent-1", with_tail("Running"));
    let _ = rendered_app_session_lines(&mut session, 30);
    // Two lines up, the reader sits inside the rows that are about to change.
    for _ in 0..2 {
        assert!(press(&mut session, KeyCode::Char('k')).is_none());
    }
    let before = session.background_viewer_probe().unwrap();
    assert!(before.2 > 0);

    stream(&mut session, "agent-1", with_tail("Ran"));

    assert_eq!(session.background_viewer_probe().unwrap(), before, "same size, same place");
    let screen = rendered_app_session_lines(&mut session, 30).join("\n");
    assert!(screen.contains("Ran 0") && !screen.contains("Running 0"), "{screen}");
}

#[test]
fn arrows_switch_the_viewer_to_another_row() {
    let mut session = busy_session_with_child();
    session.handle_command(app_types::InlineCommand::SetLocalAgents {
        entries: vec![
            sample_local_agent_entry(app_types::LocalAgentKind::Delegated),
            sample_local_agent_entry_with_id("exec-7", "cargo test", app_types::LocalAgentKind::ExecSession),
        ],
    });
    open_viewer(&mut session);
    stream(&mut session, "agent-1", rows("child", 3));

    let event = press(&mut session, KeyCode::Down);
    assert!(
        matches!(&event, Some(app_types::InlineEvent::WatchBackgroundTranscript(Some(target)))
            if target.id == "exec-7" && target.kind == app_types::LocalAgentKind::ExecSession),
        "{event:?}"
    );
    assert_eq!(session.background_viewer_probe(), Some(("exec-7".to_string(), 0, 0)));
    let screen = rendered_app_session_lines(&mut session, 30).join("\n");
    assert!(screen.contains("cargo test · running"), "{screen}");
    assert!(!screen.contains("child 0"), "{screen}");
}

#[test]
fn a_subagent_that_finishes_while_read_stays_open() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);
    let mut done = sample_local_agent_entry(app_types::LocalAgentKind::Delegated);
    done.status = crate::tui::core_tui::types::LocalAgentStatus::Completed;
    session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: vec![done] });
    assert!(session.background_viewer_probe().is_some());

    session.handle_command(app_types::InlineCommand::SetLocalAgents { entries: Vec::new() });
    assert_eq!(session.background_viewer_probe(), None, "a removed row takes its viewer along");
}

#[test]
fn ctrl_x_in_the_viewer_stops_the_row_it_shows() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);
    let event = session.process_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
    assert!(
        matches!(&event, Some(app_types::InlineEvent::Submit(value)) if value.text == "/agent close agent-1"),
        "{event:?}"
    );
    assert!(session.background_viewer_probe().is_some());
}

#[test]
fn a_task_panel_update_waits_beneath_the_viewer() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);
    session.toggle_task_panel();
    assert!(session.background_viewer_probe().is_some(), "the reader keeps the transcript");
}

#[test]
fn pasted_text_never_reaches_the_hidden_composer() {
    let mut session = busy_session_with_child();
    open_viewer(&mut session);
    let (events, _receiver) = mpsc::unbounded_channel();
    session.handle_event(CrosstermEvent::Paste("secret".to_string()), &events, None);
    assert_eq!(session.core.input_manager.content(), "");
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
    assert_eq!(session.background_viewer_probe(), None, "the prompt is on top");

    // The UI closes the prompt as it is answered, then the host sends its own
    // close for that prompt. The viewer the user opened must survive it.
    assert!(session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).is_none());
    session.handle_command(app_types::InlineCommand::CloseTransient);
    assert_eq!(session.background_viewer_probe().map(|probe| probe.0), Some("agent-1".to_string()));
}
