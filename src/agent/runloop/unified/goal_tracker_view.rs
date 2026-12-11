//! Live `/goal` tracker row for the CLI TUI.
//!
//! One owner task per session samples the shared [`GoalTracker`] once a
//! second and pushes a [`GoalTrackerRow`] to the TUI whenever its rendered
//! text changes. Sampling the tracker (instead of plumbing every mutation
//! site) keeps the row correct for slash commands, busy `/goal`, the model's
//! `update_goal`, turn settlement, and admission alike, and it keeps ticking
//! while a turn runs, when the idle interaction loop is not polling.
//!
//! The row shows only status, elapsed time, and the objective. Automatic-turn
//! and token counters are deliberately omitted: the turn count charges only
//! machine-queued follow-ups, so it sits at `0/N` for an entire long user turn,
//! and both counters remain available on demand via `/goal` instead.

use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::sync::Mutex;
use vtcode_core::exec::events::goal::GoalSnapshot;
use vtcode_memory::{GoalStatus, GoalTracker};
use vtcode_ui::tui::app::{GoalTrackerRow, GoalTrackerTone, InlineHandle};

/// How often the row is re-sampled; the elapsed label has 1s granularity.
const GOAL_TRACKER_TICK: Duration = Duration::from_secs(1);
const RESUME_HINT: &str = "/goal resume";

/// Start the session's tracker-row task. It ends by itself once the session
/// drops the tracker or the TUI closes, so no handle needs to be kept.
pub(crate) fn spawn_goal_tracker_view(tracker: &Arc<Mutex<GoalTracker>>, handle: InlineHandle) {
    let tracker = Arc::downgrade(tracker);
    tokio::spawn(run_goal_tracker_view(tracker, handle, GOAL_TRACKER_TICK));
}

async fn run_goal_tracker_view(tracker: Weak<Mutex<GoalTracker>>, handle: InlineHandle, tick: Duration) {
    let mut interval = tokio::time::interval(tick);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut shown: Option<Option<GoalTrackerRow>> = None;
    loop {
        interval.tick().await;
        if handle.is_closed() {
            return;
        }
        let Some(tracker) = tracker.upgrade() else {
            return;
        };
        // A busy tracker is mid-mutation; the next tick shows the result.
        let Ok(guard) = tracker.try_lock() else {
            continue;
        };
        let row = goal_tracker_row(&guard);
        drop(guard);
        if shown.as_ref() != Some(&row) {
            handle.set_goal_tracker(row.clone());
            shown = Some(row);
        }
    }
}

/// The row for the tracker's current goal; `None` without a goal or with a
/// blank objective.
#[must_use]
pub(crate) fn goal_tracker_row(tracker: &GoalTracker) -> Option<GoalTrackerRow> {
    let status = tracker.status()?;
    let snapshot = tracker
        .goal_snapshot()
        .filter(|snapshot| !snapshot.objective.trim().is_empty())?;
    Some(row_for(status, &snapshot))
}

fn row_for(status: GoalStatus, snapshot: &GoalSnapshot) -> GoalTrackerRow {
    let (label, tone) = match status {
        GoalStatus::Active => ("Pursuing", GoalTrackerTone::Active),
        GoalStatus::UserPaused => ("Paused", GoalTrackerTone::Paused),
        GoalStatus::NoProgressPaused => ("Stalled", GoalTrackerTone::Paused),
        GoalStatus::Blocked => ("Blocked", GoalTrackerTone::Blocked),
        GoalStatus::BudgetLimited => ("Budget limited", GoalTrackerTone::Finished),
        GoalStatus::Complete => ("Achieved", GoalTrackerTone::Finished),
    };
    let progress = vec![snapshot.elapsed_label()];
    let detail = match (status.is_paused(), snapshot.pause_message.as_deref()) {
        (true, Some(note)) => format!("{note} ({RESUME_HINT})"),
        (true, None) => format!("{} ({RESUME_HINT})", snapshot.objective),
        (false, _) => snapshot.objective.clone(),
    };
    GoalTrackerRow { tone, status: label.to_string(), progress, detail }
}

#[cfg(test)]
mod tests;
