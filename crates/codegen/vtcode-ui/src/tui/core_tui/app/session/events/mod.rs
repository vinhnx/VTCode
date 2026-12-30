use super::*;
use ratatui::crossterm::event::KeyModifiers;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Instant;

use super::super::types::{
    ContentPart, DiffPreviewMode, InlineTextStyle, TransientEvent, TransientSelectionChange, TransientSubmission,
};
use crate::tui::core_tui::app::types::InlineMessageKind;
use crate::tui::core_tui::runner::TuiSessionDriver;
use crate::tui::core_tui::session::action::{Action, is_double_escape_press, normalize_terminal_event};
use crate::tui::core_tui::session::modal::{ModalKeyModifiers, ModalListKeyResult};
use crate::tui::core_tui::session::mode_switch_guard::{self};
use crate::tui::core_tui::types::InlineSegment;
use crate::tui::core_tui::types::{
    InlineEvent as CoreInlineEvent, OverlayEvent, OverlaySelectionChange, SubmittedInput,
};
use crate::tui::ui::theme;

mod emit;
mod history;
mod key_actions;
mod key_handlers;
mod modal_keys;
pub(crate) mod paste;
mod secure_prompt;
mod submit;
mod viewer;

pub(super) use emit::emit_inline_event;
use history::input_history_entries;
pub(super) use history::open_history_picker;
use key_actions::{handle_enter_key, handle_escape_key, handle_left_key, handle_right_key};
use key_handlers::{
    handle_backspace_key, handle_backtab_key, handle_char_class_key, handle_char_key, handle_delete_key,
    handle_down_key, handle_end_key, handle_home_key, handle_tab_key, handle_up_key,
};
use modal_keys::{is_inline_lists_toggle_shortcut, maybe_show_help_modal};
pub(super) use paste::handle_paste;
pub(crate) use paste::{ClipboardTextError, read_clipboard_text};
use paste::{copy_selected_input_if_requested, handle_raw_text_paste_shortcut_with, is_raw_text_paste_shortcut};
use secure_prompt::handle_secure_prompt_key;
#[cfg(test)]
use submit::handle_running_slash_command_block_for_input;
use submit::{
    clear_submitted_input, enqueue_tab_draft, extract_slash_command_name, handle_running_slash_command_block,
    maybe_handle_busy_steering_command, take_submitted_input,
};
use viewer::{DiffPreviewKeyResult, ToolOutputViewerKeyResult, handle_diff_preview_key, handle_tool_output_viewer_key};

/// Run `action` on behalf of a click. Same path as its key, minus the
/// contextual key handlers that sit between the two layers.
pub(super) fn dispatch_action(session: &mut Session, action: Action) -> Option<InlineEvent> {
    match dispatch_app_action(session, action) {
        ControlFlow::Break(event) => event,
        ControlFlow::Continue(()) => dispatch_core_action(session, action),
    }
}

fn dispatch_core_action(session: &mut Session, action: Action) -> Option<InlineEvent> {
    let event = session.core.dispatch_rebindable_action(action);
    if matches!(action, Action::EditQueue | Action::Exit) {
        // These can change the draft, which the palettes follow.
        session.update_input_triggers();
        session.sync_queue_panel();
    }
    event.map(Into::into)
}

