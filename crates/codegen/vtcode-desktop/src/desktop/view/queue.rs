//! Queued-message state: submit-behind-turn, ack reconciliation, take-latest.
//!
//! The service owns the queue (FIFO, CLI batching semantics); the client
//! mirrors it. Entries are added optimistically on submit, confirmed by
//! `TurnAccepted { queued: true }` (FIFO: the service responds in request
//! order), and reconciled against authoritative `turn/queue-status`
//! snapshots. A queued prompt owns no turn id until its batch dispatches; the
//! two boundary races (client thought immediate but service queued, and vice
//! versa) fold back into the immediate/queued paths in the ack handler.

use super::prompt_queue_state::QueuedSteerError;
use super::*;

// Static steer labels are reused across queue renders.
const STEERING_QUEUED_LABEL: gpui_kit::SharedString = gpui_kit::SharedString::new_static("Steering queued prompt");
const STEER_INTO_RUNNING_TURN_LABEL: gpui_kit::SharedString =
    gpui_kit::SharedString::new_static("Steer into the running turn");

/// Matches the service queue's soft cap. Only dispatch ids whose submit
/// acknowledgments have not arrived yet are retained.
const MAX_UNMATCHED_DISPATCH_IDS: usize = 256;

/// What the composer wants to do with a busy-time submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QueuedSubmissionIntent {
    /// Keep the prompt in the service FIFO until its batch dispatches.
    Queue {
        /// Whether adjacent text-only prompts may share the next turn.
        batchable: bool,
    },
    /// After the service assigns an entry id, offer the prompt to live steering.
    /// Rejection or timeout leaves the same row in the FIFO.
    Steer,
}

/// One prompt waiting behind the running turn.
pub(super) struct QueuedSubmission {
    /// Stable client identity, reused when the message reaches the transcript.
    pub(super) echo_id: String,
    /// Service-minted entry id, assigned on queue acceptance.
    pub(super) entry_id: Option<String>,
    /// Submitted prompt text.
    pub(super) prompt: String,
    /// Attachment card metadata retained until dispatch.
    pub(super) user_attachments: Vec<UserAttachment>,
    /// Whether the service acknowledged this entry (vs optimistic).
    pub(super) acknowledged: bool,
    /// Composer-selected behavior once the service acknowledges the row.
    pub(super) intent: QueuedSubmissionIntent,
}

impl QueuedSubmission {
    pub(super) fn from_draft(draft: SubmissionDraft, acknowledged: bool) -> Self {
        Self::with_intent(draft, acknowledged, QueuedSubmissionIntent::Queue { batchable: false })
    }

    pub(super) fn with_intent(draft: SubmissionDraft, acknowledged: bool, intent: QueuedSubmissionIntent) -> Self {
        let user_attachments = Self::attachments(&draft);
        Self {
            echo_id: draft.echo_id,
            entry_id: None,
            prompt: draft.prompt,
            user_attachments,
            acknowledged,
            intent,
        }
    }

    fn attachments(draft: &SubmissionDraft) -> Vec<UserAttachment> {
        draft
            .attachments
            .iter()
            .map(|attachment| UserAttachment {
                path: attachment.path.clone(),
                byte_len: attachment.text.len(),
                is_image: files::is_image_path(&attachment.path),
            })
            .collect()
    }

    fn echo(id: &str, prompt: &str, user_attachments: Vec<UserAttachment>) -> TranscriptItem {
        let mut item = TranscriptItem::new(
            id.to_string(),
            TranscriptRole::User.as_str().into(),
            rust_i18n::t!(i18n::TRANSCRIPT_YOU).to_string().into(),
            prompt.to_string(),
        );
        item.user_attachments = user_attachments;
        item
    }

    pub(super) fn into_echo(self) -> TranscriptItem {
        Self::echo(&self.echo_id, &self.prompt, self.user_attachments)
    }
}

/// Which queue surface the composer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QueuePanelState {
    /// Nothing queued: the panel stays out of the way.
    Hidden,
    /// Entries (or authoritative previews) to list.
    Entries,
}

