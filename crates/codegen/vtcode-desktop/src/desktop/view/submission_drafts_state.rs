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
    /// Prompt the service accepted or took from the queue, kept until its turn
    /// starts. The runloop can still refuse it, for example when the model does
    /// not support images.
    pub(super) accepted_submission: Option<SubmissionDraft>,
    /// Prompt waiting for the session it triggered (or for startup to finish)
    /// before it can be submitted.
    pub(super) first_submission: Option<SubmissionDraft>,
    /// Draft kept after a failed, uncertain, or abandoned send; the composer
    /// offers to restore it.
    pub(super) retained_submission: Option<SubmissionDraft>,
}

impl SubmissionDraftsState {
    /// Forget the sent prompt: its turn started, or its session is gone.
    pub(super) fn clear_sent(&mut self) {
        self.pending_submission = None;
        self.accepted_submission = None;
        self.pending_first_submission = false;
    }

    /// The service accepted the pending prompt.
    pub(super) fn accept_pending(&mut self) {
        self.pending_first_submission = false;
        if let Some(draft) = self.pending_submission.take() {
            self.accepted_submission = Some(draft);
        }
    }

    /// Keep a prompt the runloop refused. A second refusal before the user
    /// restored the first one is appended, so neither is lost.
    pub(super) fn retain_refused(&mut self, draft: SubmissionDraft) {
        match self.retained_submission.as_mut() {
            Some(retained) => {
                retained.prompt = format!("{}\n\n{}", retained.prompt, draft.prompt);
                for attachment in draft.attachments {
                    if !retained.attachments.contains(&attachment) {
                        retained.attachments.push(attachment);
                    }
                }
            }
            None => self.retained_submission = Some(draft),
        }
    }
}
