//! Docked panel that lists the queued prompts, with keys and buttons to edit,
//! delete, and clear them. The queue row of the composer stack opens it.

use ratatui::crossterm::event::KeyModifiers;

use super::impl_render::{DockedRows, render_docked_rows};
use super::layout::split_docked_rows_area;
use super::local_agents::LocalAgentsKeyResult as PanelKeyResult;
use super::*;
use crate::tui::core_tui::session::action::Action;
use crate::tui::core_tui::session::cta::CtaCommand;
use crate::tui::core_tui::session::inline_list::{InlineListRow, list_cursor};
use crate::tui::core_tui::session::queue::{queue_counts, queue_entry_key, queue_entry_preview};
use crate::tui::queue::QueueEntryKind;

const KEY_HINTS: &str = "↑↓ select · Enter edit · Ctrl+X delete · Ctrl+U clear all · Esc hide";
/// While the composer holds a draft, the keys edit that draft.
const DRAFT_HINTS: &str = "Send or clear the draft to use the list keys · Esc hide";
const EDIT_BUTTON: &str = "edit";
const DELETE_BUTTON: &str = "delete";
/// Columns of both buttons, each with a gap of two before it.
const BUTTON_COLUMNS: u16 = 14;
/// Narrower lists leave the row to its text.
const BUTTONS_MIN_COLUMNS: u16 = 40;

/// The selected prompt. It is followed by id, because the queue moves up when
/// its first prompt runs.
#[derive(Clone, Debug, Default)]
pub(super) struct QueuePanelState {
    index: usize,
    id: Option<String>,
}

impl AppSession {
    fn queue_panel_visible(&self) -> bool {
        self.transient_host.is_visible(TransientSurface::QueuePanel)
    }

    /// Show the queue panel, or hide it when it is showing. Without a queued
    /// prompt there is nothing to show.
    pub(super) fn toggle_queue_panel(&mut self) {
        if self.queue_panel_visible() {
            self.close_transient_surface(TransientSurface::QueuePanel);
        } else if !self.core.queued_inputs.is_empty() {
            self.queue_panel = QueuePanelState::default();
            self.show_transient_surface(TransientSurface::QueuePanel);
        }
        self.mark_dirty();
    }

    /// Close the panel once the last prompt left the queue.
    pub(super) fn sync_queue_panel(&mut self) {
        if self.core.queued_inputs.is_empty() {
            self.close_transient_surface(TransientSurface::QueuePanel);
        }
    }

    fn selected_queued(&self) -> Option<usize> {
        let last = self.core.queued_inputs.len().checked_sub(1)?;
        let followed = self
            .queue_panel
            .id
            .as_ref()
            .and_then(|id| self.core.queued_inputs.iter().position(|entry| entry.id == *id));
        Some(followed.unwrap_or(self.queue_panel.index.min(last)))
    }

    fn select_queued_index(&mut self, index: usize) {
        self.queue_panel = QueuePanelState {
            index,
            id: self.core.queued_inputs.get(index).map(|entry| entry.id.clone()),
        };
        self.mark_dirty();
    }

    fn queued_index(&self, key: u64) -> Option<usize> {
        self.core.queued_inputs.iter().position(|entry| queue_entry_key(entry) == key)
    }

    pub(super) fn select_queued(&mut self, key: u64) {
        if let Some(index) = self.queued_index(key) {
            self.select_queued_index(index);
        }
    }

    pub(super) fn edit_queued(&mut self, key: u64) -> Option<InlineEvent> {
        self.queued_index(key).and_then(|index| self.edit_queued_at(index))
    }

    pub(super) fn delete_queued(&mut self, key: u64) -> Option<InlineEvent> {
        self.queued_index(key).and_then(|index| self.delete_queued_at(index))
    }

    fn edit_queued_at(&mut self, index: usize) -> Option<InlineEvent> {
        let event = self.core.edit_queued_input(index);
        self.update_input_triggers();
        self.sync_queue_panel();
        event.map(Into::into)
    }

    fn delete_queued_at(&mut self, index: usize) -> Option<InlineEvent> {
        let selected = self.selected_queued();
        let event = self.core.delete_queued_input(index);
        if selected == Some(index) {
            // The row that took its place is selected next.
            self.select_queued_index(index.min(self.core.queued_inputs.len().saturating_sub(1)));
        }
        self.sync_queue_panel();
        event.map(Into::into)
    }

    pub(super) fn clear_queue(&mut self) -> Option<InlineEvent> {
        let cleared = self.core.clear_queued_inputs();
        self.sync_queue_panel();
        cleared.then_some(InlineEvent::ClearQueue)
    }