impl DesktopView {
    /// Submit a draft behind the running turn. Mirrors `enqueue_submission`
    /// without touching the active turn's lifecycle state.
    pub(super) fn enqueue_queued_submission(
        &mut self,
        draft: SubmissionDraft,
        intent: QueuedSubmissionIntent,
        cx: &mut Context<Self>,
    ) -> Result<(), SubmissionDraft> {
        let Some(session_id) = self.selected_session_id.clone() else {
            return Err(draft);
        };
        if self.credentials_missing() {
            self.set_provider_auth_error();
            return Err(draft);
        }
        // Slash commands stay one-per-turn (TUI parity): Tab/Cmd+Enter mark
        // busy drafts batchable, but a batchable slash head would absorb
        // following queued messages into its turn at dequeue time.
        let slash_command = draft.prompt.trim_start().starts_with('/');
        let steerable = draft.attachments.is_empty() && !slash_command;
        let intent = match intent {
            QueuedSubmissionIntent::Queue { batchable } => {
                QueuedSubmissionIntent::Queue { batchable: batchable && !slash_command }
            }
            QueuedSubmissionIntent::Steer if steerable => QueuedSubmissionIntent::Steer,
            QueuedSubmissionIntent::Steer => QueuedSubmissionIntent::Queue { batchable: false },
        };
        let params = json!({
            keys::SESSION_ID: session_id,
            keys::PROMPT: draft.prompt,
            keys::ATTACHMENTS: draft.attachments,
            keys::BATCHABLE: matches!(intent, QueuedSubmissionIntent::Queue { batchable: true }),
        });
        self.clear_error();
        if !request_fits_frame(protocol::method::TURN_SUBMIT, &params) {
            self.error = Some(rust_i18n::t!("app.composer.prompt_too_long").to_string());
            return Err(draft);
        }
        if !self.request(protocol::method::TURN_SUBMIT, params) {
            self.error = Some(rust_i18n::t!(i18n::QUEUE_FULL).to_string());
            return Err(draft);
        }
        self.ensure_session_title(&session_id, &draft.prompt);
        self.prompt_queue
            .queued_submissions
            .push(QueuedSubmission::with_intent(draft, false, intent));

        // Steering starts only after TURN_SUBMIT supplies the service-minted
        // entry id. Sending it optimistically would force the service to pair
        // duplicate prompts by text instead of addressing this exact FIFO row.

        // Only card metadata stays with the queue; the service owns the payload.
        self.prune_attachment_thumbnails();
        self.transcript.follow_latest();
        cx.notify();
        Ok(())
    }

    /// Echo an immediate submission into the transcript.
    pub(super) fn push_submission_echo(&mut self, draft: &SubmissionDraft) {
        self.transcript.push(QueuedSubmission::echo(
            &draft.echo_id,
            &draft.prompt,
            QueuedSubmission::attachments(draft),
        ));
    }

    /// Show a steering refusal that leaves its row queued. The banner retires
    /// when that row leaves the mirror, unless a newer error has replaced it.
    pub(super) fn show_queued_steer_error(&mut self, echo_id: &str, message: String) {
        if !self
            .prompt_queue
            .queued_submissions
            .iter()
            .any(|entry| entry.echo_id == echo_id)
        {
            return;
        }
        self.prompt_queue.pending_dispatch_error = Some(QueuedSteerError {
            echo_id: echo_id.to_string(),
            message: message.clone(),
        });
        self.error = Some(message);
    }

    /// Retire a steering refusal once its row leaves the mirror for any reason
    /// (dispatch, discard, eviction, or removal). A newer unrelated error stays.
    pub(super) fn retire_pending_dispatch_error_if_row_absent(&mut self) {
        let Some(pending) = self.prompt_queue.pending_dispatch_error.as_ref() else {
            return;
        };
        if self
            .prompt_queue
            .queued_submissions
            .iter()
            .any(|entry| entry.echo_id == pending.echo_id)
        {
            return;
        }
        let message = pending.message.clone();
        self.prompt_queue.pending_dispatch_error = None;
        if self.error.as_deref() == Some(message.as_str()) {
            self.error = None;
        }
    }

