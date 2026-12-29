//! Transcript-review viewer and diff-preview key routing.

use super::*;

pub(crate) enum ToolOutputViewerKeyResult {
    NotHandled,
    Handled,
    Emit(InlineEvent),
}

pub(crate) fn handle_tool_output_viewer_key(
    session: &mut Session,
    key: &KeyEvent,
    has_control: bool,
    has_alt: bool,
    has_command: bool,
) -> ToolOutputViewerKeyResult {
    // The review binding itself is an app action and never gets here.
    let toggle_alias = has_alt
        && !has_control
        && !has_command
        && matches!(key.code, KeyCode::Char('o') | KeyCode::Char('O'))
        && session.core.resolve_rebindable_action(key).is_none();
    if toggle_alias {
        return match dispatch_app_action(session, Action::OpenTranscriptReview) {
            ControlFlow::Break(Some(event)) => ToolOutputViewerKeyResult::Emit(event),
            ControlFlow::Break(None) | ControlFlow::Continue(()) => ToolOutputViewerKeyResult::Handled,
        };
    }
    if session.tool_output_viewer_state().is_none() {
        return ToolOutputViewerKeyResult::NotHandled;
    }

    let complete_copy_shortcut =
        has_control && !has_alt && !has_command && matches!(key.code, KeyCode::Char('o') | KeyCode::Char('O'));
    if complete_copy_shortcut {
        let text = session
            .with_review(|session, viewer| viewer.export_text(session))
            .unwrap_or_default();
        session.core.copy_text_to_clipboard(&text);
        session.mark_dirty();
        return ToolOutputViewerKeyResult::Handled;
    }

    let viewer_copy_shortcut = matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C')) && has_control;
    if viewer_copy_shortcut && session.core.mouse_selection.has_selection {
        session.core.mouse_selection.request_copy();
        session.mark_dirty();
        return ToolOutputViewerKeyResult::Handled;
    }

    let fallback_height = session.core.transcript_rows.max(1);
    let held = ReviewKeyModifiers {
        plain: !has_control && !has_alt && !has_command,
        only_control: has_control && !has_alt && !has_command,
        bare_or_control: !has_alt && !has_command,
    };
    let outcome = session.with_review(|session, viewer| route_review_key(session, viewer, key, held, fallback_height));
    match outcome {
        Some(ReviewKeyOutcome::Close) => session.close_tool_output_viewer(),
        Some(ReviewKeyOutcome::Redraw) => session.mark_visual_dirty(),
        Some(ReviewKeyOutcome::Emit(event)) => return ToolOutputViewerKeyResult::Emit(event),
        Some(ReviewKeyOutcome::Ignored) | None => {}
    }
    ToolOutputViewerKeyResult::Handled
}

#[derive(Clone, Copy)]
struct ReviewKeyModifiers {
    plain: bool,
    only_control: bool,
    bare_or_control: bool,
}

enum ReviewKeyOutcome {
    Ignored,
    Redraw,
    Close,
    Emit(InlineEvent),
}

