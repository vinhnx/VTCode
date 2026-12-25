use super::*;
mod key_handlers;

use key_handlers::{
    handle_backspace_key, handle_backtab_key, handle_char_key, handle_delete_key, handle_emacs_char_key,
    handle_end_key, handle_enter_key, handle_escape_key, handle_home_key, handle_left_key, handle_right_key,
    handle_tab_key,
};
use ratatui::crossterm::event::KeyModifiers;

use super::super::types::{InlineSegment, OverlayEvent, OverlaySubmission, SubmittedInput};
use crate::tui::core_tui::runner::TuiSessionDriver;
use crate::tui::core_tui::session::config::BusyEnterBehavior;
use crate::tui::core_tui::session::mode_switch_guard::{self};
use crate::tui::ui::tui::session::modal::{ModalKeyModifiers, ModalListKeyResult};

/// The `app/session/events/{submit,paste}.rs` helpers are intentional
/// near-twins for `AppSession`, not duplicates of the ones here: the app
/// copies route stop/pause/resume, auto-submit secure-prompt pastes, and
/// refresh input triggers, which the core `Session` copies must not do.
///
/// Shared Tab-to-queue path mirroring `Ctrl+Enter`.
///
/// Tab accepts ghost suggestions first (caller handles that), then enqueues
/// the draft: running turns get `QueueSubmit`, idle turns get `Submit`, and
/// empty drafts get `ProcessLatestQueued` (idle) or nothing (busy).
/// Every queued draft drains as its own FIFO turn; the legacy batchable
/// marker is ignored by the shared drain, and slash keeps one-per-turn routing.
fn enqueue_tab_draft(session: &mut Session) -> Option<InlineEvent> {
    let Some(submitted) = take_submitted_input(session) else {
        session.mark_dirty();
        return if session.is_running_activity() {
            None
        } else {
            Some(InlineEvent::ProcessLatestQueued)
        };
    };
    session.mark_dirty();
    if session.is_running_activity() {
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
    }
}

pub(super) fn handle_paste(session: &mut Session, content: &str) {
    if let Some(modal) = session.modal_state_mut() {
        if let (Some(list), Some(search)) = (modal.list.as_mut(), modal.search.as_mut()) {
            search.insert(content);
            list.apply_search(&search.query, search.fuzzy);
            session.mark_dirty();
            return;
        }
        if modal.secure_prompt.is_none() || modal.list.is_some() {
            return;
        }
    } else if let Some(wizard) = session.wizard_overlay_mut() {
        if let Some(search) = wizard.search.as_mut() {
            search.insert(content);
            if let Some(step) = wizard.steps.get_mut(wizard.current_step) {
                step.list.apply_search(&search.query, search.fuzzy);
            }
            session.mark_dirty();
            return;
        }
        if wizard.paste_notes(content) {
            session.mark_dirty();
        }
        return;
    }

    if session.input_enabled {
        session.insert_paste_text(content);
        session.mark_dirty();
    }
}

fn copy_selected_input_if_requested(session: &mut Session, key: &KeyEvent, has_command: bool) -> bool {
    // Composer selection must not pre-empt the active modal's Ctrl+C handling.
    // Transcript mouse selection is handled separately by `handle_interrupt`.
    if !session.input_enabled() {
        return false;
    }

    let is_copy_shortcut = if has_command {
        matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
    } else {
        match key.code {
            KeyCode::Char('c') | KeyCode::Char('C') => key.modifiers.contains(KeyModifiers::CONTROL),
            KeyCode::Char('\u{3}') => true,
            _ => false,
        }
    };

    if !is_copy_shortcut {
        return false;
    }

    if session.copy_input_selection_to_clipboard() {
        session.mark_dirty();
        return true;
    }

    false
}