    /// Keys of the open panel. The composer stays live: once it holds text,
    /// every key but Esc belongs to that draft.
    pub(super) fn handle_queue_panel_key(&mut self, key: &KeyEvent) -> PanelKeyResult {
        if !self.queue_panel_visible() || self.has_active_overlay() {
            return PanelKeyResult::NotHandled;
        }
        let plain = key.modifiers.is_empty();
        if key.code == KeyCode::Esc && plain {
            self.toggle_queue_panel();
            return PanelKeyResult::Handled;
        }
        let Some(selected) = self.selected_queued().filter(|_| self.core.input_manager.content().is_empty()) else {
            return PanelKeyResult::NotHandled;
        };
        let last = self.core.queued_inputs.len() - 1;
        let control = key.modifiers == KeyModifiers::CONTROL;
        let event = match key.code {
            KeyCode::Up if plain => {
                self.select_queued_index(selected.saturating_sub(1));
                None
            }
            KeyCode::Down if plain => {
                self.select_queued_index((selected + 1).min(last));
                None
            }
            KeyCode::Enter if plain => self.edit_queued_at(selected),
            KeyCode::Delete if plain => self.delete_queued_at(selected),
            KeyCode::Char('x' | 'X') if control => self.delete_queued_at(selected),
            KeyCode::Char('u' | 'U') if control => self.clear_queue(),
            _ => return PanelKeyResult::NotHandled,
        };
        event.map_or(PanelKeyResult::Handled, PanelKeyResult::Emit)
    }
}

pub(super) fn split_queue_panel_area(session: &mut Session, area: Rect) -> (Rect, Option<Rect>) {
    split_docked_rows_area(session.core.queued_inputs.len(), 1, area)
}

pub(super) fn render_queue_panel(session: &mut Session, frame: &mut Frame<'_>, area: Rect) {
    let Some(selected) = session.selected_queued().filter(|_| !area.is_empty()) else {
        return;
    };
    let mouse = session.core.cta.is_enabled();
    let buttons = mouse && area.width >= BUTTONS_MIN_COLUMNS;
    let text_columns = usize::from(area.width - if buttons { BUTTON_COLUMNS } else { 0 });
    let base = session.core.styles.default_style();
    let highlight = session.core.styles.modal_list_highlight_style();
    let total = session.core.queued_inputs.len();
    let rows = session
        .core
        .queued_inputs
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let is_selected = index == selected;
            let steering = if entry.kind == QueueEntryKind::Steer {
                "steering · "
            } else {
                ""
            };
            let text =
                format!("{}[{}/{total}] {steering}{}", list_cursor(is_selected), index + 1, queue_entry_preview(entry));
            let text = vtcode_commons::preview::truncate_with_ellipsis(&text, text_columns, "…");
            let style = if is_selected { highlight } else { base };
            (InlineListRow::single(Line::styled(text, style), base), 1)
        })
        .collect();

    let mut hints = Vec::new();
    if let Some(key) = session.core.primary_binding_label(Action::ToggleQueuePanel) {
        hints.push((format!("{key} hide"), CtaCommand::Action(Action::ToggleQueuePanel)));
    }
    if mouse {
        hints.push(("clear all".to_string(), CtaCommand::ClearQueue));
    }
    let footer = if session.core.input_manager.content().is_empty() {
        KEY_HINTS
    } else {
        DRAFT_HINTS
    };
    let panel = DockedRows {
        title: "Queue".to_string(),
        status: queue_counts(&session.core.queued_inputs).join(" · "),
        hints,
        rows,
        selected: Some(selected),
        footer: Some(footer),
    };
    let (list_area, offset) = render_docked_rows(session, frame, area, panel);

    let button_style = session.core.styles.muted_text_style();
    let keys: Vec<u64> = session.core.queued_inputs.iter().skip(offset).map(queue_entry_key).collect();
    for (key, row) in keys.into_iter().zip(list_area.rows()) {
        let mut text = row;
        if buttons {
            text.width -= BUTTON_COLUMNS;
            let mut x = text.right() + 2;
            for (label, command) in [
                (EDIT_BUTTON, CtaCommand::EditQueued(key)),
                (DELETE_BUTTON, CtaCommand::DeleteQueued(key)),
            ] {
                let button = Rect::new(x, row.y, label.len() as u16, 1);
                frame.buffer_mut().set_string(x, row.y, label, button_style);
                session.core.cta.register(button, command);
                x = button.right() + 2;
            }
        }
        session.core.cta.register(text, CtaCommand::QueuedRow(key));
    }
}
