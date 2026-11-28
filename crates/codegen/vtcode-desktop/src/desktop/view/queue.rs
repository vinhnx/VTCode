//! Queued-message state: submit-behind-turn, ack reconciliation, take-latest.
//!
//! The service owns the queue (FIFO, CLI batching semantics); the client
//! mirrors it. Entries are added optimistically on submit, confirmed by
//! `TurnAccepted { queued: true }` (FIFO: the service responds in request
//! order), and reconciled against authoritative `turn/queue-status`
//! snapshots. A queued prompt owns no turn id until its batch dispatches; the
//! two boundary races (client thought immediate but service queued, and vice
//! versa) fold back into the immediate/queued paths in the ack handler.

use super::*;

// Static steer labels are reused across queue renders.
const STEERING_QUEUED_LABEL: gpui_kit::SharedString = gpui_kit::SharedString::new_static("Steering queued prompt");
const STEER_INTO_RUNNING_TURN_LABEL: gpui_kit::SharedString =
    gpui_kit::SharedString::new_static("Steer into the running turn");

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
}

impl QueuedSubmission {
    pub(super) fn from_draft(draft: SubmissionDraft, acknowledged: bool) -> Self {
        let user_attachments = Self::attachments(&draft);
        Self {
            echo_id: draft.echo_id,
            entry_id: None,
            prompt: draft.prompt,
            user_attachments,
            acknowledged,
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
        batchable: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), SubmissionDraft> {
        let Some(session_id) = self.selected_session_id.clone() else {
            return Err(draft);
        };
        if self.credentials_missing() {
            self.set_provider_auth_error();
            return Err(draft);
        }
        let params = json!({
            keys::SESSION_ID: session_id,
            keys::PROMPT: draft.prompt,
            keys::ATTACHMENTS: draft.attachments,
            keys::BATCHABLE: batchable,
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
        let echo_id = draft.echo_id.clone();
        let prompt = draft.prompt.clone();
        let steerable = draft.attachments.is_empty() && !draft.prompt.trim_start().starts_with('/');
        self.prompt_queue
            .queued_submissions
            .push(QueuedSubmission::from_draft(draft, false));

        // Promote into the live turn so a newly entered message can steer a
        // hung turn instead of sitting behind it. The FIFO row stays visible
        // until the runtime's terminal steer result; rejection, timeout, or
        // no live turn leaves it queued for normal dispatch. Single-flight:
        // response receipts are correlated by the one pending row. Text-only
        // plain prompts only: the steering channel drops attachments, and
        // slash commands are runloop actions, not model input.
        if steerable && self.turn_lifecycle.active_turn_id.is_some() && self.prompt_queue.steer_pending.is_empty() {
            let steer_params = json!({
                keys::SESSION_ID: session_id,
                keys::TEXT: prompt,
            });
            if self.request(protocol::method::TURN_STEER, steer_params) {
                let _ = self.prompt_queue.steer_pending.insert(echo_id, String::new());
            }
        }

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
    pub(super) fn promote_oldest_queued_submission(&mut self) -> bool {
        if let Some(index) = self
            .prompt_queue
            .queued_submissions
            .iter()
            .position(|entry| !entry.acknowledged)
        {
            let entry = self.prompt_queue.queued_submissions.remove(index);
            self.transcript.push(entry.into_echo());
            self.transcript.follow_latest();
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
        for entry in self.prompt_queue.queued_submissions.drain(..confirmed.saturating_sub(depth)) {
            self.transcript.push(entry.into_echo());
        }
    }

    /// Whether the newest entry can be popped back into the composer: no
    /// request in flight and every entry acknowledged, so the service pop
    /// maps to the newest local row exactly.
    pub(super) fn take_latest_ready(&self) -> bool {
        self.prompt_queue.steer_pending.is_empty()
            && !self.prompt_queue.take_latest_pending
            && !self.prompt_queue.queued_submissions.iter().any(|entry| !entry.acknowledged)
    }

    pub(super) fn discard_queued_entries(&mut self, entry_ids: &[String]) {
        self.prompt_queue
            .queued_submissions
            .retain(|entry| entry.entry_id.as_ref().is_none_or(|id| !entry_ids.contains(id)));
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
                    self.transcript.push(entry.into_echo());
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
            }
        } else {
            self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
        }
        cx.notify();
    }

    /// Steer one queued prompt into the live turn instead of waiting for the
    /// FIFO dispatch. The row stays put until the service confirms delivery;
    /// without a live turn the prompt remains queued and an error is shown.
    pub(super) fn steer_queued_submission(&mut self, echo_id: &str, cx: &mut Context<Self>) {
        // Single-flight: the response/notification router binds receipts by
        // the one pending row. Allowing a second steer would mis-correlate
        // acks because responses carry no per-request identity.
        if !self.prompt_queue.steer_pending.is_empty() {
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
                    self.transcript.push(row.into_echo());
                    if index < self.prompt_queue.queue_previews.len() {
                        let _ = self.prompt_queue.queue_previews.remove(index);
                    }
                }
                self.truncate_dispatched_to_depth(outcome.queue_depth);
            } else {
                self.error = Some(format!(
                    "The prompt stayed queued: steering was rejected ({:?}).",
                    outcome.reason.unwrap_or(protocol::TurnSteerRejection::Superseded)
                ));
            }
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
        self.prompt_queue.queue_previews.clear();
        self.prompt_queue.queue_dropped_total = 0;
        self.prompt_queue.take_latest_pending = false;
        self.prompt_queue.steer_pending.clear();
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