    /// Move a dispatched queue row into history and retire its stale notice.
    fn push_dispatched_submission_echo(&mut self, entry: QueuedSubmission) {
        self.retire_pending_dispatch_error_if_row_absent();
        self.transcript.push(entry.into_echo());
    }

    /// Fill an empty session title from the submission; shared by immediate
    /// and queued submits (idempotent: only empty titles are touched).
    pub(super) fn ensure_session_title(&mut self, session_id: &str, prompt: &str) {
        if let Some(entry) = self
            .session_list
            .sessions
            .iter_mut()
            .find(|session| session.session_id == session_id && session.title.as_deref().is_none_or(str::is_empty))
        {
            entry.title = Some(session_title_from_prompt(prompt));
        }
    }

    /// Match a late submit acknowledgment to a dispatch that arrived while its
    /// optimistic row had no service id yet. The prompt already ran; it must
    /// become history rather than receive a stale steer request.
    pub(super) fn take_early_dispatched_submission(&mut self, entry_id: &str, cx: &App) -> bool {
        let unmatched = &mut self.prompt_queue.unmatched_dispatch_ids;
        let Some(index) = unmatched.iter().position(|id| id == entry_id) else {
            return false;
        };
        let _ = unmatched.remove(index);
        let Some(index) = self
            .prompt_queue
            .queued_submissions
            .iter()
            .position(|entry| !entry.acknowledged)
        else {
            return false;
        };
        let entry = self.prompt_queue.queued_submissions.remove(index);
        self.push_dispatched_submission_echo(entry);
        // Automatic echo: never yank a reader who scrolled up to read
        // earlier transcript. User-initiated submits keep their follow.
        if self.message_scroller.read(cx).is_following_tail() {
            self.transcript.follow_latest();
        }
        true
    }

    /// Confirm the oldest unconfirmed queued entry (FIFO: the service
    /// responds in request order). Returns whether an entry was confirmed.
    pub(super) fn confirm_oldest_queued_submission(&mut self, entry_id: Option<String>) -> bool {
        if let Some(entry) = self
            .prompt_queue
            .queued_submissions
            .iter_mut()
            .find(|entry| !entry.acknowledged)
        {
            entry.acknowledged = true;
            entry.entry_id = entry_id;
            true
        } else {
            false
        }
    }

    /// Promote the oldest unconfirmed queued entry to the running turn: the
    /// service ran it immediately instead of queueing it (idle race), so it
    /// leaves the pending list — no queue snapshot follows an immediate
    /// dispatch to clear it. Adds the transcript echo when promoted.
    pub(super) fn promote_oldest_queued_submission(&mut self, cx: &App) -> bool {
        if let Some(index) = self
            .prompt_queue
            .queued_submissions
            .iter()
            .position(|entry| !entry.acknowledged)
        {
            let entry = self.prompt_queue.queued_submissions.remove(index);
            self.push_dispatched_submission_echo(entry);
            // Automatic echo: never yank a reader who scrolled up to read
            // earlier transcript. User-initiated submits keep their follow.
            if self.message_scroller.read(cx).is_following_tail() {
                self.transcript.follow_latest();
            }
            true
        } else {
            false
        }
    }

    /// Update the depth. Legacy services report FIFO dispatch implicitly
    /// through depth decreases, so their confirmed prefix supplies the echoes.
    pub(super) fn truncate_dispatched_to_depth(&mut self, depth: usize) {
        self.prompt_queue.queue_depth = depth;
        if self.prompt_queue.queue_has_dispatch_ids {
            return;
        }
        // Confirmed entries always form a prefix: confirmation marks the
        // oldest unconfirmed entry, demotion appends only when nothing is
        // unconfirmed, and new entries append unconfirmed. Truncating the
        // front therefore only ever removes confirmed (dispatched) entries.
        let confirmed = self
            .prompt_queue
            .queued_submissions
            .iter()
            .filter(|entry| entry.acknowledged)
            .count();
        let dispatched: Vec<_> = self
            .prompt_queue
            .queued_submissions
            .drain(..confirmed.saturating_sub(depth))
            .collect();
        for entry in dispatched {
            self.push_dispatched_submission_echo(entry);
        }
    }

