//! Routes clicks on the core CTA registry to app actions, and registers the
//! clickable transcript rows.

use super::*;
use crate::tui::core_tui::runner::TuiSessionDriver;
use crate::tui::core_tui::session::MouseDragTarget;
use crate::tui::core_tui::session::action::Action;
use crate::tui::core_tui::session::cta::{CtaActivation, CtaCommand};
use crate::tui::core_tui::types::EventCallbackRef;
use crate::tui::core_tui::types::InlineMessageKind;
use ratatui::crossterm::event::KeyModifiers;

impl Session {
    /// Whether a click came too soon after a prompt appeared to be an answer
    /// to it. The first choice is preselected, so without this a click meant
    /// for the transcript could approve a command.
    pub(super) fn ignores_early_answer(&self) -> bool {
        (self.core.overlay_awaits_answer() || self.diff_preview_state().is_some()) && self.core.cta.prompt_is_settling()
    }

    /// Handle a left press on a clickable region. Returns whether it was one.
    pub(super) fn handle_cta_press(
        &mut self,
        mouse: MouseEvent,
        events: &UnboundedSender<InlineEvent>,
        callback: Option<EventCallbackRef<'_, InlineEvent>>,
    ) -> bool {
        self.core.cta.cancel_press();
        let (column, row) = (mouse.column, mouse.row);
        let Some(command) = self.core.cta.command_at(column, row) else {
            return false;
        };
        // A link inside a clickable row keeps its own click.
        if matches!(command, CtaCommand::OpenReview(_)) && self.core.is_transcript_link_at(column, row) {
            return false;
        }
        if matches!(command, CtaCommand::Key(..)) && self.ignores_early_answer() {
            return true;
        }
        match command.activation() {
            CtaActivation::Unowned => return false,
            CtaActivation::Press => self.run_cta(command, mouse, events, callback),
            CtaActivation::Release => {
                self.core.clear_mouse_selection();
                self.core.mouse_drag_target = MouseDragTarget::None;
                self.core.cta.press(command, column, row);
                if matches!(command, CtaCommand::OpenReview(_)) {
                    // Dragging across the row still selects its text.
                    self.core.mouse_drag_target = MouseDragTarget::Transcript;
                    self.core.mouse_selection.start_selection(column, row);
                }
            }
        }
        true
    }

    /// Run the command pressed earlier if the pointer is still on it.
    pub(super) fn handle_cta_release(
        &mut self,
        mouse: MouseEvent,
        events: &UnboundedSender<InlineEvent>,
        callback: Option<EventCallbackRef<'_, InlineEvent>>,
    ) -> bool {
        let Some(command) = self.core.cta.take_released(mouse.column, mouse.row) else {
            return false;
        };
        self.run_cta(command, mouse, events, callback);
        true
    }

    fn run_cta(
        &mut self,
        command: CtaCommand,
        mouse: MouseEvent,
        events: &UnboundedSender<InlineEvent>,
        callback: Option<EventCallbackRef<'_, InlineEvent>>,
    ) {
        self.core.clear_mouse_selection();
        self.core.mouse_drag_target = MouseDragTarget::None;
        // The callback backgrounds a command while a turn holds the run loop.
        if let Some(event) = self.cta_event(command, mouse) {
            events::emit_inline_event(&event, events, callback);
        }
        self.mark_dirty();
    }