/// Actions that the app layer owns ahead of every panel's own keys.
/// `Continue` leaves the action to those panels, then to the core session.
fn dispatch_app_action(session: &mut Session, action: Action) -> ControlFlow<Option<InlineEvent>> {
    match action {
        Action::ToggleToolDisplayMode => {
            session.invalidate_transcript_cache();
            session.mark_dirty();
            ControlFlow::Break(Some(InlineEvent::ToggleToolDisplayMode))
        }
        Action::ToggleTaskPanel => {
            session.toggle_task_panel();
            ControlFlow::Break(None)
        }
        Action::ToggleQueuePanel => {
            session.toggle_queue_panel();
            ControlFlow::Break(None)
        }
        Action::OpenTranscriptReview => {
            let width = session.core.transcript_width.max(1);
            let height = session.core.transcript_rows.max(1);
            if session.tool_output_viewer_state().is_some() {
                session.close_tool_output_viewer();
            } else {
                session.open_tool_output_viewer(width, height, None);
            }
            ControlFlow::Break(None)
        }
        Action::BackgroundOperation if session.local_agents_visible() && !session.core.has_active_foreground_pty() => {
            // Toggle-close: the same shortcut that opens the panel hides it again.
            // Entries, selection, and expanded state are retained, so reopening
            // is instant. A live foreground command keeps priority: fall through
            // and emit so the runloop can background it.
            let stop_stream = session.close_local_agents_drawer(true);
            session.mark_dirty();
            ControlFlow::Break(stop_stream)
        }
        Action::ToggleTranscriptRenderMode => {
            let toggled = session.with_review(|session, viewer| viewer.toggle_render_mode(session));
            if toggled.is_none() {
                return ControlFlow::Continue(());
            }
            session.mark_dirty();
            ControlFlow::Break(None)
        }
        Action::FocusInput => {
            // Return to the composer from any key-capturing app layer. Each
            // dismissal mirrors its Esc path; the diff preview is excluded
            // because its Esc submits a reject/abort decision, which a focus
            // key must never take implicitly. The picker cancels first: its
            // draft restore re-triggers palette matching, so palettes close
            // after it to land in a bare input.
            if session.tool_output_viewer_state().is_some() {
                session.close_tool_output_viewer();
            }
            if session.history_picker_state.active {
                session.history_picker_state.cancel(&mut session.core.input_manager);
                session.finish_history_picker_interaction(true);
            }
            if session.agent_palette_visible() {
                session.close_agent_palette();
            }
            if session.file_palette_visible() {
                session.close_file_palette();
            }
            slash::clear_slash_suggestions(session);
            let stop_stream = session
                .local_agents_visible()
                .then(|| session.close_local_agents_drawer(true))
                .flatten();
            session.cancel_theme_preview();
            session.mark_dirty();
            let focused = session.core.dispatch_rebindable_action(Action::FocusInput).map(Into::into);
            ControlFlow::Break(stop_stream.or(focused))
        }
        _ => ControlFlow::Continue(()),
    }
}

pub(super) fn process_key(session: &mut Session, key: KeyEvent) -> Option<InlineEvent> {
    process_key_with_clipboard_readers(session, key, read_clipboard_text)
}

#[cfg(test)]
pub(super) fn process_key_with_clipboard_text_reader(
    session: &mut Session,
    key: KeyEvent,
    text_reader: impl FnMut() -> Result<String, ClipboardTextError>,
) -> Option<InlineEvent> {
    process_key_with_clipboard_readers(session, key, text_reader)
}