fn route_review_key(
    session: &Session,
    viewer: &mut ToolOutputViewerState,
    key: &KeyEvent,
    held: ReviewKeyModifiers,
    fallback_height: u16,
) -> ReviewKeyOutcome {
    let height = viewer.content_height_or(fallback_height);
    let ReviewKeyModifiers { plain, only_control, bare_or_control } = held;

    if viewer.search_active() {
        match key.code {
            KeyCode::Esc => viewer.cancel_search(),
            KeyCode::Enter => viewer.commit_search(session, height),
            KeyCode::Backspace => viewer.backspace_search(),
            KeyCode::Char(ch) if plain => viewer.insert_search_text(ch.encode_utf8(&mut [0; 4])),
            _ => return ReviewKeyOutcome::Ignored,
        }
        return ReviewKeyOutcome::Redraw;
    }

    match key.code {
        KeyCode::Esc | KeyCode::Char('q' | 'Q') => return ReviewKeyOutcome::Close,
        KeyCode::Char('/') if plain => viewer.start_search(session),
        KeyCode::Char('n') if plain => viewer.jump_next_match(height),
        KeyCode::Char('N') if plain => viewer.jump_previous_match(height),
        KeyCode::Up | KeyCode::Char('k') if plain => viewer.scroll_line_up(session, height),
        KeyCode::Down | KeyCode::Char('j') if plain => viewer.scroll_line_down(session, height),
        KeyCode::PageUp => viewer.scroll_half_page_up(session, height),
        KeyCode::PageDown => viewer.scroll_half_page_down(session, height),
        KeyCode::Char('u' | 'U') if only_control => viewer.scroll_half_page_up(session, height),
        KeyCode::Char('d' | 'D') if only_control => viewer.scroll_half_page_down(session, height),
        KeyCode::Char('b' | 'B') if bare_or_control => viewer.scroll_full_page_up(session, height),
        KeyCode::Char('f' | 'F') if only_control => viewer.scroll_full_page_down(session, height),
        KeyCode::Char(' ' | 'f') if plain => viewer.scroll_full_page_down(session, height),
        KeyCode::Home | KeyCode::Char('g') if plain => viewer.scroll_to_top(session),
        KeyCode::End | KeyCode::Char('G') if plain => viewer.scroll_to_bottom(height),
        KeyCode::Char('[') if plain => {
            return ReviewKeyOutcome::Emit(InlineEvent::OpenToolOutputScrollback(viewer.export_text(session)));
        }
        KeyCode::Char('v' | 'V') if plain => {
            return ReviewKeyOutcome::Emit(InlineEvent::OpenToolOutputInEditor(viewer.export_text(session)));
        }
        _ => return ReviewKeyOutcome::Ignored,
    }
    ReviewKeyOutcome::Redraw
}

pub(crate) enum DiffPreviewKeyResult {
    Emit(InlineEvent),
    Handled,
    NotHandled,
}

