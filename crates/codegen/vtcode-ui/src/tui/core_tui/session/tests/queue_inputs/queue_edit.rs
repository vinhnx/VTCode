use super::*;

#[test]
fn alt_up_edits_latest_queued_input() {
    with_terminal_env(None, Some("xterm-256color"), || {
        let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

        set_queued_inputs(&mut session, vec!["first".to_string(), "second".to_string()]);

        let event = session.process_key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        assert!(matches!(&event, Some(InlineEvent::EditQueue { text, .. }) if text == "second"));
        assert_eq!(session.input_manager.content(), "second");
    });
}
#[test]
fn editing_a_queued_prompt_keeps_the_replaced_draft_in_history() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    set_queued_inputs(&mut session, vec!["first".to_string(), "second".to_string()]);
    session.set_input("half a thought".to_string());

    assert!(session.edit_queued_input(1).is_some());
    assert!(session.edit_queued_input(0).is_some());

    assert_eq!(session.input_manager.content(), "first");
    let kept: Vec<_> = session.input_manager.history().iter().map(|entry| entry.content()).collect();
    assert_eq!(kept, ["half a thought", "second"]);
}
#[test]
fn shift_left_edits_latest_queued_input_in_tmux() {
    with_terminal_env(Some("/tmp/tmux-1000/default,123,0"), Some("tmux-256color"), || {
        let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

        set_queued_inputs(&mut session, vec!["first".to_string(), "second".to_string()]);

        let event = session.process_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
        assert!(matches!(&event, Some(InlineEvent::EditQueue { text, .. }) if text == "second"));
        assert_eq!(session.input_manager.content(), "second");
    });
}
#[test]
fn app_session_shift_left_edits_latest_queued_input_in_tmux() {
    with_terminal_env(Some("/tmp/tmux-1000/default,123,0"), Some("tmux-256color"), || {
        let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

        set_app_session_queued_inputs(&mut session, vec!["first".to_string(), "second".to_string()]);

        let event = session.process_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
        assert!(matches!(&event, Some(InlineEvent::EditQueue { text, .. }) if text == "second"));
        assert_eq!(session.core.input_manager.content(), "second");
    });
}
#[test]
fn consecutive_duplicate_submissions_not_stored_twice() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);

    session.set_input("repeat".to_string());
    let first = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(first, Some(InlineEvent::Submit(value)) if value == "repeat"));

    session.set_input("repeat".to_string());
    let second = session.process_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(second, Some(InlineEvent::Submit(value)) if value == "repeat"));

    assert_eq!(session.input_manager.history().len(), 1);
}
#[test]
fn queue_row_names_the_count_the_next_prompt_and_the_edit_key() {
    with_terminal_env(None, Some("xterm-256color"), || {
        let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
        set_queued_inputs(&mut session, vec!["first\nmessage".to_string(), "second message".to_string()]);

        let rows = rendered_session_lines(&mut session, 24);
        let row = rows.iter().find(|line| line.starts_with("Queue ")).expect("queue row");
        assert!(row.starts_with("Queue 2 queued · next: first ⏎ message"), "{row}");
        assert!(row.contains(&queue_edit_hint()), "{row}");

        // The newest prompt goes back first, then the next one; then no row.
        assert!(session.edit_queued_input(1).is_some());
        assert!(
            rendered_session_lines(&mut session, 24)
                .iter()
                .any(|line| line.starts_with("Queue 1 queued"))
        );
        assert!(session.edit_queued_input(0).is_some());
        assert!(
            !rendered_session_lines(&mut session, 24)
                .iter()
                .any(|line| line.starts_with("Queue "))
        );
    });
}
#[test]
fn queue_row_shows_shift_left_hint_in_tmux() {
    with_terminal_env(Some("/tmp/tmux-1000/default,123,0"), Some("tmux-256color"), || {
        let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
        set_queued_inputs(&mut session, vec!["first".to_string()]);

        let screen = rendered_session_lines(&mut session, 24).join("\n");
        assert!(screen.contains(&tmux_queue_edit_hint()), "{screen}");
    });
}
