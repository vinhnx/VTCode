//! Activity tab state: the service's agent list for the selected session, how
//! long each entry has run, and what the user has expanded.

use super::*;
use crate::desktop::activity_tasks::ActivityTasks;
use crate::desktop::transcript::RunClock;
use vtcode_desktop_protocol::{SubagentSummary, SubagentsChanged};

/// Inputs of the memoized projection.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ActivityKey {
    pub(super) transcript: u64,
    pub(super) restored: u64,
    pub(super) entries: u64,
}

/// Retained per-view state owned by `DesktopView` as `activity`.
#[derive(Default)]
pub(super) struct ActivityPaneState {
    entries: Vec<SubagentSummary>,
    entries_revision: u64,
    /// Run clocks by entry id. Entries already live in a session's first list
    /// started before this window could see them, so they have none.
    clocks: HashMap<String, RunClock>,
    received: bool,
    /// Tasks whose details are open, by `TaskRow::key`.
    pub(super) expanded: HashSet<String>,
    pub(super) finished_collapsed: bool,
    pub(super) scroll: ScrollHandle,
    pub(super) projection: RefCell<Option<(ActivityKey, Rc<ActivityTasks>)>>,
    /// Redraws live durations; runs only while they are on screen.
    pub(super) tick: Option<Task<()>>,
}

impl ActivityPaneState {
    pub(super) fn entries(&self) -> &[SubagentSummary] {
        &self.entries
    }

    pub(super) fn entries_revision(&self) -> u64 {
        self.entries_revision
    }

    pub(super) fn entry(&self, id: &str) -> Option<&SubagentSummary> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    pub(super) fn entry_elapsed(&self, id: &str) -> Option<Duration> {
        let live = self.entry(id)?.state.is_live();
        self.clocks.get(id)?.elapsed(live)
    }

    /// Replace the list. Returns whether anything changed.
    pub(super) fn apply(&mut self, changed: SubagentsChanged) -> bool {
        let first = !std::mem::replace(&mut self.received, true);
        if self.entries == changed.entries {
            return false;
        }
        self.clocks.retain(|id, _| changed.entries.iter().any(|entry| &entry.id == id));
        for entry in &changed.entries {
            let live = entry.state.is_live();
            let known = self.entries.iter().any(|existing| existing.id == entry.id);
            if let Some(clock) = self.clocks.get_mut(&entry.id) {
                *clock = clock.observe(live);
            } else if live && !known && !first {
                let _previous = self.clocks.insert(entry.id.clone(), RunClock::start());
            }
        }
        self.entries = changed.entries;
        self.entries_revision = self.entries_revision.wrapping_add(1);
        true
    }

    /// Forget the session's work, keeping how the user arranged the tab.
    pub(super) fn clear_session(&mut self) {
        self.entries.clear();
        self.entries_revision = self.entries_revision.wrapping_add(1);
        self.clocks.clear();
        self.received = false;
        self.expanded.clear();
        self.tick = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
    }
}
