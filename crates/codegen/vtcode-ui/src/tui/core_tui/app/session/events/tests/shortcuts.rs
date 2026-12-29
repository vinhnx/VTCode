//! The shortcut contract: what a key does, that a binding the user changes or
//! removes is honored, and that the keys work in terminals without the Kitty
//! protocol.

use super::*;

const NONE: KeyModifiers = KeyModifiers::NONE;
const CTRL: KeyModifiers = KeyModifiers::CONTROL;
const ALT: KeyModifiers = KeyModifiers::ALT;
const SHIFT: KeyModifiers = KeyModifiers::SHIFT;

/// The event a key emits, as debug text: `InlineEvent` has no equality.
fn press(session: &mut Session, code: KeyCode, modifiers: KeyModifiers) -> Option<String> {
    session
        .process_key(KeyEvent::new(code, modifiers))
        .map(|event| format!("{event:?}"))
}

fn with_bindings(bindings: &[(&str, &[&str])]) -> Session {
    let mut session = build_session();
    session.core.set_bindings(BindingStore::new(
        bindings
            .iter()
            .map(|(action, keys)| ((*action).to_string(), keys.iter().map(|key| (*key).to_string()).collect()))
            .collect(),
    ));
    session
}

fn type_draft(session: &mut Session, draft: &str, cursor: usize) {
    session.core.input_manager.set_content(draft.to_string());
    session.core.input_manager.set_cursor(cursor);
}

fn draft(session: &Session) -> &str {
    session.core.input_manager.content()
}

#[test]
fn word_keys_edit_and_move_in_the_direction_they_point() {
    // The cursor sits before "two" in "one two three".
    for (code, modifiers, expected) in [
        (KeyCode::Delete, ALT, "one  three"),
        (KeyCode::Delete, CTRL, "one  three"),
        (KeyCode::Backspace, ALT, "two three"),
        (KeyCode::Backspace, CTRL, "two three"),
        (KeyCode::Char('h'), CTRL, "onetwo three"),
    ] {
        let mut session = build_session();
        type_draft(&mut session, "one two three", 4);
        assert!(press(&mut session, code, modifiers).is_none());
        assert_eq!(draft(&session), expected, "{modifiers:?}+{code:?}");
    }
    for (code, expected) in [(KeyCode::Left, 0), (KeyCode::Right, 7)] {
        for modifiers in [CTRL, ALT] {
            let mut session = build_session();
            type_draft(&mut session, "one two three", 4);
            assert!(press(&mut session, code, modifiers).is_none());
            assert_eq!(session.core.input_manager.cursor(), expected, "{modifiers:?}+{code:?}");
        }
    }
}

#[test]
fn unbound_keys_do_not_come_back_through_a_fallback() {
    for (action, code, modifiers) in [
        ("exit", KeyCode::Char('d'), CTRL),
        ("open_model_picker", KeyCode::Char('m'), CTRL),
        ("open_model_picker", KeyCode::Char('m'), ALT),
        ("clear_screen", KeyCode::Char('l'), CTRL),
        ("generate_prompt_suggestion", KeyCode::Char('p'), ALT),
        ("scroll_page_up", KeyCode::PageUp, NONE),
        ("scroll_page_down", KeyCode::PageDown, NONE),
        ("edit_queue", KeyCode::Up, ALT),
    ] {
        let mut session = with_bindings(&[(action, &[])]);
        session.core.push_queued_input("waiting".to_string());
        assert_eq!(press(&mut session, code, modifiers), None, "{action} was unbound");
        assert_eq!(draft(&session), "", "{action} was unbound");
    }
}

#[test]
fn unbinding_interrupt_still_leaves_a_way_to_stop() {
    let mut session = with_bindings(&[("interrupt", &[])]);
    assert_eq!(press(&mut session, KeyCode::Char('c'), CTRL), Some("Interrupt".to_string()));
}

