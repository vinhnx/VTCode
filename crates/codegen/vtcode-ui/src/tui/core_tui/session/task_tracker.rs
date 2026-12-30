//! Task list row of the composer stack.

use super::action::Action;
use super::composer_stack::{StackAction, StackRow, StackTone};
use super::cta::CtaCommand;
use super::*;
use crate::tui::core_tui::types::{TaskTrackerRow, TaskTrackerTone};

impl Session {
    /// Replace the tracked task row; redraws only when it changed.
    pub(crate) fn set_task_tracker(&mut self, row: Option<TaskTrackerRow>) {
        if self.task_tracker != row {
            let progress = row
                .as_ref()
                .map(|row| row.status.split_whitespace().next().unwrap_or(&row.status).to_string());
            self.set_task_panel_progress_label(progress);
            self.task_tracker = row;
            self.mark_visual_dirty();
        }
    }

    pub(super) fn task_stack_row(&self) -> Option<StackRow> {
        let row = self.task_tracker.as_ref()?;
        Some(StackRow {
            label: "Tasks",
            tone: match row.tone {
                TaskTrackerTone::Active => StackTone::Active,
                TaskTrackerTone::Complete => StackTone::Done,
                TaskTrackerTone::Blocked => StackTone::Error,
            },
            live: false,
            status: row.status.clone(),
            progress: row.progress.clone(),
            detail: row.detail.clone(),
            command: CtaCommand::Action(Action::ToggleTaskPanel),
            actions: self.toggle_key_action(Action::ToggleTaskPanel).into_iter().collect(),
        })
    }

    /// The key that opens a row's panel, when one is bound.
    pub(super) fn toggle_key_action(&self, action: Action) -> Option<StackAction> {
        self.primary_binding_label(action).map(|key| StackAction {
            text: key.to_string(),
            command: CtaCommand::Action(action),
            mouse_only: false,
        })
    }
}

#[cfg(test)]
mod tests;
