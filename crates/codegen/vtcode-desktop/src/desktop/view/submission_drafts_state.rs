//! Submission drafts: the prompt in flight, the first prompt waiting for its
//! new session, and the draft kept after a failed or abandoned send.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `submissions`; field
/// doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct SubmissionDraftsState {
    /// Draft sent with `turn/submit` and echoed in the transcript; recovered
    /// into `retained_submission` if the turn never starts.
    pub(super) pending_submission: Option<SubmissionDraft>,
    /// `pending_submission` is the first prompt of a session created for it,
    /// so a turn blocked by startup interaction retries it instead of
    /// surfacing it as a draft.
    pub(super) pending_first_submission: bool,
    /// Prompt waiting for the session it triggered (or for startup to finish)
    /// before it can be submitted.
    pub(super) first_submission: Option<SubmissionDraft>,
    /// Draft kept after a failed, uncertain, or abandoned send; the composer
    /// offers to restore it.
    pub(super) retained_submission: Option<SubmissionDraft>,
}