#[test]
fn a_configured_key_wins_over_the_built_in_use_of_that_key() {
    for (spec, code, modifiers) in [
        ("ctrl+f", KeyCode::Char('f'), CTRL),
        ("ctrl+p", KeyCode::Char('p'), CTRL),
        ("ctrl+n", KeyCode::Char('n'), CTRL),
        ("ctrl+r", KeyCode::Char('r'), CTRL),
        ("ctrl+s", KeyCode::Char('s'), CTRL),
        ("ctrl+i", KeyCode::Char('i'), CTRL),
        ("alt+d", KeyCode::Char('d'), ALT),
        ("alt+l", KeyCode::Char('l'), ALT),
        ("alt+o", KeyCode::Char('o'), ALT),
        ("alt+s", KeyCode::Char('s'), ALT),
        ("f8", KeyCode::F(8), NONE),
        ("shift+tab", KeyCode::BackTab, SHIFT),
        ("backtab", KeyCode::BackTab, SHIFT),
    ] {
        let mut session = with_bindings(&[("exit", &[spec])]);
        type_draft(&mut session, "one two", 0);
        assert_eq!(press(&mut session, code, modifiers), Some("Exit".to_string()), "exit = {spec}");
        assert_eq!(draft(&session), "one two");
    }
}

#[test]
fn ctrl_d_deletes_forward_in_a_draft_and_exits_an_empty_composer() {
    let mut session = build_session();
    type_draft(&mut session, "abc", 1);
    assert_eq!(press(&mut session, KeyCode::Char('d'), CTRL), None);
    assert_eq!(draft(&session), "ac");
    // At the end of a draft there is nothing to delete, and the draft stays.
    assert_eq!(press(&mut session, KeyCode::Char('d'), CTRL), None);
    assert_eq!(press(&mut session, KeyCode::Char('d'), CTRL), None);
    assert_eq!(draft(&session), "a");

    session.core.input_manager.clear();
    assert_eq!(press(&mut session, KeyCode::Char('d'), CTRL), Some("Exit".to_string()));
}

#[test]
fn an_exit_key_the_user_chose_exits_even_with_a_draft() {
    let mut session = with_bindings(&[("exit", &["ctrl+d"])]);
    type_draft(&mut session, "abc", 1);
    assert_eq!(press(&mut session, KeyCode::Char('d'), CTRL), Some("Exit".to_string()));
}

#[test]
fn shift_tab_cycles_agents_the_same_way_in_every_encoding() {
    for (code, modifiers) in [
        (KeyCode::BackTab, SHIFT),
        (KeyCode::BackTab, NONE),
        (KeyCode::Tab, SHIFT),
        (KeyCode::Char('\t'), SHIFT),
    ] {
        let mut session = build_session();
        assert_eq!(
            press(&mut session, code, modifiers),
            Some("CyclePrimaryAgent".to_string()),
            "{modifiers:?}+{code:?}"
        );
    }
}

#[test]
fn legacy_terminals_reach_the_model_picker_and_the_list_toggle() {
    // Ctrl+M is Enter and Ctrl+I is Tab there, and Ctrl+/ arrives as Ctrl+7.
    let mut session = build_session();
    let event = session.process_key(KeyEvent::new(KeyCode::Char('m'), ALT));
    assert!(matches!(event, Some(InlineEvent::Submit(command)) if command == "/model"));
    let visible = session.inline_lists_visible();
    assert!(press(&mut session, KeyCode::Char('7'), CTRL).is_none());
    assert_ne!(session.inline_lists_visible(), visible);
}

#[test]
fn alt_o_closes_the_review_it_opened() {
    let mut session = build_session();
    add_compact_activity(&mut session, 1, "printf one");
    press(&mut session, KeyCode::Char('o'), ALT);
    assert!(session.tool_output_viewer_state().is_some());
    press(&mut session, KeyCode::Char('o'), ALT);
    assert!(session.tool_output_viewer_state().is_none());
}

#[test]
fn unbinding_the_summary_toggle_returns_alt_t_to_transposing_words() {
    let mut session = with_bindings(&[("toggle_tool_display_mode", &[])]);
    type_draft(&mut session, "one two", 7);
    assert!(press(&mut session, KeyCode::Char('t'), ALT).is_none());
    assert_eq!(draft(&session), "two one");
}

#[test]
fn a_command_chord_without_a_meaning_types_nothing() {
    let mut session = build_session();
    type_draft(&mut session, "abc", 3);
    assert!(press(&mut session, KeyCode::Char('k'), KeyModifiers::SUPER).is_none());
    assert_eq!(draft(&session), "abc");
}

#[test]
fn ctrl_j_does_not_write_while_input_is_disabled() {
    let mut session = build_session();
    session.handle_command(InlineCommand::SetInputEnabled(false));
    press(&mut session, KeyCode::Char('j'), CTRL);
    assert_eq!(draft(&session), "");
}