pub(super) fn process_key(session: &mut Session, key: KeyEvent) -> Option<InlineEvent> {
    let key = action::normalize_terminal_control_event(key);
    if !session.has_active_overlay()
        && key.code == KeyCode::F(8)
        && key.kind != KeyEventKind::Release
        && session.toggle_latest_diagnostic()
    {
        return None;
    }
    let modifiers = key.modifiers;
    let has_control = modifiers.contains(KeyModifiers::CONTROL);
    let has_shift = modifiers.contains(KeyModifiers::SHIFT);
    let raw_alt = modifiers.contains(KeyModifiers::ALT);
    let raw_meta = modifiers.contains(KeyModifiers::META);
    let has_super = modifiers.contains(KeyModifiers::SUPER);
    // Command key detection: prioritize Command/Super over Alt
    // On macOS: Command = SUPER, on some terminals Alt = META
    let has_command = has_super || raw_meta;
    let has_alt = raw_alt && !has_command;

    // Double-Escape must be consecutive: any non-Esc key disarms the timer.
    if !matches!(key.code, KeyCode::Esc) {
        session.last_escape_press = None;
    }

    // Only the composer owner may consume Ctrl+C as an input-selection copy.
    // Active modal and runtime owners route the same key below.
    if copy_selected_input_if_requested(session, &key, has_command) {
        return None;
    }

    if let Some(modal) = session.modal_state_mut() {
        let modal_modifiers = ModalKeyModifiers {
            control: has_control,
            alt: has_alt,
            command: has_command,
        };

        if let Some(action) = modal.hotkey_action(&key, modal_modifiers) {
            session.close_overlay();
            session.mark_dirty();
            return Some(InlineEvent::Overlay(OverlayEvent::Submitted(OverlaySubmission::Hotkey(action))));
        }

        // Text-only modals (no list): close on Esc or any keypress.
        // Without a list, handle_list_key_event returns NotHandled for all keys,
        // so we must handle the close/consume logic here to prevent keys from
        // falling through to normal input processing.
        // Secure prompt modals are excluded: character input must reach the
        // input handler so typed text and pasted content populate the field.
        if modal.list.is_none() && modal.secure_prompt.is_none() {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    session.close_overlay();
                    session.mark_dirty();
                    return Some(InlineEvent::Overlay(OverlayEvent::Cancelled));
                }
                code => {
                    if modal.scroll_help_with_key(code) {
                        session.mark_dirty();
                    }
                    // Consume all other key events so they don't reach the input handler
                    return None;
                }
            }
        }

        let result = modal.handle_list_key_event(&key, modal_modifiers);

        match result {
            ModalListKeyResult::Redraw => {
                session.mark_dirty();
                return None;
            }
            ModalListKeyResult::Emit(event) => {
                session.mark_dirty();
                return Some(event);
            }
            ModalListKeyResult::HandledNoRedraw => {
                return None;
            }
            ModalListKeyResult::Submit(event) | ModalListKeyResult::Cancel(event) => {
                session.close_overlay();
                return Some(event);
            }
            ModalListKeyResult::NotHandled => {}
        }
    }

    if let Some(wizard) = session.wizard_overlay_mut() {
        let result = wizard.handle_key_event(
            &key,
            ModalKeyModifiers {
                control: has_control,
                alt: has_alt,
                command: has_command,
            },
        );

        match result {
            ModalListKeyResult::Redraw => {
                session.mark_dirty();
                return None;
            }
            ModalListKeyResult::Emit(event) => {
                session.mark_dirty();
                return Some(event);
            }
            ModalListKeyResult::HandledNoRedraw => {
                return None;
            }
            ModalListKeyResult::Submit(event) => {
                session.close_overlay();
                return Some(event);
            }
            ModalListKeyResult::Cancel(event) => {
                session.close_overlay();
                return Some(event);
            }
            ModalListKeyResult::NotHandled => {}
        }
    }

    // Arrow-Up/Down navigate history only for single-row input. A multi-row
    // composer (soft-wrapped or logical lines) always consumes Up/Down as
    // intra-buffer cursor moves (no-op at the first/last visual row).
    // Ctrl+P/N remain unconditional history shortcuts via the hardcoded
    // paths below.
    // Shift is excluded so Shift+Up/Down keep their prior fallback behavior
    // instead of being consumed as plain cursor moves (which would discard
    // selection semantics). Rebound or explicitly unbound Up/Down fall through
    // to the binding dispatch below, matching the app-layer fallback.
    if !has_control && !has_alt && !has_command && !has_shift {
        let cursor_move_claims_key = match key.code {
            KeyCode::Up => match session.bindings.resolve(&key) {
                Some(Action::HistoryPrevious) => true,
                None => !session.rebindable_action_is_overridden(Action::HistoryPrevious),
                _ => false,
            },
            KeyCode::Down => match session.bindings.resolve(&key) {
                Some(Action::HistoryNext) => true,
                None => !session.rebindable_action_is_overridden(Action::HistoryNext),
                _ => false,
            },
            _ => false,
        };
        if cursor_move_claims_key {
            if session.is_multi_row_composer() {
                // Multi-row composer (soft-wrapped or logical lines) consumes
                // Up/Down as intra-buffer moves (no-op at the first/last
                // visual row) and never traverses history.
                if matches!(key.code, KeyCode::Up) {
                    let _ = session.move_up_within_composer();
                } else {
                    let _ = session.move_down_within_composer();
                }
                session.mark_dirty();
                return None;
            }
            match key.code {
                KeyCode::Up => {
                    if session.move_cursor_up_for_history() {
                        session.mark_dirty();
                        return None;
                    }
                }
                KeyCode::Down if session.move_cursor_down_for_history() => {
                    session.mark_dirty();
                    return None;
                }
                _ => {}
            }
        }
    }

    // Binding store: resolve user-rebindable actions first. Readline editing
    // shortcuts remain owned by the hardcoded composer paths below.
    if let Some(action) = session.bindings.resolve(&key) {
        let is_readline_key = action::is_readline_editing_key(&key);
        let is_app_owned_action = matches!(action, Action::OpenTranscriptReview | Action::ToggleTranscriptRenderMode);
        if !is_readline_key && !is_app_owned_action {
            return action::dispatch_rebindable_action(session, action);
        }
    }

    // Emacs/readline character shortcuts dispatch before the main match;
    // unmatched characters fall through to the catch-all Char arm.
    if let Some(result) = handle_emacs_char_key(session, key.code, has_control, has_command, has_alt) {
        return result;
    }

    match key.code {
        // --- Context-sensitive keys (too complex to rebind) ---
        KeyCode::Esc => handle_escape_key(session),
        KeyCode::Enter => handle_enter_key(session, has_control, has_shift, has_alt),
        KeyCode::Tab => handle_tab_key(session, &key, has_shift),
        KeyCode::BackTab => handle_backtab_key(session, &key),
        KeyCode::Backspace => handle_backspace_key(session, has_alt, has_command),
        KeyCode::Delete => handle_delete_key(session, has_alt, has_command),
        KeyCode::Left => handle_left_key(session, has_shift, has_control, has_command, has_alt),
        KeyCode::Right => handle_right_key(session, has_shift, has_command, has_alt),
        KeyCode::Home => handle_home_key(session, has_shift),
        KeyCode::End => handle_end_key(session, has_shift),

        // --- Character input ---
        KeyCode::Char(ch) => handle_char_key(session, &key, ch, has_control, has_shift, has_alt, has_command),
        _ => None,
    }
}

