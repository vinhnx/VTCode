use super::*;
use crate::tui::core_tui::session::config::BusyEnterBehavior;

#[test]
fn default_busy_enter_behavior_is_steer() {
    assert_eq!(AppearanceConfig::default().busy_enter_behavior, BusyEnterBehavior::Steer);
}

#[test]
fn steer_mode_busy_enter_emits_steer() {
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.appearance.busy_enter_behavior = BusyEnterBehavior::Steer;
    set_busy_status(&mut session);
    session.set_input("refine the search".to_string());

    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    match &event {
        Some(InlineEvent::Steer(value)) => {
            assert_eq!(value.text, "refine the search");
        }
        other => panic!("expected Steer in steer mode, got: {other:?}"),
    }
    // Steered input stays visible as a pending entry until the runloop
    // applies it after the current tool call; the composer must not look
    // like the message vanished.
    assert_eq!(session.queued_input_labels(), vec!["refine the search".to_string()]);
    assert_eq!(session.input_manager.content(), "");
}

#[test]
fn steer_mode_busy_slash_stays_queued() {
    // Slash commands are runloop actions, not model input: they must never
    // steer, even when the mode is steer.
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.appearance.busy_enter_behavior = BusyEnterBehavior::Steer;
    set_busy_status(&mut session);
    session.set_input("/model gpt-4o".to_string());

    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    match &event {
        Some(InlineEvent::QueueSubmit(value)) => {
            assert_eq!(value.text, "/model gpt-4o");
            assert!(!value.batchable, "slash commands clear the legacy batchable marker");
        }
        other => panic!("expected QueueSubmit for slash in steer mode, got: {other:?}"),
    }
    assert_eq!(session.queued_input_labels(), vec!["/model gpt-4o".to_string()]);
}

#[test]
fn steer_mode_bare_slash_stays_queued() {
    // A lone "/" has no command name, but it still starts with a slash:
    // both surfaces must queue it rather than steering model text.
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.appearance.busy_enter_behavior = BusyEnterBehavior::Steer;
    set_busy_status(&mut session);
    session.set_input("/".to_string());

    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(&event, Some(InlineEvent::QueueSubmit(value)) if value.text == "/"),
        "expected QueueSubmit for bare slash in steer mode, got: {event:?}"
    );
}

#[test]
fn steer_mode_busy_attachment_stays_queued() {
    // The steering channel is text-only: attachment payloads stay queued so
    // they dispatch whole instead of bouncing back as a restored draft.
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.appearance.busy_enter_behavior = BusyEnterBehavior::Steer;
    set_busy_status(&mut session);
    session.set_input("see image".to_string());
    session
        .input_manager
        .set_attachments(vec![ContentPart::image("encoded", "image/png")]);

    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    match &event {
        Some(InlineEvent::QueueSubmit(value)) => {
            assert_eq!(value.text, "see image");
            assert!(value.has_attachments(), "attachment must stay queued with its message");
        }
        other => panic!("expected QueueSubmit with attachment in steer mode, got: {other:?}"),
    }
    assert_eq!(session.queued_input_labels(), vec!["see image".to_string()]);
}

#[test]
fn steer_mode_busy_control_enter_still_queues() {
    // Ctrl+Enter keeps its explicit queue role regardless of the mode.
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.appearance.busy_enter_behavior = BusyEnterBehavior::Steer;
    set_busy_status(&mut session);
    session.set_input("batch me".to_string());

    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL));
    match &event {
        Some(InlineEvent::QueueSubmit(value)) => {
            assert_eq!(value.text, "batch me");
            assert!(
                value.batchable,
                "legacy batchable marker set for busy Ctrl+Enter; drain still queues one per turn"
            );
        }
        other => panic!("expected batchable QueueSubmit for Ctrl+Enter in steer mode, got: {other:?}"),
    }
}

