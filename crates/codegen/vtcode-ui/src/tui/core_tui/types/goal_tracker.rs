//! Live `/goal` tracker row shown above the input while a goal exists.

/// Lifecycle tone of the tracked goal; picks the status color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalTrackerTone {
    /// Automatic turns are driving the goal.
    Active,
    /// Paused by the user, a stopped turn, a stall, or a spent allowance.
    Paused,
    /// Waiting on a human, an external system, or a user decision.
    Blocked,
    /// Budget-limited: no further automatic turns, goal not achieved.
    Finished,
}

/// Display-only snapshot of the active goal.
///
/// The runloop owns goal state and pushes a fresh row whenever its rendered
/// text changes, including while a turn is running; `None` hides the row. An
/// achieved goal has no row: it leaves the stack and stays in the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalTrackerRow {
    pub tone: GoalTrackerTone,
    /// Status word, e.g. `Pursuing`, `Paused`, `Blocked`, `Achieved`.
    pub status: String,
    /// Progress segments in priority order, e.g. `17m 11s`.
    pub progress: Vec<String>,
    /// Objective, or the pause note while paused. Truncated to fit first.
    pub detail: String,
    /// Body lines of the goal panel that a click on the row opens.
    pub panel: Vec<String>,
}
