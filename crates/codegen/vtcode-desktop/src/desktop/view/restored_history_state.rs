//! Restored history state: archived activity rows loaded with a session,
//! their revision counter and poll redirects, the restored thread-event
//! timeline, and the flags marking truncated review or activity history.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `restored_history`; field
/// doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct RestoredHistoryState {
    /// Restored history rows; mutate only via the `*_restored_activity`
    /// helpers so `restored_activity_revision` stays in sync for the
    /// inspector projection caches.
    pub(super) restored_activity: Vec<TranscriptItem>,
    /// Bumped by every `*_restored_activity` mutation; inspector projection
    /// caches compare it to decide whether to rebuild.
    pub(super) restored_activity_revision: u64,
    /// Absorbed restored poll call ids → surviving restored row id. Restored
    /// counterpart of `Transcript::coalesced_call_rows`; cleared with the
    /// restored list. Restored and live id spaces never share entries.
    pub(super) restored_poll_redirects: HashMap<String, String>,
    /// The loaded session dropped part of its review history; archived turn
    /// file restores are marked partial.
    pub(super) restored_review_history_incomplete: bool,
    /// The loaded session dropped part of its activity history; the output
    /// tab shows a partial-history warning.
    pub(super) restored_activity_history_incomplete: bool,
    /// Thread events loaded with the session, replayed to restore completion
    /// times, review summaries, the tracker, and the goal; shared with
    /// history pages via `Arc`.
    pub(super) restored_timeline: Arc<Vec<vtcode_exec_events::VersionedThreadEvent>>,
}
