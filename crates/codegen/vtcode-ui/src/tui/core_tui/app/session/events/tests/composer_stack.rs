//! The queue and agent rows of the composer stack, and the panels they open.

use super::cta::{click, draw, locate};
use super::focus_input::open_drawer;
use super::*;
use crate::tui::core_tui::app::session::TransientSurface;
use crate::tui::core_tui::session::cta::CtaCommand;
use crate::tui::core_tui::session::queue::queue_entry_key;
use crate::tui::core_tui::types::LocalAgentStatus;
use crate::tui::queue::{QueueEntryKind, QueueEntrySnapshot};

fn entry(id: &str, kind: QueueEntryKind) -> QueueEntrySnapshot {
    QueueEntrySnapshot {
        kind,
        id: id.to_string(),
        label: format!("prompt {id}"),
    }
}

fn queue(session: &mut Session, ids: &[&str]) {
    let entries = ids.iter().map(|id| entry(id, QueueEntryKind::Queued)).collect();
    session.handle_command(InlineCommand::SetQueuedInputs { entries });
}

fn open_queue(ids: &[&str]) -> Session {
    let mut session = build_session();
    queue(&mut session, ids);
    assert!(press(&mut session, KeyCode::Char('q'), KeyModifiers::ALT).is_none());
    assert!(is_open(&session));
    session
}

fn is_open(session: &Session) -> bool {
    session.transient_host.is_visible(TransientSurface::QueuePanel)
}

fn press(session: &mut Session, code: KeyCode, modifiers: KeyModifiers) -> Option<InlineEvent> {
    session.process_key(KeyEvent::new(code, modifiers))
}

fn left(session: &Session) -> Vec<&str> {
    session.core.queued_inputs.iter().map(|entry| entry.id.as_str()).collect()
}

fn screen(session: &mut Session) -> String {
    rendered_buffer_text(&draw(session))
}

#[track_caller]
fn retires<'a>(events: impl IntoIterator<Item = &'a InlineEvent>, id: &str) {
    match events.into_iter().collect::<Vec<_>>().as_slice() {
        [InlineEvent::EditQueue { entry_id, target_is_steer: false, .. }] => assert_eq!(entry_id.as_deref(), Some(id)),
        other => panic!("expected `{id}` to leave the queue: {other:?}"),
    }
}

#[test]
fn the_queue_row_opens_and_closes_the_panel() {
    let mut session = build_session();
    queue(&mut session, &["a", "b"]);
    let row = locate(&draw(&mut session), "2 queued");
    assert!(click(&mut session, row).is_empty());
    let text = screen(&mut session);
    assert!(text.contains("[1/2] prompt a") && text.contains("[2/2] prompt b"), "{text}");

    let hide = locate(&draw(&mut session), "Alt+Q hide");
    assert!(click(&mut session, hide).is_empty());
    assert!(!is_open(&session));
    assert!(!screen(&mut session).contains("[1/2]"));
}

#[test]
fn an_empty_queue_has_no_panel() {
    let mut session = build_session();
    press(&mut session, KeyCode::Char('q'), KeyModifiers::ALT);
    assert!(!is_open(&session));
}

#[test]
fn panel_keys_edit_and_delete_the_selected_prompt() {
    let mut session = open_queue(&["a", "b", "c"]);
    press(&mut session, KeyCode::Down, KeyModifiers::NONE);
    let event = press(&mut session, KeyCode::Char('x'), KeyModifiers::CONTROL);
    retires(&event, "b");
    assert_eq!(session.core.input_manager.content(), "", "a delete never fills the composer");
    assert_eq!(left(&session), ["a", "c"]);

    // The selection moved to the prompt that took the place.
    let event = press(&mut session, KeyCode::Enter, KeyModifiers::NONE);
    retires(&event, "c");
    assert_eq!(session.core.input_manager.content(), "prompt c");
    assert_eq!(left(&session), ["a"]);
}

#[test]
fn the_selection_follows_its_prompt_when_the_queue_advances() {
    let mut session = open_queue(&["a", "b", "c"]);
    press(&mut session, KeyCode::Down, KeyModifiers::NONE);
    queue(&mut session, &["b", "c"]);
    retires(&press(&mut session, KeyCode::Delete, KeyModifiers::NONE), "b");
}

#[test]
fn a_draft_keeps_the_keys_and_escape_still_hides() {
    let mut session = open_queue(&["a", "b"]);
    session.handle_command(InlineCommand::SetInput("my draft".into()));
    assert!(!screen(&mut session).contains("Enter edit"));
    press(&mut session, KeyCode::Char('u'), KeyModifiers::CONTROL);
    assert_eq!(left(&session), ["a", "b"], "Ctrl+U belongs to the draft");
    press(&mut session, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!is_open(&session));
}