    fn cta_event(&mut self, command: CtaCommand, mouse: MouseEvent) -> Option<InlineEvent> {
        // A command chosen from the help table replaces the table.
        if !matches!(command, CtaCommand::Key(..)) && self.modal_state().is_some_and(|modal| modal.is_help_modal) {
            self.close_overlay();
        }
        match command {
            CtaCommand::Action(action) => events::dispatch_action(self, action),
            CtaCommand::Key(code, modifiers) => {
                // The background panel shares the keyboard with the composer. A
                // click inside it means its own keys, not the draft's.
                let position = Position::new(mouse.column, mouse.row);
                if self.local_agents_visible()
                    && self.local_agents_state.panel_area().is_some_and(|area| area.contains(position))
                {
                    self.set_local_agents_focus(true);
                    if self.local_agents_state.asks_before_stop(code, modifiers) {
                        return None;
                    }
                }
                events::process_key(self, KeyEvent::new(code, modifiers))
            }
            CtaCommand::BackgroundOrDrawer if self.core.has_active_foreground_pty() => {
                events::dispatch_action(self, Action::BackgroundOperation)
            }
            CtaCommand::BackgroundOrDrawer | CtaCommand::ToggleLocalAgents => {
                if self.local_agents_visible() {
                    return self.close_local_agents_drawer(true);
                }
                self.ensure_inline_lists_visible_for_trigger();
                self.open_local_agents_drawer(false);
                None
            }
            CtaCommand::OpenReview(id) => {
                let width = self.core.transcript_width.max(1);
                let height = self.core.transcript_rows.max(1);
                self.open_tool_output_viewer(width, height, Some(id));
                None
            }
            CtaCommand::LocalAgentRow(index) => {
                let asked = self.local_agents_state.stop_question().is_some();
                self.local_agents_state.withdraw_stop_question();
                let is_open_next =
                    !asked && self.local_agents_focused() && self.local_agents_state.selected() == Some(index);
                self.set_local_agents_focus(true);
                self.local_agents_state.select_index(index);
                if self.background_viewer_visible() {
                    return self.follow_selected_background_row();
                }
                is_open_next.then(|| self.open_selected_background_row()).flatten()
            }
            CtaCommand::StopLocalAgent(index) => {
                self.set_local_agents_focus(true);
                self.local_agents_state.select_index(index);
                let asks = self.local_agents_state.ask_to_stop();
                let follow = self
                    .background_viewer_visible()
                    .then(|| self.follow_selected_background_row())
                    .flatten();
                if asks || follow.is_some() {
                    return follow;
                }
                events::process_key(self, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL))
            }
            CtaCommand::ToggleGoalPanel => {
                self.toggle_goal_panel();
                None
            }
            CtaCommand::Goal(argument) => {
                let command = format!("/goal {argument}").into();
                // Only the live channel is read while a turn runs.
                Some(if TuiSessionDriver::is_running_activity(self) {
                    InlineEvent::GoalCommand(command)
                } else {
                    InlineEvent::Submit(command)
                })
            }
            CtaCommand::ExpandRow(_) => None,
        }
    }

    /// Register the transcript rows that open or expand something.
    pub(super) fn register_transcript_ctas(&mut self) {
        let width = self.core.transcript_width;
        let Some(area) = self.core.transcript_area().filter(|area| !area.is_empty() && width > 0) else {
            return;
        };
        let top = self.core.transcript_view_top;
        let reviews_enabled = self.core.transcript_review_hints_visible();
        for visible in self.core.visible_message_rows(width, top..top + usize::from(area.height)) {
            let (index, row) = (visible.index, visible.row);
            let command = if let Some(id) = reviews_enabled.then(|| self.review_anchor_for_line(index)).flatten() {
                CtaCommand::OpenReview(id)
            } else if self
                .core
                .lines
                .get(index)
                .is_some_and(|line| line.kind == InlineMessageKind::Policy)
            {
                // Only the header of a block highlights; the open body is
                // reading matter, not one long button.
                if !visible.leads {
                    continue;
                }
                CtaCommand::ExpandRow(index)
            } else if self.core.row_expands(width, index, row) || self.has_diff_review_at_line(index) {
                CtaCommand::ExpandRow(index)
            } else {
                continue;
            };
            let screen_row = area.y + (row - top) as u16;
            self.core.cta.register(Rect::new(area.x, screen_row, area.width, 1), command);
        }

        let queue_rows = self.core.queue_overlay_rows(width, area.height);
        if queue_rows > 0 {
            let overlay = Rect::new(area.x, area.bottom() - queue_rows, area.width, queue_rows);
            self.core.cta.occlude(overlay);
            let hint = crate::tui::core_tui::session::terminal_capabilities::queued_input_edit_hint();
            let hint_row = Rect::new(area.x, area.bottom() - 1, area.width, 1);
            self.core
                .cta
                .register_text(hint_row, hint, hint, CtaCommand::Action(Action::EditQueue));
        }
    }

    /// The capture that a click on this transcript line opens.
    fn review_anchor_for_line(&self, line_index: usize) -> Option<ToolOutputId> {
        if let Some(metadata) = self.compact_activity_for_line(line_index) {
            return metadata.review_anchor;
        }
        let names_capture = |block: &&ToolOutputBlock| {
            block.anchor_line == Some(line_index)
                || (block.recorded_at_line == Some(line_index) && self.line_offers_expansion(line_index))
        };
        self.tool_output_blocks.iter().rev().find(names_capture).map(|block| block.id)
    }

    pub(super) fn line_offers_expansion(&self, line_index: usize) -> bool {
        self.core
            .lines
            .get(line_index)
            .is_some_and(|line| line.segments.iter().any(|segment| segment.text.contains("click to expand")))
    }
}
