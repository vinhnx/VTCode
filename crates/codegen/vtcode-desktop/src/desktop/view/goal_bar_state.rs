//! Composer goal bar state: the latest goal snapshot and its arrival time, the 1s tick task, expansion, and the last notified state.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `goal_bar`; field
/// doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct GoalBarState {
    /// Latest `goal.updated` snapshot. Feeds the composer goal bar; reset on
    /// session switch and disconnect so another conversation cannot inherit it.
    pub(super) goal_snapshot: Option<vtcode_exec_events::goal::GoalSnapshot>,
    /// When the current snapshot arrived, so the bar ticks live past it while
    /// Active. Always set/cleared together with `goal_snapshot`.
    pub(super) goal_snapshot_at: Option<Instant>,
    /// The running service reported the goal. A goal from the archive can be left
    /// over from a service that crashed.
    pub(super) goal_live: bool,
    /// Retained 1s goal-timer loop. Dropping a GPUI `Task` cancels it, so a
    /// missing retention would freeze the bar exactly like the snapshots do.
    pub(super) goal_tick_task: Option<Task<()>>,
    /// Whether the goal bar shows the full objective instead of truncating it.
    pub(super) goal_expanded: bool,
    /// Last goal state surfaced as a transcript notice; dedupes repeated snapshots.
    pub(super) goal_notified: Option<vtcode_exec_events::goal::GoalState>,
}