    /// Whether the newest entry can be popped back into the composer: no
    /// request in flight and every entry acknowledged, so the service pop
    /// maps to the newest local row exactly.
    pub(super) fn take_latest_ready(&self) -> bool {
        self.prompt_queue.steer_pending.is_empty()
            && !self.prompt_queue.steer_response_pending
            && !self.prompt_queue.take_latest_pending
            && !self.prompt_queue.queued_submissions.iter().any(|entry| !entry.acknowledged)
    }

    pub(super) fn discard_queued_entries(&mut self, entry_ids: &[String]) {
        self.prompt_queue
            .queued_submissions
            .retain(|entry| entry.entry_id.as_ref().is_none_or(|id| !entry_ids.contains(id)));
        self.retire_pending_dispatch_error_if_row_absent();
    }

    /// Apply service dispatch and discard outcomes, along with queue previews.
    pub(super) fn apply_queue_status(&mut self, status: protocol::TurnQueueStatus) {
        if self.selected_session_id.as_deref() != Some(status.session_id.as_str()) {
            return;
        }
        if let Some(dispatched) = status.dispatched_entry_ids {
            self.prompt_queue.queue_has_dispatch_ids = true;
            for id in dispatched {
                if let Some(index) = self
                    .prompt_queue
                    .queued_submissions
                    .iter()
                    .position(|entry| entry.entry_id.as_deref() == Some(&id))
                {
                    let entry = self.prompt_queue.queued_submissions.remove(index);
                    self.push_dispatched_submission_echo(entry);
                } else {
                    let unmatched = &mut self.prompt_queue.unmatched_dispatch_ids;
                    if !unmatched.contains(&id) {
                        unmatched.push_back(id);
                        while unmatched.len() > MAX_UNMATCHED_DISPATCH_IDS {
                            let _ = unmatched.pop_front();
                        }
                    }
                }
            }
            self.discard_queued_entries(&status.discarded_entry_ids);
            self.prompt_queue.queue_depth = status.queue_depth;
        } else {
            let dropped = status.dropped_total.saturating_sub(self.prompt_queue.queue_dropped_total);
            let confirmed = self
                .prompt_queue
                .queued_submissions
                .iter()
                .take_while(|entry| entry.acknowledged)
                .count();
            let evicted = dropped
                .min(confirmed)
                .min(self.prompt_queue.queued_submissions.len().saturating_sub(status.queue_depth));
            drop(self.prompt_queue.queued_submissions.drain(..evicted));
            self.retire_pending_dispatch_error_if_row_absent();
            self.truncate_dispatched_to_depth(status.queue_depth);
            // Legacy services only provide the oldest entry ids via snapshots.
            for (entry, id) in self
                .prompt_queue
                .queued_submissions
                .iter_mut()
                .filter(|entry| entry.acknowledged)
                .zip(status.entry_ids)
            {
                entry.entry_id = Some(id);
            }
        }
        self.prompt_queue.queue_previews = status.previews;
        if status.dropped_total > self.prompt_queue.queue_dropped_total {
            // Overwrite-safe: the cumulative total stays correct no matter
            // how many drop reports arrive, and the banner clears on the next
            // submit like any other composer error.
            self.error = Some(rust_i18n::t!("app.composer.queue_dropped", dropped = status.dropped_total).to_string());
        }
        self.prompt_queue.queue_dropped_total = self.prompt_queue.queue_dropped_total.max(status.dropped_total);
    }

    /// Pop the newest queued message back into the composer for editing.
    /// Mirrors the CLI `EditQueue` gesture; the service text is authoritative.
    /// Blocked while any entry is unacknowledged: the service pops its
    /// newest entry, which only maps to the newest local row once every
    /// ack has landed.
    pub(super) fn take_latest_queued(&mut self, cx: &mut Context<Self>) {
        if !self.take_latest_ready() || self.attachment_panel.attachments_picker_open || self.backend.is_none() {
            return;
        }
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        if self.visible_queue_depth() == 0 {
            return;
        }
        if !self.composer_panel.composer.read(cx).value().is_empty() {
            return;
        }
        if !self.request(protocol::method::TURN_QUEUE_TAKE_LATEST, json!({ keys::SESSION_ID: session_id })) {
            self.error = Some(rust_i18n::t!(i18n::QUEUE_FULL).to_string());
            cx.notify();
            return;
        }
        self.prompt_queue.take_latest_pending = true;
        cx.notify();
    }

