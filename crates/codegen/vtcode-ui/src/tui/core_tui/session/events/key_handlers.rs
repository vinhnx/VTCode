//! Per-key-class handlers for `process_key`, extracted from the key-event
//! matrix so each key class owns its dispatch body. Bodies are verbatim
//! moves from the single-match router; `process_key` keeps the prologue
//! (normalize, F8 toggle, modifier decomposition, modal routing, vim and
//! binding dispatch) and delegates here per class.

use super::*;

/// --- Emacs-style editing shortcuts (hardcoded, not rebindable) ---
///
/// Unified line-wise composer controls. The same operations serve two
/// input families so the behavior is identical everywhere:
///   1. Kitty-protocol terminals report Cmd/Command as SUPER
///      (`Cmd+Left`, `Cmd+Right`, `Cmd+Backspace`, `Cmd+A`).
///   2. Legacy macOS terminals (Terminal.app, iTerm2, VS Code, …) map
///      those same keys to C0 control codes — Cmd+Left → `0x01`
///      (Ctrl+A), Cmd+Right → `0x05` (Ctrl+E), Cmd+Backspace → `0x15`
///      (Ctrl+U), Cmd+Delete → `0x0B` (Ctrl+K). `normalize_terminal_`
///      `control_event` folds those bytes into Ctrl+<letter>, so both
///      families dispatch through the Ctrl+A/E/U/K arms below.
///
/// Single-line input degenerates to buffer edges, satisfying the
/// "clear/move the entire input" contract without a separate branch.
pub(super) fn handle_emacs_char_key(
    session: &mut Session,
    code: KeyCode,
    has_control: bool,
    has_command: bool,
    has_alt: bool,
) -> Option<Option<InlineEvent>> {
    match code {
        KeyCode::Char('a') | KeyCode::Char('A') if has_control && !has_command && !has_alt => Some({
            if session.input_enabled {
                session.move_to_start_of_line();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('e') | KeyCode::Char('E') if has_control && !has_command && !has_alt => Some({
            if session.input_enabled {
                session.move_to_end_of_line();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('g') | KeyCode::Char('G') if has_control && !has_command && !has_alt && session.input_enabled => {
            Some({
                let draft = session.input_manager.content().to_string();
                session.mark_dirty();
                Some(InlineEvent::LaunchEditor { draft })
            })
        }
        KeyCode::Char('w') | KeyCode::Char('W') if has_control && !has_command && !has_alt => Some({
            if session.input_enabled {
                session.delete_word_backward();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('u') | KeyCode::Char('U') if has_control && !has_command && !has_alt => Some({
            if session.input_enabled {
                // Clear the current logical line (or the whole input when
                // single-line). Matches Cmd+Backspace on kitty-protocol
                // terminals; legacy terminals send 0x15 (Ctrl+U).
                session.clear_current_line_or_all();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('k') | KeyCode::Char('K') if has_control && !has_command && !has_alt => Some({
            if session.input_enabled {
                session.delete_to_end_of_line();
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('j') if has_control && session.input_enabled => Some({
            // Ctrl+J is a line feed character, insert newline for multiline input
            session.insert_char('\n');
            session.mark_dirty();
            None
        }),
        KeyCode::Char('z') | KeyCode::Char('Z') if has_control && !has_command && !has_alt && session.input_enabled => {
            Some({
                session.input_manager.undo();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('y') | KeyCode::Char('Y') if has_control && !has_command && !has_alt && session.input_enabled => {
            Some({
                session.input_manager.redo();
                session.mark_dirty();
                None
            })
        }

        // --- Readline-style editing shortcuts ---
        KeyCode::Char('f') | KeyCode::Char('F') if has_control && !has_command && !has_alt && session.input_enabled => {
            Some({
                session.move_right();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('b') | KeyCode::Char('B') if has_control && !has_command && !has_alt && session.input_enabled => {
            Some({
                session.move_left();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('p') | KeyCode::Char('P') if has_control && !has_command && !has_alt => Some({
            if session.navigate_history_previous() {
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('n') | KeyCode::Char('N') if has_control && !has_command && !has_alt => Some({
            if session.navigate_history_next() {
                session.mark_dirty();
            }
            None
        }),
        KeyCode::Char('t') | KeyCode::Char('T') if has_control && !has_command && !has_alt && session.input_enabled => {
            Some({
                session.transpose_chars();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('d') | KeyCode::Char('D') if has_alt && !has_control && !has_command && session.input_enabled => {
            Some({
                session.delete_word_forward();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('t') | KeyCode::Char('T') if has_alt && !has_control && !has_command && session.input_enabled => {
            Some({
                session.transpose_words();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('u') | KeyCode::Char('U') if has_alt && !has_control && !has_command && session.input_enabled => {
            Some({
                session.uppercase_word();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('l') | KeyCode::Char('L') if has_alt && !has_control && !has_command && session.input_enabled => {
            Some({
                session.lowercase_word();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('c') | KeyCode::Char('C') if has_alt && !has_control && !has_command && session.input_enabled => {
            Some({
                session.capitalize_word();
                session.mark_dirty();
                None
            })
        }
        KeyCode::Char('\\') if has_alt && !has_control && !has_command && session.input_enabled => Some({
            session.delete_whitespace_around_cursor();
            session.mark_dirty();
            None
        }),
        _ => None,
    }
}

/// Escape key: dismiss selection/overlay, interrupt or cancel a run, or arm/confirm the double-Esc clear-and-rewind gesture.
pub(super) fn handle_escape_key(session: &mut Session) -> Option<InlineEvent> {
    // A visible text selection is the innermost dismissible state, so a
    // single Esc clears the highlight instead of arming the rewind
    // double-press. Overlay, interrupt, and cancel precedence is
    // preserved: those states are checked first.
    if !session.has_active_overlay()
        && !session.is_running_activity()
        && session.active_pty_session_count() == 0
        && session.clear_mouse_selection()
    {
        session.last_escape_press = None;
        None
    } else if session.has_active_overlay() {
        session.close_overlay();
        session.last_escape_press = None;
        None
    } else if session.is_running_activity() || session.active_pty_session_count() > 0 {
        session.last_escape_press = None;
        session.mark_dirty();
        Some(InlineEvent::Interrupt)
    } else if !session.input_enabled {
        session.last_escape_press = None;
        session.mark_dirty();
        Some(InlineEvent::Cancel)
    } else if session.input_manager.content().is_empty() {
        // Idle composer with empty input: a consecutive double-Escape
        // opens the rewind picker (`/rewind`). A single press remains a
        // no-op cancel so the armed timer does not escalate locally.
        let now = Instant::now();
        let is_double = action::is_double_escape_press(session.last_escape_press, now);
        session.mark_dirty();
        if is_double {
            session.last_escape_press = None;
            Some(InlineEvent::Submit("/rewind".into()))
        } else {
            session.last_escape_press = Some(now);
            Some(InlineEvent::Cancel)
        }
    } else {
        // Focused composer with content: require consecutive
        // double-Escape. First press arms, second clears current line
        // (multiline) or entire input (single-line, compact/image).
        let now = Instant::now();
        let is_double = action::is_double_escape_press(session.last_escape_press, now);
        if is_double {
            session.last_escape_press = None;
            if session.input_manager.is_single_line() {
                command::clear_input(session);
            } else {
                session.clear_current_line_or_all();
            }
            session.mark_dirty();
            None
        } else {
            session.last_escape_press = Some(now);
            session.clear_inline_prompt_suggestion();
            session.mark_dirty();
            None
        }
    }
}

/// Enter key: newline escape hatches, Ctrl+Enter queueing, and submit/steer dispatch.
pub(super) fn handle_enter_key(
    session: &mut Session,
    has_control: bool,
    has_shift: bool,
    has_alt: bool,
) -> Option<InlineEvent> {
    if !session.input_enabled {
        return None;
    }

    // Check for multiline input options (Shift/Alt)
    if !has_control && (has_shift || has_alt) {
        session.insert_char('\n');
        session.mark_dirty();
        return None;
    }

    if !has_control
        && !has_shift
        && !has_alt
        && session.input_manager.content().trim().is_empty()
        && session.active_pty_session_count() > 0
    {
        session.mark_dirty();
        return Some(InlineEvent::Submit("/jobs".into()));
    }

    // Check for backslash + Enter quick escape (insert newline without submitting)
    if !has_control && session.input_manager.content().ends_with('\\') {
        let mut content = session.input_manager.content().to_string();
        content.pop();
        content.push('\n');
        session.input_manager.set_content(content);
        session.mark_dirty();
        return None;
    }

    if has_control {
        let Some(submitted) = take_submitted_input(session) else {
            session.mark_dirty();
            return if session.is_running_activity() {
                None
            } else {
                Some(InlineEvent::ProcessLatestQueued)
            };
        };
        session.mark_dirty();

        // Ctrl+Enter while a turn is running joins the queue so the
        // message dispatches after the current turn completes.
        // Plain text is batchable so consecutive queued messages
        // coalesce into one turn; slash stays one per turn.
        // Mirrors the app session's Ctrl+Enter path.
        return if session.is_running_activity() {
            if submitted.slash_command_name() == Some("goal") {
                Some(InlineEvent::GoalCommand(submitted))
            } else if submitted.text.trim_start().starts_with('/') {
                session.push_queued_input(submitted.text.clone());
                Some(InlineEvent::QueueSubmit(submitted))
            } else {
                session.push_queued_input(submitted.text.clone());
                Some(InlineEvent::QueueSubmit(submitted.batchable()))
            }
        } else {
            Some(InlineEvent::Submit(submitted))
        };
    }

    if session.consume_enter_jump_to_latest() {
        session.mark_dirty();
        return None;
    }

    let Some(submitted) = take_submitted_input(session) else {
        session.mark_dirty();
        return None;
    };

    session.mark_dirty();

    // While a turn is actively running, enqueue the message so it
    // dispatches after the current turn completes. This avoids racing
    // a mid-turn steer against the tool-batch boundary and the
    // steering-channel lifetime: the MPSC FIFO plus the runloop's
    // drain-then-flush_sync keeps UI-optimistic and authoritative
    // queue snapshots in order. Each plain-Enter stays its own
    // non-batchable turn. In steer mode, plain-text input instead
    // injects into the live turn via `Steer`.
    if session.is_running_activity() {
        if submitted.slash_command_name() == Some("goal") {
            return Some(InlineEvent::GoalCommand(submitted));
        }
        if matches!(session.appearance.busy_enter_behavior, BusyEnterBehavior::Steer) && submitted.is_steerable_text() {
            // Force-add a visible pending row, like the queue path: the
            // runloop owns it until the steer applies after the current
            // tool call, so the message never looks lost.
            session.push_queued_steer_input(submitted.text.clone());
            return Some(InlineEvent::Steer(submitted));
        }
        session.push_queued_input(submitted.text.clone());
        return Some(InlineEvent::QueueSubmit(submitted));
    }
    Some(InlineEvent::Submit(submitted))
}

/// Tab key: accept an inline suggestion, cycle agents on Shift+Tab, else enqueue the draft.
pub(super) fn handle_tab_key(session: &mut Session, key: &KeyEvent, has_shift: bool) -> Option<InlineEvent> {
    if !session.input_enabled {
        return None;
    }

    if session.accept_inline_prompt_suggestion() {
        return None;
    }

    // Shift+Tab arriving as Tab+SHIFT still switches agents; plain Tab
    // enqueues the draft like Ctrl+Enter. Agent cycling lives on
    // BackTab (Shift+Tab) — see `can_cycle_primary_agent`.
    if has_shift {
        if mode_switch_guard::try_cycle_primary_agent(session, key) {
            session.mark_dirty();
            return Some(InlineEvent::CyclePrimaryAgent);
        }
        return None;
    }

    enqueue_tab_draft(session)
}

/// BackTab (Shift+Tab): cycle to the previous primary agent.
pub(super) fn handle_backtab_key(session: &mut Session, key: &KeyEvent) -> Option<InlineEvent> {
    if !session.input_enabled {
        return None;
    }

    session.clear_inline_prompt_suggestion();
    session.mark_dirty();
    if !mode_switch_guard::try_cycle_primary_agent(session, key) {
        return None;
    }
    Some(InlineEvent::CyclePrimaryAgentPrevious)
}

/// Backspace key: word/line deletion under Alt/Command, else char deletion.
pub(super) fn handle_backspace_key(session: &mut Session, has_alt: bool, has_command: bool) -> Option<InlineEvent> {
    if session.input_enabled {
        if has_alt {
            session.delete_word_backward();
        } else if has_command {
            session.clear_current_line_or_all();
        } else {
            session.delete_char();
        }
        session.mark_dirty();
    }
    None
}

/// Delete key: word/line deletion under Alt/Command, else forward char deletion.
pub(super) fn handle_delete_key(session: &mut Session, has_alt: bool, has_command: bool) -> Option<InlineEvent> {
    if session.input_enabled {
        if has_alt {
            session.delete_word_backward();
        } else if has_command {
            session.delete_to_end_of_line();
        } else {
            session.delete_char_forward();
        }
        session.mark_dirty();
    }
    None
}

/// Left arrow: tmux queue-edit recall, selection extension, and word/line/home cursor moves.
pub(super) fn handle_left_key(
    session: &mut Session,
    has_shift: bool,
    has_control: bool,
    has_command: bool,
    has_alt: bool,
) -> Option<InlineEvent> {
    if session.input_enabled {
        let tmux_queue_edit = has_shift
            && !has_control
            && !has_command
            && !has_alt
            && terminal_capabilities::queued_input_edit_uses_shift_left()
            && !session.queued_inputs.is_empty();
        if tmux_queue_edit {
            let edited = session.pop_latest_queued_input();
            if let Some(latest) = &edited {
                session.clear_inline_prompt_suggestion();
                session.input_manager.set_content(latest.label.clone());
                session.input_compact_mode = session.input_compact_placeholder().is_some();
                session.scroll_manager.set_offset(0);
                session.sync_follow_state();
            }
            session.mark_dirty();
            return Some(InlineEvent::EditQueue {
                entry_id: edited.as_ref().map(|entry| entry.id.clone()),
                target_is_steer: edited
                    .as_ref()
                    .is_some_and(|entry| entry.kind == crate::tui::queue::QueueEntryKind::Steer),
                text: edited.map_or_else(String::new, |entry| entry.label),
            });
        }

        session.clear_inline_prompt_suggestion();
        if has_shift && has_command {
            session.select_to_start_of_line();
        } else if has_shift {
            session.select_left();
        } else if has_command {
            session.move_to_start_of_line();
        } else if has_alt {
            session.move_left_word();
        } else {
            session.move_left();
        }
        session.mark_dirty();
    }
    None
}

/// Right arrow: selection extension and word/line/end cursor moves.
pub(super) fn handle_right_key(
    session: &mut Session,
    has_shift: bool,
    has_command: bool,
    has_alt: bool,
) -> Option<InlineEvent> {
    if session.input_enabled {
        session.clear_inline_prompt_suggestion();
        if has_shift && has_command {
            session.select_to_end_of_line();
        } else if has_shift {
            session.select_right();
        } else if has_command {
            session.move_to_end_of_line();
        } else if has_alt {
            session.move_right_word();
        } else {
            session.move_right();
        }
        session.mark_dirty();
    }
    None
}

/// Home key: select-to-start under Shift, else move to start.
pub(super) fn handle_home_key(session: &mut Session, has_shift: bool) -> Option<InlineEvent> {
    if session.input_enabled {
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
    if session.input_enabled {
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

/// Printable character input: help shortcut, Tab-as-char handling, Command/Alt char classes, plain insertion.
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
    if !session.input_enabled {
        return None;
    }

    if ch == '?' && !has_control && !has_alt && !has_command && session.input_manager.content().is_empty() {
        session.show_help_modal();
        return None;
    }

    if ch == '\t' {
        if session.accept_inline_prompt_suggestion() {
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
            _ => {}
        }
        return None;
    }

    if !has_control {
        session.insert_char(ch);
        session.mark_dirty();
    }
    None
}
