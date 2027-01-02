//! Checklist counts and `create` classification shared by both tracker modes.

use serde_json::{Value, json};

use super::TaskTrackingStatus;

/// What a `create` call does against the currently persisted checklist.
/// Shared by both tracker modes so a redundant create never resets progress
/// and a real replacement is always reported as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateOutcome {
    /// Keep the existing checklist untouched and report `unchanged`.
    Unchanged(&'static str),
    /// Overwrite a non-empty checklist that had `previous_items` items.
    Replaced { previous_items: usize },
    /// No prior checklist, or an empty one.
    Created,
}

impl CreateOutcome {
    /// `existing_items` is `None` when nothing is persisted. `same_shape`
    /// means the title and item descriptions (and nesting, where the mode has
    /// it) match; `exactly_equal` additionally matches statuses and metadata.
    /// A same-shape create that carries no statuses or metadata is a restart
    /// of the same plan, so it preserves the progress already recorded.
    pub(crate) fn classify(
        existing_items: Option<usize>,
        same_shape: bool,
        exactly_equal: bool,
        requested_sets_progress: bool,
    ) -> Self {
        let Some(previous_items) = existing_items else {
            return Self::Created;
        };
        if same_shape && !requested_sets_progress {
            Self::Unchanged("Checklist already active; preserved current progress.")
        } else if exactly_equal {
            Self::Unchanged("Requested checklist already matches current tracker state.")
        } else if previous_items > 0 {
            Self::Replaced { previous_items }
        } else {
            Self::Created
        }
    }

    /// Reported when a repeat create keeps the active checklist and its
    /// progress but carries different notes, which are written through so a
    /// create never silently drops them.
    pub(crate) const NOTES_UPDATED_MESSAGE: &'static str =
        "Checklist already active; preserved current progress and updated notes.";

    /// Notes to write for an `Unchanged` create: `Some` only when the request
    /// supplied notes that differ from the persisted ones.
    pub(crate) fn notes_to_update(
        requested: Option<&str>,
        normalized: &Option<String>,
        existing: &Option<String>,
    ) -> Option<Option<String>> {
        requested?;
        (normalized != existing).then(|| normalized.clone())
    }

    pub(crate) fn replaced_message(previous_items: usize) -> String {
        format!("Previous checklist replaced with new structure (was {previous_items} items).")
    }
}

#[derive(Default)]
pub struct TaskCounts {
    pub(crate) total: usize,
    pub(crate) completed: usize,
    pub(crate) in_progress: usize,
    pub(crate) pending: usize,
    pub(crate) blocked: usize,
}

impl TaskCounts {
    pub(crate) fn add(&mut self, status: &TaskTrackingStatus) {
        self.total += 1;
        match status {
            TaskTrackingStatus::Pending => self.pending += 1,
            TaskTrackingStatus::InProgress => self.in_progress += 1,
            TaskTrackingStatus::Completed => self.completed += 1,
            TaskTrackingStatus::Blocked => self.blocked += 1,
        }
    }

    pub(crate) fn progress_percent(&self) -> usize {
        if self.total > 0 {
            #[allow(
                clippy::cast_sign_loss,
                clippy::let_and_return,
                reason = "Intentional compatibility, platform, or test-only suppression."
            )]
            let progress = ((self.completed as f64 / self.total as f64 * 100.0).round()).max(0.0) as usize;
            progress
        } else {
            0
        }
    }

    /// The `checklist` object both tracker tools return. Callers supply their
    /// own `items` projection (flat `index` vs hierarchical `index_path` and
    /// `level`); every other key is owned here so the two shapes cannot drift.
    pub(crate) fn checklist_summary(&self, title: &str, items: Vec<Value>, notes: Option<&str>) -> Value {
        json!({
            "title": title,
            "total": self.total,
            "completed": self.completed,
            "in_progress": self.in_progress,
            "pending": self.pending,
            "blocked": self.blocked,
            "progress_percent": self.progress_percent(),
            "items": items,
            "notes": notes,
        })
    }
}

/// Message reported when a single `update` changes one item's status, shared
/// by both tracker modes (`item` is a flat index or a planning index path).
pub fn status_change_message(item: impl std::fmt::Display, old_status: &str, new_status: &str) -> String {
    if old_status == new_status {
        return format!("Item {item} updated; status stays {new_status}");
    }
    format!("Item {item} status changed: {old_status} -> {new_status}")
}