    /// Remove a service-addressed entry, retaining its payload until the
    /// service reports whether removal won the race with dispatch.
    pub(super) fn remove_queued_submission(&mut self, echo_id: &str, cx: &mut Context<Self>) {
        if self.prompt_queue.steer_pending.contains_key(echo_id) {
            return;
        }
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        let Some((position, entry)) = self
            .prompt_queue
            .queued_submissions
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.echo_id == echo_id)
        else {
            return;
        };
        let Some(entry_id) = entry.entry_id.clone() else {
            return;
        };
        if self.request(
            protocol::method::TURN_QUEUE_REMOVE,
            json!({ keys::SESSION_ID: session_id, keys::ENTRY_ID: entry_id }),
        ) {
            if !self.prompt_queue.queue_has_dispatch_ids {
                let entry = self.prompt_queue.queued_submissions.remove(position);
                self.transcript.remove(&entry.echo_id);
                self.retire_pending_dispatch_error_if_row_absent();
            }
        } else {
            self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
        }
        cx.notify();
    }

    /// Start the oldest acknowledged Enter-steer row once the single-flight
    /// steer slot is free. Queue-only rows are never considered.
    pub(super) fn steer_acknowledged_submission(&mut self, cx: &mut Context<Self>) {
        if !self.prompt_queue.steer_pending.is_empty() || self.prompt_queue.steer_response_pending {
            return;
        }
        let Some(echo_id) = self
            .prompt_queue
            .queued_submissions
            .iter()
            .find(|entry| {
                entry.acknowledged && entry.entry_id.is_some() && entry.intent == QueuedSubmissionIntent::Steer
            })
            .map(|entry| entry.echo_id.clone())
        else {
            return;
        };
        // Consume the one-shot intent before sending: a rejected steer stays
        // queued, and must not be retried in a tight response/result loop.
        if let Some(entry) = self
            .prompt_queue
            .queued_submissions
            .iter_mut()
            .find(|entry| entry.echo_id == echo_id)
        {
            entry.intent = QueuedSubmissionIntent::Queue { batchable: false };
        }
        self.steer_queued_submission(&echo_id, cx);
    }

    /// Steer one queued prompt into the live turn instead of waiting for the
    /// FIFO dispatch. The row stays put until the service confirms delivery;
    /// without a live turn the prompt remains queued and an error is shown.
    pub(super) fn steer_queued_submission(&mut self, echo_id: &str, cx: &mut Context<Self>) {
        // Single-flight: the response/notification router binds receipts by
        // the one pending row. Allowing a second steer would mis-correlate
        // acks because responses carry no per-request identity.
        if !self.prompt_queue.steer_pending.is_empty() || self.prompt_queue.steer_response_pending {
            return;
        }
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        let Some(entry) = self
            .prompt_queue
            .queued_submissions
            .iter()
            .find(|entry| entry.echo_id == echo_id)
        else {
            return;
        };
        let Some(entry_id) = entry.entry_id.clone() else {
            return;
        };
        let prompt = entry.prompt.clone();
        let params = json!({
            keys::SESSION_ID: session_id,
            keys::TEXT: prompt,
            keys::ENTRY_ID: entry_id,
        });
        if !self.request(protocol::method::TURN_STEER, params) {
            self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
            cx.notify();
            return;
        }
        self.clear_error();
        let _ = self.prompt_queue.steer_pending.insert(echo_id.to_string(), String::new());
        self.prompt_queue.steer_response_pending = true;
        cx.notify();
    }

    /// Open the inline editor on one queued row, prefilled with its current
    /// prompt. Only service-addressed rows (those with a bound entry id) can
    /// be edited; the shared input is moved to the newly selected row.
    pub(super) fn start_queue_edit(&mut self, echo_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_queue.steer_pending.contains_key(echo_id) {
            return;
        }
        // One edit at a time: the pending rollback slot is not correlated to a
        // response id, so a second in-flight edit would restore the wrong row.
        if self.prompt_queue.queue_edit_pending.is_some() {
            return;
        }
        let Some(entry) = self
            .prompt_queue
            .queued_submissions
            .iter()
            .find(|entry| entry.echo_id == echo_id)
        else {
            return;
        };
        if entry.entry_id.is_none() {
            return;
        }
        let prompt = entry.prompt.clone();
        self.prompt_queue.editing_queue_echo_id = Some(echo_id.to_string());
        self.clear_error();
        self.prompt_queue.queue_edit_input.update(cx, |input, cx| {
            input.set_value(prompt, window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    pub(super) fn apply_queued_steer_result(
        &mut self,
        outcome: protocol::TurnSteerResultNotification,
        cx: &mut Context<Self>,
    ) {
        if self.selected_session_id.as_deref() != Some(outcome.session_id.as_str()) {
            return;
        }
        let echo_id = self
            .prompt_queue
            .steer_pending
            .iter()
            .find(|(_, receipt_id)| **receipt_id == outcome.receipt_id)
            .map(|(echo_id, _)| echo_id.clone())
            .or_else(|| {
                // The result notification can cross the TURN_STEER response on
                // the wire. An entry still carrying an empty receipt id has no
                // response yet, so it is the one this result belongs to.
                self.prompt_queue
                    .steer_pending
                    .iter()
                    .find(|(_, receipt_id)| receipt_id.is_empty())
                    .map(|(echo_id, _)| echo_id.clone())
            });
        if let Some(echo_id) = echo_id {
            let _ = self.prompt_queue.steer_pending.remove(&echo_id);
            if outcome.accepted {
                // The service removed the addressed row atomically with
                // admission; converge our mirror to its depth.
                if let Some(index) = self
                    .prompt_queue
                    .queued_submissions
                    .iter()
                    .position(|row| row.echo_id == echo_id)
                {
                    let row = self.prompt_queue.queued_submissions.remove(index);
                    self.push_dispatched_submission_echo(row);
                    if index < self.prompt_queue.queue_previews.len() {
                        let _ = self.prompt_queue.queue_previews.remove(index);
                    }
                }
                self.truncate_dispatched_to_depth(outcome.queue_depth);
            } else {
                self.show_queued_steer_error(
                    &echo_id,
                    format!(
                        "The prompt stayed queued: steering was rejected ({:?}).",
                        outcome.reason.unwrap_or(protocol::TurnSteerRejection::Superseded)
                    ),
                );
            }
            self.steer_acknowledged_submission(cx);
            cx.notify();
        }
    }

    /// Close the inline editor without changing the queued prompt.
    pub(super) fn cancel_queue_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_queue.editing_queue_echo_id.take().is_none() {
            return;
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Commit the inline edit: replace this entry's text in place on the
    /// service (keeping FIFO position and entry id) and update the mirror
    /// optimistically. The edited prompt supplies the eventual transcript echo.
    pub(super) fn commit_queue_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(echo_id) = self.prompt_queue.editing_queue_echo_id.clone() else {
            return;
        };
        let text = self.prompt_queue.queue_edit_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            self.error = Some("Queued prompt cannot be empty.".to_string());
            cx.notify();
            return;
        }
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        let Some(entry) = self
            .prompt_queue
            .queued_submissions
            .iter()
            .find(|entry| entry.echo_id == echo_id)
        else {
            self.prompt_queue.editing_queue_echo_id = None;
            cx.notify();
            return;
        };
        let Some(entry_id) = entry.entry_id.clone() else {
            self.prompt_queue.editing_queue_echo_id = None;
            cx.notify();
            return;
        };
        let params = json!({
            keys::SESSION_ID: session_id,
            keys::ENTRY_ID: entry_id,
            keys::TEXT: text.clone(),
        });
        if !self.request(protocol::method::TURN_QUEUE_EDIT, params) {
            self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
            cx.notify();
            return;
        }
        if let Some(entry) = self
            .prompt_queue
            .queued_submissions
            .iter_mut()
            .find(|entry| entry.echo_id == echo_id)
        {
            self.prompt_queue.queue_edit_pending = Some((echo_id.clone(), entry.prompt.clone()));
            entry.prompt = text;
        }
        self.prompt_queue.editing_queue_echo_id = None;
        self.clear_error();
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn visible_queue_depth(&self) -> usize {
        // Modern services acknowledge every Desktop draft by ID. Older
        // preview snapshots can arrive after a dispatch and must not bring
        // back a row whose exact entry has already left the local queue.
        if self.prompt_queue.queue_has_dispatch_ids {
            self.prompt_queue.queued_submissions.len()
        } else {
            self.prompt_queue.queued_submissions.len().max(self.prompt_queue.queue_depth)
        }
    }

    /// Which queue surface the composer shows: the entry list when
    /// something is queued, otherwise nothing.
    pub(super) fn queue_panel_state(&self) -> QueuePanelState {
        if self.visible_queue_depth() > 0 {
            QueuePanelState::Entries
        } else {
            QueuePanelState::Hidden
        }
    }

    /// Drop ephemeral queue state (session switch, teardown, disconnect).
    pub(super) fn clear_queue_state(&mut self) {
        self.prompt_queue.queued_submissions.clear();
        self.prompt_queue.queue_depth = 0;
        self.prompt_queue.queue_has_dispatch_ids = false;
        self.prompt_queue.unmatched_dispatch_ids.clear();
        self.prompt_queue.queue_previews.clear();
        self.prompt_queue.queue_dropped_total = 0;
        self.prompt_queue.take_latest_pending = false;
        self.prompt_queue.steer_pending.clear();
        self.prompt_queue.steer_response_pending = false;
        self.retire_pending_dispatch_error_if_row_absent();
        self.prompt_queue.editing_queue_echo_id = None;
        self.prompt_queue.queue_edit_pending = None;
        self.composer_panel.pending_composer_restore = None;
    }

    /// The newest acknowledged queue entry's wire identity, when the service
    /// has bound it. Gates offer-sensitive surfaces so the panel never
    /// promises identity the queue state cannot yet honor.
    #[cfg(test)]
    pub(super) fn newest_entry_id_is_bound(&self) -> bool {
        self.prompt_queue
            .queued_submissions
            .iter()
            .rev()
            .find(|entry| entry.acknowledged)
            .is_some_and(|entry| entry.entry_id.is_some())
    }
}

/// Bounded row element id: local rows echo the client transcript id,
/// authoritative preview rows fall back to their slot index.
fn queued_row_element_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-row", queued_row_discriminator(row_index, echo_id))
}

/// Bounded remove-action element id, paired with its row.
fn queued_remove_element_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-remove", queued_row_discriminator(row_index, echo_id))
}

/// Bounded steer-action element id, paired with its row.
pub(super) fn queued_steer_element_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-steer", queued_row_discriminator(row_index, echo_id))
}

/// Bounded edit-action element id, paired with its row.
fn queued_edit_element_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-edit", queued_row_discriminator(row_index, echo_id))
}

/// Stable id for the inline editor's input, scoped to its row.
fn queued_edit_input_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-edit-input", queued_row_discriminator(row_index, echo_id))
}

/// Stable id for the inline editor's Save action.
fn queued_edit_save_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-edit-save", queued_row_discriminator(row_index, echo_id))
}

/// Stable id for the inline editor's Cancel action.
fn queued_edit_cancel_id(row_index: usize, echo_id: Option<&str>) -> gpui_kit::ElementId {
    gpui_kit::ElementId::named_usize("queued-edit-cancel", queued_row_discriminator(row_index, echo_id))
}

/// Hash the row's stable identity (echo id when bound, slot index fallback)
/// into a bounded usize discriminator, matching `opaque_path_element_id`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "all supported targets are 64-bit, so the u64 hash never truncates"
)]
fn queued_row_discriminator(row_index: usize, echo_id: Option<&str>) -> usize {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    echo_id.map_or(row_index, |echo_id| {
        echo_id.hash(&mut hasher);
        hasher.finish() as usize
    })
}

mod render;
