//! Live `/goal` tracker row for the CLI TUI.
//!
//! One owner task per session samples the shared [`GoalTracker`] once a
//! second and pushes a [`GoalTrackerRow`] to the TUI whenever its rendered
//! text changes. Sampling the tracker (instead of plumbing every mutation
//! site) keeps the row correct for slash commands, busy `/goal`, the model's
//! `update_goal`, turn settlement, and admission alike, and it keeps ticking
//! while a turn runs, when the idle interaction loop is not polling. Each tick
//! also observes the live session token total (as `get_goal` does), so the
//! token readout advances mid-turn instead of only at settlement.

use std::sync::atomic::{AtomicI64, Ordering};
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
pub(crate) fn spawn_goal_tracker_view(
    tracker: &Arc<Mutex<GoalTracker>>,
    token_total: Arc<AtomicI64>,
    handle: InlineHandle,
) {
    let tracker = Arc::downgrade(tracker);
    tokio::spawn(run_goal_tracker_view(tracker, token_total, handle, GOAL_TRACKER_TICK));
}

async fn run_goal_tracker_view(
    tracker: Weak<Mutex<GoalTracker>>,
    token_total: Arc<AtomicI64>,
    handle: InlineHandle,
    tick: Duration,
) {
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
        let Ok(mut guard) = tracker.try_lock() else {
            continue;
        };
        // Monotonic and charged only while Active: safe to observe here.
        guard.record_token_observation(token_total.load(Ordering::Relaxed));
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
    let mut progress = Vec::with_capacity(3);
    progress.extend(snapshot.continuation_label());
    progress.push(tokens_label(snapshot));
    progress.push(snapshot.elapsed_label());
    let detail = match (status.is_paused(), snapshot.pause_message.as_deref()) {
        (true, Some(note)) => format!("{note} ({RESUME_HINT})"),
        (true, None) => format!("{} ({RESUME_HINT})", snapshot.objective),
        (false, _) => snapshot.objective.clone(),
    };
    GoalTrackerRow { tone, status: label.to_string(), progress, detail }
}

/// `1.2M tok`, or `1.2M/5M tok` against a budget.
fn tokens_label(snapshot: &GoalSnapshot) -> String {
    let used = format_tokens_compact(snapshot.tokens_used);
    match snapshot.token_budget.filter(|budget| *budget > 0) {
        Some(budget) => format!("{used}/{} tok", format_tokens_compact(budget)),
        None => format!("{used} tok"),
    }
}

/// Compact token count (`12500` -> `12.5K`), following Codex's
/// `format_tokens_compact` (`codex-rs/tui/src/status/helpers.rs`).
fn format_tokens_compact(value: i64) -> String {
    let value = value.max(0);
    if value < 1000 {
        return value.to_string();
    }
    #[allow(
        clippy::cast_precision_loss,
        reason = "Display-only scaling; token counters fit comfortably in f64 precision."
    )]
    let scaled = value as f64;
    let (divisor, suffix) = if value >= 1_000_000_000 {
        (1_000_000_000.0, "B")
    } else if value >= 1_000_000 {
        (1_000_000.0, "M")
    } else {
        (1_000.0, "K")
    };
    let scaled = scaled / divisor;
    if scaled >= 100.0 {
        format!("{scaled:.0}{suffix}")
    } else {
        format!("{scaled:.1}{suffix}")
    }
}

#[cfg(test)]
mod tests;