#[test]
fn steer_mode_busy_tab_still_queues() {
    // Tab keeps its explicit queue role regardless of the mode.
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.appearance.busy_enter_behavior = BusyEnterBehavior::Steer;
    set_busy_status(&mut session);
    session.set_input("tabbed follow-up".to_string());

    let event = session.process_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    match &event {
        Some(InlineEvent::QueueSubmit(value)) => {
            assert_eq!(value.text, "tabbed follow-up");
            assert!(value.batchable, "legacy batchable marker set for busy Tab; drain still queues one per turn");
        }
        other => panic!("expected batchable QueueSubmit for Tab in steer mode, got: {other:?}"),
    }
}

#[test]
fn app_steer_mode_busy_enter_emits_steer() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.core.appearance.busy_enter_behavior = BusyEnterBehavior::Steer;
    set_app_session_busy_status(&mut session);
    session.core.set_input("refine the search".to_string());

    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    match &event {
        Some(AppInlineEvent::Steer(value)) => {
            assert_eq!(value.text, "refine the search");
        }
        other => panic!("expected Steer in steer mode, got: {other:?}"),
    }
    assert_eq!(session.core.queued_input_labels(), vec!["refine the search".to_string()]);
    assert_eq!(session.core.input_manager.content(), "");
}

#[test]
fn app_steer_mode_busy_slash_never_steers() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.core.appearance.busy_enter_behavior = BusyEnterBehavior::Steer;
    set_app_session_busy_status(&mut session);
    session.core.set_input("/copy".to_string());

    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(&event, Some(AppInlineEvent::Submit(value)) if value.text == "/copy"),
        "expected immediate Submit for slash in steer mode, got: {event:?}"
    );
}

#[test]
fn app_steer_mode_bare_slash_stays_queued() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.core.appearance.busy_enter_behavior = BusyEnterBehavior::Steer;
    set_app_session_busy_status(&mut session);
    session.core.set_input("/".to_string());

    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(&event, Some(AppInlineEvent::QueueSubmit(value)) if value.text == "/"),
        "expected QueueSubmit for bare slash in steer mode, got: {event:?}"
    );
}

#[test]
fn typed_quit_during_a_turn_is_a_quit_request() {
    for behavior in [BusyEnterBehavior::Steer, BusyEnterBehavior::Queue] {
        for text in ["exit", "quit", "/exit", "/quit"] {
            let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
            session.appearance.busy_enter_behavior = behavior;
            set_busy_status(&mut session);
            session.set_input(text.to_string());
            let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            assert!(matches!(event, Some(InlineEvent::Exit)), "{text}: {event:?}");
            assert!(session.queued_input_labels().is_empty());
        }
    }
}

#[test]
fn enter_steers_an_active_turn_that_shows_no_busy_status() {
    // Reduced motion hides the animated status, so routing must follow the
    // published turn state rather than the text on screen.
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.appearance.reduce_motion_mode = true;
    session.handle_command(InlineCommand::SetTurnActive(true));
    session.set_input("use the other file".to_string());
    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(event, Some(InlineEvent::Steer(_))), "got: {event:?}");

    session.handle_command(InlineCommand::SetTurnActive(false));
    session.set_input("next task".to_string());
    let event = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(event, Some(InlineEvent::Submit(_))), "got: {event:?}");
}

#[test]
fn composer_status_tells_steering_from_queued_turns() {
    let mut session = Session::new(InlineTheme::default(), None, VIEW_ROWS);
    session.handle_command(InlineCommand::SetTurnActive(true));
    session.push_queued_steer_input("one".to_string());
    session.push_queued_steer_input("two".to_string());
    assert_eq!(
        session.queued_input_status_text().as_deref(),
        Some("Steering: 2 messages — apply after this tool call")
    );
    session.push_queued_input("three".to_string());
    assert_eq!(session.queued_input_status_text().as_deref(), Some("2 steering · 1 queued for after this turn"));
}
