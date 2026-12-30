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
//! and both counters are in the goal panel, which `/goal` or a click opens.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::sync::Mutex;
use vtcode_core::exec::events::goal::GoalSnapshot;
use vtcode_memory::{GoalStatus, GoalTracker};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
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

/// Show the outcome of a `/goal` command in the TUI, where the row and the
/// goal panel already carry the status, and return the lines left to print.
/// Other renderers get the status lines after the outcome.
pub(crate) fn present_goal_status(
    tracker: &GoalTracker,
    toggles_panel: bool,
    mut lines: Vec<(MessageStyle, String)>,
    status: Vec<(MessageStyle, String)>,
    renderer: &AnsiRenderer,
    handle: &InlineHandle,
) -> Vec<(MessageStyle, String)> {
    let row = goal_tracker_row(tracker).filter(|_| renderer.supports_inline_ui());
    if row.is_none() {
        lines.extend(status);
        return lines;
    }
    if toggles_panel {
        // The view task may not have sent a goal this new yet.
        handle.set_goal_tracker(row);
        handle.toggle_goal_panel();
    }
    lines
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
        guard.record_token_observation(token_total.load(Ordering::Relaxed));
        let row = goal_tracker_row(&guard);
        drop(guard);
        if shown.as_ref() != Some(&row) {
            handle.set_goal_tracker(row.clone());
            shown = Some(row);
        }
    }
}

/// The row for the tracker's current goal; `None` without a goal, with a blank
/// objective, or once the goal is achieved. An achieved goal leaves the composer
/// by itself; the tracker, the event log, and the transcript keep it.
#[must_use]
pub(crate) fn goal_tracker_row(tracker: &GoalTracker) -> Option<GoalTrackerRow> {
    let status = tracker.status()?;
    let snapshot = tracker
        .goal_snapshot()
        .filter(|snapshot| !snapshot.objective.trim().is_empty())?;
    row_for(status, &snapshot)
}

/// Tokens and automatic turns spent on the goal.
fn usage_label(snapshot: &GoalSnapshot) -> String {
    let mut usage = snapshot.tokens_label();
    if let Some(turns) = snapshot.continuation_label() {
        usage.push_str(&format!(" · automatic {turns}"));
    }
    usage
}

/// The goal as text, for surfaces without a live row; `None` without a goal.
pub(crate) fn goal_status_lines(tracker: &GoalTracker) -> Option<Vec<(MessageStyle, String)>> {
    let status = tracker.status()?;
    let snapshot = tracker.goal_snapshot()?;
    let checkmark = if status == GoalStatus::Complete { "✓ " } else { "" };
    let mut lines = vec![
        format!("Goal {checkmark}[{}]: {}", status.display_name(), snapshot.objective),
        format!("Elapsed {} · {}", snapshot.elapsed_label(), usage_label(&snapshot)),
    ];
    lines.extend(snapshot.pause_message.as_ref().map(|message| format!("Note: {message}")));
    Some(lines.into_iter().map(|line| (MessageStyle::Info, line)).collect())
}

fn row_for(status: GoalStatus, snapshot: &GoalSnapshot) -> Option<GoalTrackerRow> {
    let (label, tone) = match status {
        GoalStatus::Active => ("Pursuing", GoalTrackerTone::Active),
        GoalStatus::UserPaused => ("Paused", GoalTrackerTone::Paused),
        GoalStatus::NoProgressPaused => ("Stalled", GoalTrackerTone::Paused),
        GoalStatus::Blocked => ("Blocked", GoalTrackerTone::Blocked),
        GoalStatus::BudgetLimited => ("Budget limited", GoalTrackerTone::Finished),
        GoalStatus::Complete => return None,
    };
    let progress = vec![snapshot.elapsed_label()];
    let detail = match (status.is_paused(), snapshot.pause_message.as_deref()) {
        (true, Some(note)) => format!("{note} ({RESUME_HINT})"),
        (true, None) => format!("{} ({RESUME_HINT})", snapshot.objective),
        (false, _) => snapshot.objective.clone(),
    };
    // The objective comes last: it may be long, and the panel cuts the end.
    let panel = std::iter::once(usage_label(snapshot))
        .chain(snapshot.pause_message.as_ref().map(|note| format!("Note: {note}")))
        .chain(snapshot.objective.lines().map(str::to_string))
        .collect();
    Some(GoalTrackerRow {
        tone,
        status: label.to_string(),
        progress,
        detail,
        panel,
    })
}

#[cfg(test)]
mod tests;
