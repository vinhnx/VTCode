//! Live task-tracker row shown above the input while a checklist exists.

/// Lifecycle tone of the tracked checklist; picks the status color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskTrackerTone {
    /// Items are still being worked through.
    Active,
    /// Every item is done.
    Complete,
    /// At least one item cannot proceed without external input.
    Blocked,
}

/// Display-only snapshot of the latest task checklist.
///
/// The runloop owns tracker state and pushes a fresh row on every
/// `TrackerUpdated` event; `None` hides the row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskTrackerRow {
    pub tone: TaskTrackerTone,
    /// Status word, e.g. `2/5 done`.
    pub status: String,
    /// Progress segments in priority order, e.g. the current item.
    pub progress: Vec<String>,
    /// Checklist title. Truncated to fit first.
    pub detail: String,
}
