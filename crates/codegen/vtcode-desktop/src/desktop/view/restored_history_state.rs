//! Restored history state: archived activity rows loaded with a session,
//! their poll redirects, the restored thread-event timeline, and the flags
//! marking truncated review or activity history.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `restored_history`; field
/// doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct RestoredHistoryState {
    /// Restored history rows; mutate only through the `*_restored_activity`
    /// helpers so poll redirects stay in sync.
    pub(super) restored_activity: Vec<TranscriptItem>,
    /// Cache key for projections of `restored_activity`: changes with every
    /// row added, removed, or settled.
    pub(super) restored_activity_revision: u64,
    /// Absorbed restored poll call ids → surviving restored row id. Restored
    /// counterpart of `Transcript::coalesced_call_rows`; cleared with the
    /// restored list. Restored and live id spaces never share entries.
    pub(super) restored_poll_redirects: HashMap<String, String>,
    /// The loaded session dropped part of its review history; archived turn
    /// file restores are marked partial.
    pub(super) restored_review_history_incomplete: bool,
    /// The loaded session dropped part of its activity history; the output
    /// viewer shows a partial-history warning.
    pub(super) restored_activity_history_incomplete: bool,
    /// Turns whose edits were restored with the session. The bounded timeline
    /// can be shorter, so it does not name all of them.
    pub(super) restored_change_turns: HashSet<String>,
    /// Thread events loaded with the session, replayed to restore completion
    /// times, review summaries, the tracker, and the goal; shared with
    /// history pages via `Arc`.
    pub(super) restored_timeline: Arc<Vec<vtcode_exec_events::VersionedThreadEvent>>,
}

impl RestoredHistoryState {
    pub(super) fn bump_activity_revision(&mut self) {
        self.restored_activity_revision = self.restored_activity_revision.wrapping_add(1);
    }
}
