//! Per-key-class handlers for `process_key_with_clipboard_readers`,
//! extracted from the key-event matrix so each key class owns its dispatch
//! body. Bodies are verbatim moves from the single-match router; the
//! orchestrator keeps the prologue (clipboard shortcut readers, secure
//! prompt and modal routing, configured-action dispatch) and delegates
//! here per class.

use super::*;

/// Character-class shortcuts: interrupt handling, readline/emacs editing,
/// and composer submit chords. Dispatches before the main match; returns
/// outer `None` when no pattern or guard matched so unmatched characters
/// fall through to the catch-all Char arm.
pub(super) fn handle_char_class_key(
    session: &mut Session,
    key: &KeyEvent,
    has_control: bool,
    has_alt: bool,
    has_command: bool,
) -> Option<Option<InlineEvent>> {
    match key.code {
        KeyCode::Char('c') | KeyCode::Char('C') if has_control => Some({
            if session.core.mouse_selection.has_selection {
                session.core.mouse_selection.request_copy();
                session.mark_dirty();
                return Some(None);
            }
            let now = Instant::now();
            if session
                .core
                .last_interrupt_press
                .is_some_and(|last| now.duration_since(last).as_millis() < 1_000)
            {
                session.core.last_interrupt_press = None;
                // No `request_exit()`: the runloop confirms ordinary
                // quits against live work; Stay keeps this UI alive.
                session.mark_dirty();
                return Some(Some(InlineEvent::Exit));
            }
            session.core.last_interrupt_press = Some(now);
            if session.has_active_overlay() {
                session.close_overlay();
            }
            session.mark_dirty();
            Some(InlineEvent::Interrupt)
        }),
        // Only reached when `exit` is unbound or rebound.
        KeyCode::Char('d') | KeyCode::Char('D') if has_control && !has_alt && !has_command => {
            Some(handle_delete_key(session, false, false))
        }
        // Readline's Ctrl+H, which some terminals also send for Backspace.
        KeyCode::Char('h') | KeyCode::Char('H') if has_control && !has_alt && !has_command => {
            Some(handle_backspace_key(session, false, false))
        }
        KeyCode::Char('b') | KeyCode::Char('B') if has_control && !has_alt && !has_command => Some({
            // If the user explicitly unbinds background_operation, preserve the
            // traditional Readline fallback.
            if session.core.input_enabled() {
                session.move_left();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('f') | KeyCode::Char('F') if has_control && !has_alt && !has_command => Some({
            // Ctrl+F: Move forward a character (Readline)
            if session.core.input_enabled() {
                session.move_right();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('p') | KeyCode::Char('P') if has_control && !has_alt && !has_command => Some({
            // Ctrl+P: Fetch the previous command from history (Readline)
            if session.navigate_history_previous() {
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('n') | KeyCode::Char('N') if has_control && !has_alt && !has_command => Some({
            // Ctrl+N: Fetch the next command from history (Readline)
            if session.navigate_history_next() {
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('t') | KeyCode::Char('T') if has_control && !has_alt && !has_command => {
            Some({
                // The app-level review action handles its configured binding before
                // this fallback. Ctrl+T reaches here only when review is explicitly
                // unbound, preserving the original Readline transpose behavior.
                if session.core.input_enabled() {
                    session.transpose_chars();
                    session.update_input_triggers();
                    session.mark_dirty();
                }
                None
            })
        }
        // Consumed while an overlay owns input: a Submit emitted here would be
        // deferred invisibly by the overlay wait and replayed only after the
        // prompt is answered.
        KeyCode::Char('s') | KeyCode::Char('S')
            if has_alt && !has_control && !has_command && !session.has_active_overlay() =>
        {
            Some({
                session.mark_dirty();
                Some(InlineEvent::Submit("/subprocesses".into()))
            })
        }
        KeyCode::Char('a') | KeyCode::Char('A') if has_control && !has_command && !has_alt => Some({
            if session.core.input_enabled() {
                // Line-wise so legacy Cmd+Left (0x01) matches the kitty path.
                session.move_to_start_of_line();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('e') | KeyCode::Char('E') if has_control && !has_command && !has_alt => Some({
            if session.core.input_enabled() {
                // Line-wise so legacy Cmd+Right (0x05) matches the kitty path.
                session.move_to_end_of_line();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('g') | KeyCode::Char('G')
            if has_control && !has_command && !has_alt && session.core.input_enabled() =>
        {
            Some({
                let draft = session.core.input_manager.content().to_string();
                session.mark_dirty();
                Some(InlineEvent::LaunchEditor { draft })
            })
        }
        KeyCode::Char('w') | KeyCode::Char('W') if has_control && !has_command && !has_alt => Some({
            if session.core.input_enabled() {
                session.delete_word_backward();
                session.update_input_triggers();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('u') | KeyCode::Char('U') if has_control && !has_command && !has_alt => Some({
            if session.core.input_enabled() {
                // Clear the current line (or entire input when single-line);
                // legacy Cmd+Backspace sends 0x15 and folds to Ctrl+U.
                session.clear_current_line_or_all();
                session.update_input_triggers();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('k') | KeyCode::Char('K') if has_control && !has_command && !has_alt => Some({
            if session.core.input_enabled() {
                session.delete_to_end_of_line();
                session.update_input_triggers();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('j') | KeyCode::Char('J') if has_control && session.core.input_enabled() => Some({
            // Ctrl+J is a line feed character, insert newline for multiline input
            session.insert_char('\n');
            session.mark_dirty();
            None
        }),
        KeyCode::Char('z') | KeyCode::Char('Z')
            if has_control && !has_command && !has_alt && session.core.input_enabled() =>
        {
            Some({
                session.core.input_manager.undo();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('y') | KeyCode::Char('Y')
            if has_control && !has_command && !has_alt && session.core.input_enabled() =>
        {
            Some({
                session.core.input_manager.redo();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('o') | KeyCode::Char('O')
            if has_control && !has_alt && !has_command && !session.has_active_overlay() =>
        {
            Some({
                // Ctrl+O: Copy last agent response as markdown to clipboard
                session.mark_dirty();
                Some(InlineEvent::Submit("/copy".into()))
            })
        }
        _ => None,
    }
}

/// Shift+Tab: cycle to the next primary agent.
pub(super) fn handle_backtab_key(session: &mut Session, key: &KeyEvent) -> Option<InlineEvent> {
    session.clear_inline_prompt_suggestion();
    session.mark_dirty();
    if !mode_switch_guard::try_cycle_primary_agent(session, key) {
        return None;
    }
    Some(InlineEvent::CyclePrimaryAgent)
}

/// Up arrow: multi-row intra-buffer move, history traversal.
pub(super) fn handle_up_key(
    session: &mut Session,
    has_control: bool,
    has_shift: bool,
    has_alt: bool,
    has_command: bool,
) -> Option<InlineEvent> {
    // The queue-edit chord dispatches as an action; unbound, it does nothing
    // while there is a queue to edit rather than recalling history instead.
    if has_alt && !session.core.queued_inputs.is_empty() {
        None
    } else if !has_control && !has_alt && !has_command && !has_shift && session.is_multi_row_composer() {
        // Multi-row composer consumes Up as an intra-buffer visual
        // move (no-op at the first row) and never traverses history.
        // Single-row history follows below; Ctrl+P remains the
        // unconditional history shortcut.
        let _ = session.move_up_within_composer();
        session.mark_dirty();
        None
    } else if !has_control && !has_alt && !has_command && !has_shift && session.move_cursor_up_for_history() {
        session.mark_dirty();
        None
    } else if session.navigate_history_previous() {
        session.mark_dirty();
        Some(InlineEvent::HistoryPrevious)
    } else {
        None
    }
}

/// Down arrow: local-agents drawer open, multi-row intra-buffer move, history traversal.
#[allow(
    clippy::too_many_arguments,
    reason = "arrow-key handling owns the derived modifier flags"
)]
pub(super) fn handle_down_key(
    session: &mut Session,
    key: &KeyEvent,
    has_control: bool,
    has_shift: bool,
    has_alt: bool,
    has_command: bool,
) -> Option<InlineEvent> {
    if session.should_open_local_agents_with_down(key, has_control, has_alt, has_command) {
        session.open_local_agents_drawer(false);
        session.mark_dirty();
        return None;
    }
    if !has_control && !has_alt && !has_command && !has_shift && session.is_multi_row_composer() {
        // Multi-row composer consumes Down as an intra-buffer visual
        // move (no-op at the last row) and never traverses history.
        // Single-row history follows below; Ctrl+N remains the
        // unconditional history shortcut.
        let _ = session.move_down_within_composer();
        session.mark_dirty();
        None
    } else if !has_control && !has_alt && !has_command && !has_shift && session.move_cursor_down_for_history() {
        session.mark_dirty();
        None
    } else if session.navigate_history_next() {
        session.clear_inline_prompt_suggestion();
        session.mark_dirty();
        Some(InlineEvent::HistoryNext)
    } else {
        None
    }
}

/// Tab key: accept an inline suggestion, else enqueue the draft.
pub(super) fn handle_tab_key(session: &mut Session) -> Option<InlineEvent> {
    if !session.core.input_enabled() {
        return None;
    }

    if session.accept_inline_prompt_suggestion() {
        session.update_input_triggers();
        return None;
    }

    enqueue_tab_draft(session)
}

/// Backspace key: word/line deletion under Ctrl/Alt/Command, else char deletion.
pub(super) fn handle_backspace_key(session: &mut Session, by_word: bool, has_command: bool) -> Option<InlineEvent> {
    if session.core.input_enabled() {
        if by_word {
            session.delete_word_backward();
        } else if has_command {
            session.clear_current_line_or_all();
        } else {
            session.delete_char();
        }
        session.update_input_triggers();
        session.mark_dirty();
    }
    None
}

/// Delete key: word/line deletion under Ctrl/Alt/Command, else forward char deletion.
pub(super) fn handle_delete_key(session: &mut Session, by_word: bool, has_command: bool) -> Option<InlineEvent> {
    if session.core.input_enabled() {
        if by_word {
            session.delete_word_forward();
        } else if has_command {
            session.delete_to_end_of_line();
        } else {
            session.delete_char_forward();
        }
        session.update_input_triggers();
        session.mark_dirty();
    }
    None
}

/// Home key: select-to-start under Shift, else move to start.
pub(super) fn handle_home_key(session: &mut Session, has_shift: bool) -> Option<InlineEvent> {
    if session.core.input_enabled() {
        session.clear_inline_prompt_suggestion();
        if has_shift {
            session.select_to_start();
        } else {
            session.move_to_start();
        }
        session.mark_dirty();
    }
    None
}

/// End key: select-to-end under Shift, else move to end.
pub(super) fn handle_end_key(session: &mut Session, has_shift: bool) -> Option<InlineEvent> {
    if session.core.input_enabled() {
        session.clear_inline_prompt_suggestion();
        if has_shift {
            session.select_to_end();
        } else {
            session.move_to_end();
        }
        session.mark_dirty();
    }
    None
}

/// Printable character input: help shortcut, modifier char classes, plain insertion.
pub(super) fn handle_char_key(
    session: &mut Session,
    ch: char,
    has_control: bool,
    has_alt: bool,
    has_command: bool,
) -> Option<InlineEvent> {
    if !session.core.input_enabled() {
        return None;
    }

    if ch == '?' && !has_control && !has_alt && !has_command && session.core.input_manager.content().is_empty() {
        session.show_help_modal();
        return None;
    }

    if has_command {
        match ch {
            'a' | 'A' => {
                session.clear_current_line_or_all();
                session.update_input_triggers();
                session.mark_dirty();
            }
            'e' | 'E' => {
                session.move_to_end_of_line();
                session.mark_dirty();
            }
            _ => {}
        }
        // A Command chord is never text.
        return None;
    }

    if has_alt {
        match ch {
            'b' | 'B' => {
                session.move_left_word();
                session.mark_dirty();
            }
            'f' | 'F' => {
                session.move_right_word();
                session.mark_dirty();
            }
            // Alt+D: Kill (cut) forwards to the end of the current word
            'd' | 'D' => {
                session.delete_word_forward();
                session.update_input_triggers();
                session.mark_dirty();
            }
            // Alt+T: Transpose words, when no action is bound to it
            't' | 'T' => {
                session.core.transpose_words();
                session.update_input_triggers();
                session.mark_dirty();
            }
            // Alt+U: Uppercase the current word
            'u' | 'U' => {
                session.uppercase_word();
                session.update_input_triggers();
                session.mark_dirty();
            }
            // Alt+L: Lowercase the current word
            'l' | 'L' => {
                session.lowercase_word();
                session.update_input_triggers();
                session.mark_dirty();
            }
            // Alt+C: Capitalize the current word
            'c' | 'C' => {
                session.capitalize_word();
                session.update_input_triggers();
                session.mark_dirty();
            }
            // Alt+\: Delete whitespace around the cursor
            '\\' => {
                session.delete_whitespace_around_cursor();
                session.update_input_triggers();
                session.mark_dirty();
            }
            _ => {}
        }
        return None;
    }

    if !has_control {
        session.insert_char(ch);
        session.update_input_triggers();
        session.mark_dirty();
    }
    None
}
