//! Goal row of the composer stack.

use super::composer_stack::{StackAction, StackRow, StackTone};
use super::cta::CtaCommand;
use super::*;
use crate::tui::core_tui::types::{GoalTrackerRow, GoalTrackerTone};

impl Session {
    /// Replace the tracked goal row; redraws only when it changed.
    pub(crate) fn set_goal_tracker(&mut self, row: Option<GoalTrackerRow>) {
        if self.goal_tracker != row {
            self.goal_tracker = row;
            self.mark_visual_dirty();
        }
    }

    pub(crate) fn goal_tracker(&self) -> Option<&GoalTrackerRow> {
        self.goal_tracker.as_ref()
    }

    pub(super) fn goal_stack_row(&self) -> Option<StackRow> {
        let row = self.goal_tracker.as_ref()?;
        let action = goal_action(row.tone);
        Some(StackRow {
            label: "Goal",
            tone: match row.tone {
                GoalTrackerTone::Active => StackTone::Active,
                GoalTrackerTone::Paused => StackTone::Warning,
                GoalTrackerTone::Blocked => StackTone::Error,
                GoalTrackerTone::Finished => StackTone::Muted,
            },
            live: false,
            status: row.status.clone(),
            progress: row.progress.clone(),
            detail: row.detail.clone(),
            command: CtaCommand::ToggleGoalPanel,
            actions: vec![StackAction {
                text: action.to_string(),
                command: CtaCommand::Goal(action),
                mouse_only: true,
            }],
        })
    }
}

/// The `/goal` step that the row offers next to the objective.
fn goal_action(tone: GoalTrackerTone) -> &'static str {
    match tone {
        GoalTrackerTone::Active => "pause",
        GoalTrackerTone::Paused | GoalTrackerTone::Blocked => "resume",
        GoalTrackerTone::Finished => "clear",
    }
}

#[cfg(test)]
mod tests;
