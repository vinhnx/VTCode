//! Live task-tracker row for the CLI TUI.
//!
//! The `task_tracker` tool already publishes a typed
//! [`TrackerSnapshot`](vtcode_core::exec::events::tracker::TrackerSnapshot)
//! after every mutation; the harness emitter forwards it here and this
//! module renders the pinned row the same way the goal row does. Keeping the
//! conversion in one place means the row text, tones, and hide rules stay in
//! lockstep with the desktop Tasks panel, which consumes the same snapshot.

use vtcode_core::exec::events::tracker::{TrackerItemStatus, TrackerSnapshot};
use vtcode_ui::tui::app::{TaskTrackerRow, TaskTrackerTone};

/// Render one snapshot as the pinned CLI row. `None` hides the row: an empty
/// checklist has no progress to pin.
pub(crate) fn task_tracker_row(snapshot: &TrackerSnapshot) -> Option<TaskTrackerRow> {
    if snapshot.total == 0 {
        return None;
    }
    let mut in_progress = 0usize;
    let mut blocked = 0usize;
    let mut current: Option<&str> = None;
    for item in &snapshot.items {
        match item.status {
            TrackerItemStatus::InProgress => {
                in_progress += 1;
                current = current.or(Some(item.description.as_str()));
            }
            TrackerItemStatus::Blocked => blocked += 1,
            _ => {}
        }
    }
    let complete = snapshot.completed >= snapshot.total;
    let tone = if complete {
        TaskTrackerTone::Complete
    } else if blocked > 0 {
        TaskTrackerTone::Blocked
    } else {
        TaskTrackerTone::Active
    };
    let mut progress = Vec::new();
    if in_progress > 0 {
        progress.push(format!("{in_progress} in progress"));
    }
    if blocked > 0 {
        progress.push(format!("{blocked} blocked"));
    }
    let detail = current.unwrap_or(&snapshot.title).trim().to_string();
    Some(TaskTrackerRow {
        tone,
        status: format!("{}/{} done", snapshot.completed, snapshot.total),
        progress,
        detail,
    })
}

#[cfg(test)]
mod tests {
    use vtcode_core::exec::events::tracker::TrackerItemState;

    use super::*;

    fn item(description: &str, status: TrackerItemStatus) -> TrackerItemState {
        TrackerItemState {
            index_path: "1".into(),
            description: description.into(),
            status,
        }
    }

    fn snapshot(items: Vec<TrackerItemState>, completed: usize, total: usize) -> TrackerSnapshot {
        TrackerSnapshot {
            title: "Release checklist".into(),
            completed,
            total,
            items,
        }
    }

    #[test]
    fn empty_checklist_hides_the_row() {
        assert!(task_tracker_row(&snapshot(vec![], 0, 0)).is_none());
    }

    #[test]
    fn active_checklist_reports_counts_and_current_item() {
        let row = task_tracker_row(&snapshot(vec![item("Write tests", TrackerItemStatus::InProgress)], 2, 5)).unwrap();
        assert_eq!(row.tone, TaskTrackerTone::Active);
        assert_eq!(row.status, "2/5 done");
        assert_eq!(row.progress, vec!["1 in progress"]);
        assert_eq!(row.detail, "Write tests");
    }

    #[test]
    fn finished_checklist_is_complete() {
        let row = task_tracker_row(&snapshot(vec![], 5, 5)).unwrap();
        assert_eq!(row.tone, TaskTrackerTone::Complete);
        assert_eq!(row.status, "5/5 done");
        assert!(row.progress.is_empty());
        assert_eq!(row.detail, "Release checklist");
    }

    #[test]
    fn blocked_items_take_precedence_over_active() {
        let row = task_tracker_row(&snapshot(vec![item("Wait on API", TrackerItemStatus::Blocked)], 1, 4)).unwrap();
        assert_eq!(row.tone, TaskTrackerTone::Blocked);
        assert_eq!(row.progress, vec!["1 blocked"]);
    }
}
