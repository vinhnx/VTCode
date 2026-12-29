//! Activity tab state: the service's agent list for the selected session, how
//! long each entry has run, and what the user has expanded.

use super::agent_view_state::AgentView;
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
    /// Run clocks by entry id. An entry without a reported start that is
    /// already live in a session's first list has none.
    clocks: HashMap<String, RunClock>,
    received: bool,
    /// Tasks whose details are open, by `TaskRow::key`.
    pub(super) expanded: HashSet<String>,
    pub(super) finished_collapsed: bool,
    /// Finished tasks taken off the list, by `TaskRow::key`.
    cleared: HashSet<String>,
    /// Tasks asked to stop, by the id of `TaskRow::stop_target`.
    pub(super) stopping: HashSet<String>,
    /// Why the last stop did not happen.
    pub(super) notice: Option<String>,
    /// "Run in background" is waiting for its answer.
    pub(super) background_pending: bool,
    /// The agent shown instead of the list.
    pub(super) agent: Option<AgentView>,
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
            } else if live && let Some(started) = entry.started_at_ms {
                let _previous = self.clocks.insert(entry.id.clone(), RunClock::running_for(age_since(started)));
            } else if live && !known && !first {
                let _previous = self.clocks.insert(entry.id.clone(), RunClock::start());
            }
        }
        let before = std::mem::replace(&mut self.entries, changed.entries);
        let live = |id: &str| self.entries.iter().any(|entry| entry.id == id && entry.state.is_live());
        // A foreground command is on no list; its transcript row says when it
        // ended.
        self.stopping
            .retain(|id| live(id) || !before.iter().any(|entry| &entry.id == id));
        // An agent that takes a follow-up runs again, and ends again.
        self.cleared.retain(|key| !key.strip_prefix("service-").is_some_and(live));
        self.entries_revision = self.entries_revision.wrapping_add(1);
        true
    }

    pub(super) fn cleared(&self) -> &HashSet<String> {
        &self.cleared
    }

    pub(super) fn clear_finished(&mut self, keys: impl Iterator<Item = String>) {
        self.cleared.extend(keys);
        self.entries_revision = self.entries_revision.wrapping_add(1);
    }

    /// Forget the session's work, keeping how the user arranged the tab.
    pub(super) fn clear_session(&mut self) {
        self.entries.clear();
        self.entries_revision = self.entries_revision.wrapping_add(1);
        self.clocks.clear();
        self.received = false;
        self.expanded.clear();
        self.cleared.clear();
        self.stopping.clear();
        self.notice = None;
        self.background_pending = false;
        self.agent = None;
        self.tick = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
    }
}

/// Time since a service timestamp; zero when the clocks disagree.
fn age_since(unix_ms: i64) -> Duration {
    let started = Duration::from_millis(u64::try_from(unix_ms).unwrap_or_default());
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .checked_sub(started)
        .unwrap_or_default()
}