#[test]
fn clear_all_works_from_the_row_the_panel_and_the_key() {
    let mut row = build_session();
    queue(&mut row, &["a", "b"]);
    let at = locate(&draw(&mut row), "clear");
    assert!(matches!(click(&mut row, at).as_slice(), [InlineEvent::ClearQueue]));
    assert!(left(&row).is_empty());

    let mut panel = open_queue(&["a", "b"]);
    let at = locate(&draw(&mut panel), "clear all");
    assert!(matches!(click(&mut panel, at).as_slice(), [InlineEvent::ClearQueue]));
    assert!(!is_open(&panel), "nothing is left to list");

    let mut key = open_queue(&["a", "b"]);
    let event = press(&mut key, KeyCode::Char('u'), KeyModifiers::CONTROL);
    assert!(matches!(event, Some(InlineEvent::ClearQueue)));
    assert!(!is_open(&key));
}

fn button(session: &mut Session, command: CtaCommand) -> (u16, u16) {
    draw(session);
    let area = session.core.cta.areas(|shown| shown == command)[0];
    (area.x, area.y)
}

#[test]
fn row_buttons_act_on_their_own_prompt() {
    let mut session = open_queue(&["a", "b", "c"]);
    let key = |id| queue_entry_key(&entry(id, QueueEntryKind::Queued));
    let at = button(&mut session, CtaCommand::DeleteQueued(key("b")));
    retires(&click(&mut session, at), "b");
    let at = button(&mut session, CtaCommand::EditQueued(key("a")));
    retires(&click(&mut session, at), "a");
    assert_eq!(session.core.input_manager.content(), "prompt a");
    assert_eq!(left(&session), ["c"]);
}

#[test]
fn queued_text_cannot_carry_terminal_controls() {
    let mut session = build_session();
    let label = "\u{1b}[31m\u{202e}red\nnext".to_string();
    session.handle_command(InlineCommand::SetQueuedInputs {
        entries: vec![QueueEntrySnapshot { label, ..entry("a", QueueEntryKind::Steer) }],
    });
    session.toggle_queue_panel();
    let text = screen(&mut session);
    assert!(text.contains("1 steering") && text.contains("⏎ next"), "{text}");
    assert!(!text.contains(['\u{1b}', '\u{202e}']), "{text:?}");
}

fn finish_agent(session: &mut Session, status: LocalAgentStatus) {
    let mut entries = session.local_agents_state.entries().to_vec();
    entries[0].status = status;
    session.handle_command(InlineCommand::SetLocalAgents { entries });
}

#[test]
fn the_agents_row_is_live_during_the_turn_and_opens_the_panel() {
    let mut session = build_session();
    session.handle_command(InlineCommand::SetTurnActive(true));
    open_drawer(&mut session);
    session.close_transient_surface(TransientSurface::LocalAgents);
    let text = screen(&mut session);
    assert!(text.contains("Agents 1 running · rust-engineer running"), "{text}");
    assert!(!text.contains("background task"), "the status line must not repeat it: {text}");

    let at = locate(&draw(&mut session), "1 running");
    assert!(click(&mut session, at).is_empty());
    assert!(session.local_agents_visible());
}

#[test]
fn finished_agents_stay_until_the_next_turn_begins() {
    let mut session = build_session();
    session.handle_command(InlineCommand::SetTurnActive(true));
    open_drawer(&mut session);
    finish_agent(&mut session, LocalAgentStatus::Completed);
    session.close_transient_surface(TransientSurface::LocalAgents);
    session.handle_command(InlineCommand::SetTurnActive(false));
    assert!(screen(&mut session).contains("Agents ✓ 1 finished"));

    session.handle_command(InlineCommand::SetTurnActive(true));
    let text = screen(&mut session);
    assert!(!text.contains("Agents") && !text.contains("finished"), "{text}");
    assert_eq!(session.local_agents_state.entries().len(), 1, "the panel keeps the record");

    // A resumed agent is current again, and so is its next result.
    finish_agent(&mut session, LocalAgentStatus::Running);
    assert!(screen(&mut session).contains("Agents 1 running"));
    finish_agent(&mut session, LocalAgentStatus::Failed);
    assert!(screen(&mut session).contains("Agents 1 failed"));
}

#[test]
fn finished_work_and_an_ended_turn_leave_nothing_animating() {
    let mut session = build_session();
    session.handle_command(InlineCommand::SetTurnActive(true));
    session.core.thinking_spinner.start();
    open_drawer(&mut session);
    let live = |session: &Session| session.local_agents_state.stack_row().is_some_and(|row| row.live);
    assert!(live(&session));
    finish_agent(&mut session, LocalAgentStatus::Completed);
    assert!(!live(&session));
    session.handle_command(InlineCommand::SetTurnActive(false));
    assert!(!session.core.thinking_spinner.is_active);
}