#[cfg_attr(feature = "profiling", hotpath::measure)]
fn process_key_with_clipboard_readers(
    session: &mut Session,
    key: KeyEvent,
    text_reader: impl FnMut() -> Result<String, ClipboardTextError>,
) -> Option<InlineEvent> {
    let key = normalize_terminal_event(key);
    // A key the user configured wins over every fixed use of it below.
    let configured_action = session.core.resolve_rebindable_action(&key);
    if configured_action.is_none()
        && !session.has_active_overlay()
        && key.code == KeyCode::F(8)
        && key.kind != KeyEventKind::Release
        && session.core.toggle_latest_diagnostic()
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
        session.core.last_escape_press = None;
    }

    if copy_selected_input_if_requested(session, &key, has_command) {
        return None;
    }

    if is_raw_text_paste_shortcut(&key, has_control, has_alt, has_command, has_shift) {
        if session.core.input_enabled() {
            handle_raw_text_paste_shortcut_with(session, text_reader);
        }
        return None;
    }

    // Secure prompt modals own their own key handling. They render as
    // `FloatingOverlay` (Modal focus policy), which disables the regular
    // composer via `core.input_enabled() == false`. The normal key handler
    // gates every character insertion on `input_enabled()`, so without this
    // dedicated handler typed characters would never reach the masked input
    // field. The handler edits the shared input manager directly — the modal
    // renderer reads `input_manager.content()` / `cursor()` to display the
    // masked value — and scopes accepted keys to text editing plus
    // submit/cancel, so composer shortcuts (Ctrl+M, Alt+S, …) do not leak
    // through while the user is entering a secret.
    if session
        .modal_state_mut()
        .is_some_and(|m| m.list.is_none() && m.secure_prompt.is_some())
    {
        return handle_secure_prompt_key(session, key, has_control, has_shift, has_alt, has_command);
    }

    let focus_input_requested = session.has_active_overlay() && configured_action == Some(Action::FocusInput);

    if let Some(modal) = session.modal_state_mut() {
        let modal_modifiers = ModalKeyModifiers {
            control: has_control,
            alt: has_alt,
            command: has_command,
        };

        if let Some(action) = modal.hotkey_action(&key, modal_modifiers) {
            session.close_overlay();
            session.mark_dirty();
            return Some(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Hotkey(action.into()))));
        }

        // FocusInput dismisses text-only modals exactly like Esc (the
        // catch-all below would otherwise swallow the chord). List modals
        // fall through to the FocusInput arm, which preserves Cancel emission.
        if modal.list.is_none() && modal.secure_prompt.is_none() && focus_input_requested {
            session.close_overlay();
            session.mark_dirty();
            return None;
        }

        // Text-only modals (no list, no secure prompt): close on Esc or any
        // keypress. Secure prompt modals are handled above and excluded here
        // so character input can flow through to the normal input handler.
        if modal.list.is_none() && modal.secure_prompt.is_none() {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    session.close_overlay();
                    session.mark_dirty();
                    return None;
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
                // Synchronous preview: fire the callback and sync session theme
                // before returning so the render picks up the preview in the
                // same frame as the cursor movement.
                if let Some(ref cb) = session.preview_callback
                    && let CoreInlineEvent::Overlay(OverlayEvent::SelectionChanged(OverlaySelectionChange::List(
                        ref selection,
                    ))) = event
                {
                    let _ = cb(Some(selection));
                    if theme::has_preview_theme() {
                        session.sync_theme_from_runtime();
                    }
                }
                return Some(event.into());
            }
            ModalListKeyResult::HandledNoRedraw => {
                return None;
            }
            ModalListKeyResult::Submit(event) => {
                session.close_overlay();
                return Some(event.into());
            }
            ModalListKeyResult::Cancel(event) => {
                session.cancel_theme_preview();
                session.close_overlay();
                return Some(event.into());
            }
            ModalListKeyResult::NotHandled => {}
        }
    }

    match session.handle_background_viewer_key(&key) {
        local_agents::LocalAgentsKeyResult::Emit(event) => return Some(event),
        local_agents::LocalAgentsKeyResult::Handled => return None,
        local_agents::LocalAgentsKeyResult::NotHandled => {}
    }

    // While the review search input owns the keyboard, a bare letter is text
    // even when it is also bound to an action (`r` switches rich/raw).
    let typing_review_search = matches!(key.code, KeyCode::Char(_))
        && !has_control
        && !has_alt
        && !has_command
        && session
            .tool_output_viewer_state()
            .is_some_and(ToolOutputViewerState::search_active);
    if let Some(action) = configured_action
        && !typing_review_search
        && let ControlFlow::Break(event) = dispatch_app_action(session, action)
    {
        return event;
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
                return Some(event.into());
            }
            ModalListKeyResult::HandledNoRedraw => {
                return None;
            }
            ModalListKeyResult::Submit(event) => {
                session.close_overlay();
                return Some(event.into());
            }
            ModalListKeyResult::Cancel(event) => {
                session.close_overlay();
                return Some(event.into());
            }
            ModalListKeyResult::NotHandled => {}
        }
    }

    match session.handle_queue_panel_key(&key) {
        local_agents::LocalAgentsKeyResult::Emit(event) => return Some(event),
        local_agents::LocalAgentsKeyResult::Handled => return None,
        local_agents::LocalAgentsKeyResult::NotHandled => {}
    }

    match session.handle_local_agents_key(&key) {
        local_agents::LocalAgentsKeyResult::Emit(event) => return Some(event),
        local_agents::LocalAgentsKeyResult::Handled => return None,
        local_agents::LocalAgentsKeyResult::NotHandled => {}
    }

    if session.inline_lists_visible() && session.handle_agent_palette_key(&key) {
        return None;
    }

    if session.inline_lists_visible() && session.handle_file_palette_key(&key) {
        return None;
    }

    if slash::try_handle_slash_navigation(session, &key, has_control, has_alt, has_command) {
        return None;
    }

    match handle_tool_output_viewer_key(session, &key, has_control, has_alt, has_command) {
        ToolOutputViewerKeyResult::Emit(event) => return Some(event),
        ToolOutputViewerKeyResult::Handled => return None,
        ToolOutputViewerKeyResult::NotHandled => {}
    }

    match handle_diff_preview_key(session, &key) {
        DiffPreviewKeyResult::Emit(event) => return Some(event),
        DiffPreviewKeyResult::Handled => return None,
        DiffPreviewKeyResult::NotHandled => {}
    }

    // Ctrl+R and Ctrl+S (readline search, both directions) open the picker.
    if has_control
        && configured_action.is_none()
        && matches!(key.code, KeyCode::Char('r' | 'R' | 's' | 'S'))
        && !session.history_picker_visible()
    {
        open_history_picker(session);
        return None;
    }

    // Handle history picker if active
    if session.inline_lists_visible() && session.history_picker_visible() {
        let history = input_history_entries(session);
        let was_active = session.history_picker_visible();
        let handled = history_picker::handle_history_picker_key(
            &key,
            &mut session.history_picker_state,
            &mut session.core.input_manager,
            &history,
        );
        if handled {
            session.finish_history_picker_interaction(was_active);
            session.mark_dirty();
            return None;
        }
    }

    if configured_action.is_none() && is_inline_lists_toggle_shortcut(&key, has_control, has_alt, has_command) {
        session.toggle_inline_lists_visibility();
        return None;
    }

    if let Some(action) = configured_action {
        let contextual_arrow_action = match key.code {
            KeyCode::Up => Some(Action::HistoryPrevious),
            KeyCode::Down => Some(Action::HistoryNext),
            _ => None,
        };
        let preserve_contextual_arrow = contextual_arrow_action == Some(action);
        let overridden_contextual_arrow = contextual_arrow_action
            .is_some_and(|contextual_action| session.core.rebindable_action_is_overridden(contextual_action));

        let render_mode_without_viewer =
            action == Action::ToggleTranscriptRenderMode && session.tool_output_viewer_state().is_none();
        if !render_mode_without_viewer && !preserve_contextual_arrow {
            return dispatch_core_action(session, action);
        }

        if overridden_contextual_arrow && contextual_arrow_action != Some(action) {
            return None;
        }
    } else if let Some(contextual_action) = match key.code {
        KeyCode::Up => Some(Action::HistoryPrevious),
        KeyCode::Down => Some(Action::HistoryNext),
        _ => None,
    } && session.core.rebindable_action_is_overridden(contextual_action)
    {
        // An explicit replacement or empty list removes the old arrow action;
        // do not let the legacy contextual fallback resurrect it.
        return None;
    }

    // Character-class shortcuts dispatch before the main match; unmatched
    // characters fall through to the catch-all Char arm.
    if let Some(result) = handle_char_class_key(session, &key, has_control, has_alt, has_command) {
        return result;
    }

    match key.code {
        KeyCode::BackTab => handle_backtab_key(session, &key),
        KeyCode::Esc => handle_escape_key(session),
        KeyCode::PageUp if !session.core.rebindable_action_is_overridden(Action::ScrollPageUp) => {
            session.scroll_page_up();
            session.mark_dirty();
            Some(InlineEvent::ScrollPageUp)
        }
        KeyCode::PageDown if !session.core.rebindable_action_is_overridden(Action::ScrollPageDown) => {
            session.scroll_page_down();
            session.mark_dirty();
            Some(InlineEvent::ScrollPageDown)
        }
        KeyCode::Home if has_control && session.core.fullscreen.active => {
            session.scroll_to_top();
            session.mark_dirty();
            None
        }
        KeyCode::End if has_control && session.core.fullscreen.active => {
            session.scroll_to_bottom();
            session.mark_dirty();
            None
        }
        KeyCode::Up => handle_up_key(session, has_control, has_shift, has_alt, has_command),
        KeyCode::Down => handle_down_key(session, &key, has_control, has_shift, has_alt, has_command),
        KeyCode::Enter => handle_enter_key(session, has_control, has_shift, has_alt),
        KeyCode::Tab => handle_tab_key(session),
        KeyCode::Backspace => handle_backspace_key(session, has_control || has_alt, has_command),
        KeyCode::Delete => handle_delete_key(session, has_control || has_alt, has_command),
        KeyCode::Left => handle_left_key(session, has_control, has_shift, has_alt, has_command),
        KeyCode::Right => handle_right_key(session, has_shift, has_control || has_alt, has_command),
        KeyCode::Home => handle_home_key(session, has_shift),
        KeyCode::End => handle_end_key(session, has_shift),
        KeyCode::Char(ch) => handle_char_key(session, ch, has_control, has_alt, has_command),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
