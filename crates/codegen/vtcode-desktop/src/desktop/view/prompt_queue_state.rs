//! Prompt queue state: optimistic queued submissions, the service queue snapshot, steer receipts, and the inline queue editor.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// A steering refusal banner tied to the queued row that still needs to run.
pub(super) struct QueuedSteerError {
    pub(super) echo_id: String,
    pub(super) message: String,
}

/// Retained per-view state owned by `DesktopView` as `prompt_queue`; field
/// doc comments carry the invariants.
pub(crate) struct PromptQueueState {
    /// Optimistic queued prompts, oldest first.
    pub(super) queued_submissions: Vec<QueuedSubmission>,
    /// Authoritative queue depth from the latest status snapshot.
    pub(super) queue_depth: usize,
    /// Modern services identify dispatch and discard by entry id.
    pub(super) queue_has_dispatch_ids: bool,
    /// Dispatch ids observed before their optimistic submit row was bound.
    /// Bounded because a lost/late response must not grow client state forever.
    pub(super) unmatched_dispatch_ids: std::collections::VecDeque<String>,
    /// Display previews from the latest status snapshot (backstop when local
    /// entries are missing; normally the panel renders `queued_submissions`).
    pub(super) queue_previews: Vec<String>,
    /// Total oldest queued prompts the service discarded via the soft cap.
    pub(super) queue_dropped_total: usize,
    /// Whether a stop paused the service queue (from its latest snapshot).
    /// Paused rows wait for Resume or the next submission.
    pub(super) queue_paused: bool,
    /// Whether a take-latest request is in flight.
    pub(super) take_latest_pending: bool,
    /// Queued-row echo id to receipt id for steers whose runtime outcome is
    /// still pending. An empty receipt id means the request is in flight.
    /// Rows stay visible until their receipt resolves.
    pub(super) steer_pending: std::collections::BTreeMap<String, String>,
    /// Whether the current steer's RPC response is still outstanding. A result
    /// may arrive first; the next steer waits so that response cannot bind its
    /// receipt id to the following row.
    pub(super) steer_response_pending: bool,
    /// Banner to retire when its queued row leaves the mirror. The message is
    /// retained so retirement cannot clear a newer unrelated error.
    pub(super) pending_dispatch_error: Option<QueuedSteerError>,
    /// Echo id of the queued row currently being edited inline, if any. Only
    /// one row carries the shared edit input at a time.
    pub(super) editing_queue_echo_id: Option<String>,
    /// Echo id and pre-edit prompt of an in-flight edit, so a rejected request
    /// can restore the mirror to the text the service still holds.
    pub(super) queue_edit_pending: Option<(String, String)>,
    /// Shared single-line input for the inline queue-prompt editor.
    pub(super) queue_edit_input: Entity<InputState>,
    /// Enter-to-commit subscription for the shared queue edit input.
    pub(super) _queue_edit_subscription: Subscription,
}

impl PromptQueueState {
    pub(super) fn new(queue_edit_input: Entity<InputState>, queue_edit_subscription: Subscription) -> Self {
        Self {
            queued_submissions: Vec::new(),
            queue_depth: 0,
            queue_has_dispatch_ids: false,
            unmatched_dispatch_ids: std::collections::VecDeque::new(),
            queue_previews: Vec::new(),
            queue_dropped_total: 0,
            queue_paused: false,
            take_latest_pending: false,
            steer_pending: std::collections::BTreeMap::new(),
            steer_response_pending: false,
            pending_dispatch_error: None,
            editing_queue_echo_id: None,
            queue_edit_pending: None,
            queue_edit_input,
            _queue_edit_subscription: queue_edit_subscription,
        }
    }
}