fn can_cycle_primary_agent(session: &Session, key: &KeyEvent) -> bool {
    // Agent/mode switching lives on Shift+Tab only (BackTab). Plain Tab
    // enqueues the draft like Ctrl+Enter, so it must not cycle.
    // Crossterm reports Shift+Tab as BackTab (with or without SHIFT bit);
    // some terminals report Tab+SHIFT instead — accept both.
    let valid_modifiers = match key.code {
        KeyCode::BackTab => key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT,
        KeyCode::Tab => key.modifiers == KeyModifiers::SHIFT,
        KeyCode::Char('\t') => key.modifiers == KeyModifiers::SHIFT,
        _ => false,
    };
    valid_modifiers && !session.has_active_overlay()
}

/// Notice shown when the user requests a primary-agent mode switch while a turn
/// is actively processing. Mode switches are locked for the duration of a turn.
fn push_mode_switch_busy_notice(session: &mut Session) {
    session.push_line(
        InlineMessageKind::Warning,
        vec![InlineSegment {
            text: mode_switch_guard::MODE_SWITCH_BUSY_NOTICE.to_string(),
            style: Arc::new(InlineTextStyle::default()),
        }],
    );
    session.mark_dirty();
}

impl mode_switch_guard::ModeSwitchGuardSession for Session {
    fn is_running_activity(&self) -> bool {
        TuiSessionDriver::is_running_activity(self)
    }

    fn is_mode_switch_locked(&self) -> bool {
        self.activity_state.locks_mode_switch()
    }

    fn can_cycle_primary_agent(&self, key: &KeyEvent) -> bool {
        can_cycle_primary_agent(self, key)
    }

    fn notify_mode_switch_busy(&mut self) {
        push_mode_switch_busy_notice(self);
    }
}

fn take_submitted_input(session: &mut Session) -> Option<SubmittedInput> {
    let submitted = session.input_manager.content().to_owned();
    let submitted_entry = session.input_manager.current_history_entry();
    clear_submitted_input(session);

    if submitted_entry.is_empty() {
        return None;
    }

    let attachments = submitted_entry.attachment_elements();
    session.remember_submitted_input(submitted_entry);
    Some(SubmittedInput::new(submitted, attachments))
}

fn clear_submitted_input(session: &mut Session) {
    session.input_manager.clear();
    session.clear_suggested_prompt_state();
    session.clear_inline_prompt_suggestion();
    session.input_compact_mode = false;
    session.scroll_manager.set_offset(0);
    session.sync_follow_state();
}