pub(crate) fn handle_diff_preview_key(session: &mut Session, key: &KeyEvent) -> DiffPreviewKeyResult {
    let Some(mode) = session.diff_preview_state().map(|state| state.mode) else {
        return DiffPreviewKeyResult::NotHandled;
    };

    match key.code {
        KeyCode::Tab => {
            let Some(diff_state) = session.diff_preview_state_mut() else {
                return DiffPreviewKeyResult::NotHandled;
            };
            if diff_state.current_hunk + 1 < diff_state.hunk_count() {
                diff_state.focus_hunk(diff_state.current_hunk + 1);
            }
            session.mark_dirty();
            DiffPreviewKeyResult::Handled
        }
        KeyCode::BackTab => {
            let Some(diff_state) = session.diff_preview_state_mut() else {
                return DiffPreviewKeyResult::NotHandled;
            };
            if diff_state.current_hunk > 0 {
                diff_state.focus_hunk(diff_state.current_hunk - 1);
            }
            session.mark_dirty();
            DiffPreviewKeyResult::Handled
        }
        KeyCode::Up => {
            let Some(diff_state) = session.diff_preview_state_mut() else {
                return DiffPreviewKeyResult::NotHandled;
            };
            diff_state.scroll_by(-1);
            session.mark_dirty();
            DiffPreviewKeyResult::Handled
        }
        KeyCode::Down => {
            let Some(diff_state) = session.diff_preview_state_mut() else {
                return DiffPreviewKeyResult::NotHandled;
            };
            diff_state.scroll_by(1);
            session.mark_dirty();
            DiffPreviewKeyResult::Handled
        }
        KeyCode::PageUp => {
            let Some(diff_state) = session.diff_preview_state_mut() else {
                return DiffPreviewKeyResult::NotHandled;
            };
            diff_state.scroll_by(-10);
            session.mark_dirty();
            DiffPreviewKeyResult::Handled
        }
        KeyCode::PageDown => {
            let Some(diff_state) = session.diff_preview_state_mut() else {
                return DiffPreviewKeyResult::NotHandled;
            };
            diff_state.scroll_by(10);
            session.mark_dirty();
            DiffPreviewKeyResult::Handled
        }
        KeyCode::Enter => {
            session.close_diff_overlay();
            session.mark_dirty();
            DiffPreviewKeyResult::Emit(InlineEvent::Transient(TransientEvent::Submitted(match mode {
                DiffPreviewMode::EditApproval => TransientSubmission::DiffApply,
                DiffPreviewMode::FileConflict => TransientSubmission::DiffProceed,
                DiffPreviewMode::ReadonlyReview => TransientSubmission::DiffAbort,
            })))
        }
        KeyCode::Char('r') | KeyCode::Char('R') if matches!(mode, DiffPreviewMode::FileConflict) => {
            session.close_diff_overlay();
            session.mark_dirty();
            DiffPreviewKeyResult::Emit(InlineEvent::Transient(TransientEvent::Submitted(
                TransientSubmission::DiffReload,
            )))
        }
        KeyCode::Esc => {
            session.close_diff_overlay();
            session.mark_dirty();
            DiffPreviewKeyResult::Emit(InlineEvent::Transient(TransientEvent::Submitted(match mode {
                DiffPreviewMode::EditApproval => TransientSubmission::DiffReject,
                DiffPreviewMode::FileConflict => TransientSubmission::DiffAbort,
                DiffPreviewMode::ReadonlyReview => TransientSubmission::DiffAbort,
            })))
        }
        KeyCode::Char('1') if matches!(mode, DiffPreviewMode::EditApproval) => {
            let Some(diff_state) = session.diff_preview_state_mut() else {
                return DiffPreviewKeyResult::NotHandled;
            };
            diff_state.trust_mode = crate::tui::core_tui::app::types::TrustMode::Once;
            let mode = diff_state.trust_mode;
            session.mark_dirty();
            DiffPreviewKeyResult::Emit(InlineEvent::Transient(TransientEvent::SelectionChanged(
                TransientSelectionChange::DiffTrustMode { mode },
            )))
        }
        KeyCode::Char('2') if matches!(mode, DiffPreviewMode::EditApproval) => {
            let Some(diff_state) = session.diff_preview_state_mut() else {
                return DiffPreviewKeyResult::NotHandled;
            };
            diff_state.trust_mode = crate::tui::core_tui::app::types::TrustMode::Session;
            let mode = diff_state.trust_mode;
            session.mark_dirty();
            DiffPreviewKeyResult::Emit(InlineEvent::Transient(TransientEvent::SelectionChanged(
                TransientSelectionChange::DiffTrustMode { mode },
            )))
        }
        KeyCode::Char('3') if matches!(mode, DiffPreviewMode::EditApproval) => {
            let Some(diff_state) = session.diff_preview_state_mut() else {
                return DiffPreviewKeyResult::NotHandled;
            };
            diff_state.trust_mode = crate::tui::core_tui::app::types::TrustMode::Always;
            let mode = diff_state.trust_mode;
            session.mark_dirty();
            DiffPreviewKeyResult::Emit(InlineEvent::Transient(TransientEvent::SelectionChanged(
                TransientSelectionChange::DiffTrustMode { mode },
            )))
        }
        KeyCode::Char('4') if matches!(mode, DiffPreviewMode::EditApproval) => {
            let Some(diff_state) = session.diff_preview_state_mut() else {
                return DiffPreviewKeyResult::NotHandled;
            };
            diff_state.trust_mode = crate::tui::core_tui::app::types::TrustMode::AutoTrust;
            let mode = diff_state.trust_mode;
            session.mark_dirty();
            DiffPreviewKeyResult::Emit(InlineEvent::Transient(TransientEvent::SelectionChanged(
                TransientSelectionChange::DiffTrustMode { mode },
            )))
        }
        _ => DiffPreviewKeyResult::NotHandled,
    }
}
