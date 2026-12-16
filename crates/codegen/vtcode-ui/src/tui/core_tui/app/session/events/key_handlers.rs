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
        KeyCode::Char('\u{3}') => Some({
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
        KeyCode::Char('d') if has_control => Some({
            session.mark_dirty();
            Some(InlineEvent::Exit)
        }),
        KeyCode::Char('b') if has_control && !has_alt && !has_command => Some({
            // If the user explicitly unbinds background_operation, preserve the
            // traditional Readline fallback.
            if session.core.input_enabled() {
                session.move_left();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('f') if has_control && !has_alt && !has_command => Some({
            // Ctrl+F: Move forward a character (Readline)
            if session.core.input_enabled() {
                session.move_right();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('p') if has_control && !has_alt && !has_command => Some({
            // Ctrl+P: Fetch the previous command from history (Readline)
            if session.navigate_history_previous() {
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('n') if has_control && !has_alt && !has_command => Some({
            // Ctrl+N: Fetch the next command from history (Readline)
            if session.navigate_history_next() {
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('t') | KeyCode::Char('T') | KeyCode::Char('\u{14}')
            if (has_control || matches!(key.code, KeyCode::Char('\u{14}'))) && !has_alt && !has_command =>
        {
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
        // Composer submit shortcuts are consumed while an overlay owns input:
        // a Submit emitted here would be deferred invisibly by the overlay
        // wait and replayed only after the prompt is answered.
        KeyCode::Char('m') | KeyCode::Char('M')
            if has_control && !has_alt && !has_command && !session.has_active_overlay() =>
        {
            Some({
                session.mark_dirty();
                Some(InlineEvent::Submit("/model".into()))
            })
        }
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
        KeyCode::Char('j') if has_control => Some({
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
        KeyCode::Char('l') | KeyCode::Char('L') if has_control && !session.has_active_overlay() => Some({
            session.mark_dirty();
            Some(InlineEvent::Submit("/clear".into()))
        }),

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

/// BackTab (Shift+Tab): cycle to the previous primary agent.
pub(super) fn handle_backtab_key(session: &mut Session, key: &KeyEvent) -> Option<InlineEvent> {
    session.clear_inline_prompt_suggestion();
    session.mark_dirty();
    if !mode_switch_guard::try_cycle_primary_agent(session, key) {
        return None;
    }
    Some(InlineEvent::CyclePrimaryAgentPrevious)
}

/// Up arrow: queue-edit recall, multi-row intra-buffer move, history traversal.
#[allow(
    clippy::too_many_arguments,
    reason = "arrow-key handling owns the derived modifier flags"
)]
pub(super) fn handle_up_key(
    session: &mut Session,
    has_control: bool,
    has_shift: bool,
    has_alt: bool,
    has_command: bool,
    raw_meta: bool,
    has_super: bool,
) -> Option<InlineEvent> {
    let edit_queue_modifier = has_alt || (raw_meta && !has_super);
    if !crate::tui::core_tui::session::terminal_capabilities::queued_input_edit_uses_shift_left()
        && edit_queue_modifier
        && !session.core.queued_inputs.is_empty()
    {
        let edited = session.pop_latest_queued_input();
        if let Some(latest) = &edited {
            session.clear_inline_prompt_suggestion();
            session.core.input_manager.set_content(latest.label.clone());
            session
                .core
                .set_input_compact_mode(session.input_compact_placeholder().is_some());
            session.core.scroll_manager.set_offset(0);
            slash::update_slash_suggestions(session);
        }
        session.mark_dirty();
        Some(InlineEvent::EditQueue {
            entry_id: edited.as_ref().map(|entry| entry.id.clone()),
            target_is_steer: edited
                .as_ref()
                .is_some_and(|entry| entry.kind == crate::tui::queue::QueueEntryKind::Steer),
            text: edited.map_or_else(String::new, |entry| entry.label),
        })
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

/// Tab key: accept an inline suggestion, cycle agents on Shift+Tab, else enqueue the draft.
pub(super) fn handle_tab_key(session: &mut Session, key: &KeyEvent, has_shift: bool) -> Option<InlineEvent> {
    if !session.core.input_enabled() {
        return None;
    }

    if session.accept_inline_prompt_suggestion() {
        session.update_input_triggers();
        return None;
    }

    // Shift+Tab arriving as Tab+SHIFT still switches agents; plain Tab
    // enqueues the draft like Ctrl+Enter.
    if has_shift {
        if mode_switch_guard::try_cycle_primary_agent(session, key) {
            session.mark_dirty();
            return Some(InlineEvent::CyclePrimaryAgent);
        }
        return None;
    }

    enqueue_tab_draft(session)
}

/// Backspace key: word/line deletion under Alt/Command, else char deletion.
pub(super) fn handle_backspace_key(session: &mut Session, has_alt: bool, has_command: bool) -> Option<InlineEvent> {
    if session.core.input_enabled() {
        if has_alt {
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

/// Delete key: word/line deletion under Alt/Command, else forward char deletion.
pub(super) fn handle_delete_key(session: &mut Session, has_alt: bool, has_command: bool) -> Option<InlineEvent> {
    if session.core.input_enabled() {
        if has_alt {
            session.delete_word_backward();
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

/// Printable character input: inline-prompt request, help shortcut, Tab-as-char handling, modifier char classes, plain insertion.
#[allow(
    clippy::too_many_arguments,
    reason = "character input owns the derived modifier flags"
)]
pub(super) fn handle_char_key(
    session: &mut Session,
    key: &KeyEvent,
    ch: char,
    has_control: bool,
    has_shift: bool,
    has_alt: bool,
    has_command: bool,
) -> Option<InlineEvent> {
    if !session.core.input_enabled() {
        return None;
    }

    if has_alt && matches!(ch, 'p' | 'P') {
        session.clear_inline_prompt_suggestion();
        session.mark_dirty();
        return Some(InlineEvent::RequestInlinePromptSuggestion(session.core.input_manager.content().to_string()));
    }

    if ch == '?' && !has_control && !has_alt && !has_command && session.core.input_manager.content().is_empty() {
        session.show_help_modal();
        return None;
    }

    if ch == '\t' {
        if session.accept_inline_prompt_suggestion() {
            session.update_input_triggers();
            return None;
        }
        // Terminals that deliver Tab as Char('\t'): plain Tab enqueues
        // like Ctrl+Enter; Shift+Tab still cycles agents.
        if has_shift {
            if mode_switch_guard::try_cycle_primary_agent(session, key) {
                session.mark_dirty();
                return Some(InlineEvent::CyclePrimaryAgent);
            }
            return None;
        }
        return enqueue_tab_draft(session);
    }

    if has_command {
        match ch {
            'a' | 'A' => {
                session.clear_current_line_or_all();
                session.update_input_triggers();
                session.mark_dirty();
                return None;
            }
            'e' | 'E' => {
                session.move_to_end_of_line();
                session.mark_dirty();
                return None;
            }
            _ => {}
        }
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
            'd' | 'D' if session.core.input_enabled() => {
                session.delete_word_forward();
                session.update_input_triggers();
                session.mark_dirty();
            }
            // Alt+U: Uppercase the current word
            'u' | 'U' if session.core.input_enabled() => {
                session.uppercase_word();
                session.update_input_triggers();
                session.mark_dirty();
            }
            // Alt+L: Lowercase the current word
            'l' | 'L' if session.core.input_enabled() => {
                session.lowercase_word();
                session.update_input_triggers();
                session.mark_dirty();
            }
            // Alt+C: Capitalize the current word
            'c' | 'C' if session.core.input_enabled() => {
                session.capitalize_word();
                session.update_input_triggers();
                session.mark_dirty();
            }
            // Alt+\: Delete whitespace around the cursor
            '\\' if session.core.input_enabled() => {
                session.delete_whitespace_around_cursor();
                session.update_input_triggers();
                session.mark_dirty();
            }
            _ => {}
        }
        return None;
    }

    if has_control {
        match ch {
            'f' | 'F' => {
                // Ctrl+F: Move forward a character (Readline)
                if session.core.input_enabled() {
                    session.move_right();
                    session.mark_dirty();
                }
                return None;
            }
            'b' | 'B' => {
                // Ctrl+B: Move back a character (Readline)
                if session.core.input_enabled() {
                    session.move_left();
                    session.mark_dirty();
                }
                return None;
            }
            'p' | 'P' => {
                // Ctrl+P: Fetch the previous command from history (Readline)
                if session.navigate_history_previous() {
                    session.mark_dirty();
                }
                return None;
            }
            'n' | 'N' => {
                // Ctrl+N: Fetch the next command from history (Readline)
                if session.navigate_history_next() {
                    session.mark_dirty();
                }
                return None;
            }
            't' | 'T' => {
                // Ctrl+T: Transpose characters (Readline)
                if session.core.input_enabled() {
                    session.transpose_chars();
                    session.update_input_triggers();
                    session.mark_dirty();
                }
                return None;
            }
            _ => {}
        }
    }

    if !has_control {
        session.insert_char(ch);
        session.update_input_triggers();
        session.mark_dirty();
    }
    None
}
