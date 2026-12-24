//! Turn, queue, goal, and exec response families.

use super::*;

impl DesktopView {
    pub(super) fn handle_turn_response(&mut self, method: &str, result: &Value, cx: &mut Context<Self>) -> bool {
        match method {
            protocol::method::TURN_SUBMIT => {
                let accepted =
                    serde_json::from_value::<protocol::TurnAccepted>(result.clone())
                        .ok()
                        .filter(|accepted| {
                            self.selected_session_id.as_deref() == Some(accepted.session_id.as_str())
                                && (accepted.queued || !accepted.turn_id.is_empty())
                        });
                let Some(accepted) = accepted else {
                    if self.submissions.pending_submission.is_some() {
                        self.recover_pending_submission(true);
                        self.running = false;
                        self.drop_armed_running_switch();
                        self.status = rust_i18n::t!("app.service.invalid_ack").to_string();
                    }
                    // Unconfirmed queued entries stay: the ack is
                    // unactionable, and the next queue-status snapshot
                    // reconciles them.
                    self.error = Some(rust_i18n::t!("app.service.invalid_ack_detail").to_string());
                    return true;
                };
                if accepted.queued {
                    if let Some(entry_id) = accepted.entry_id.as_deref()
                        && self.take_early_dispatched_submission(entry_id, cx)
                    {
                        self.try_send_pending_cancel(false);
                        return true;
                    }
                    self.prompt_queue.queue_has_dispatch_ids |= accepted.entry_id.is_some();
                    self.prompt_queue.queue_depth = accepted.queue_depth;
                    self.discard_queued_entries(&accepted.discarded_entry_ids);
                    if !self.confirm_oldest_queued_submission(accepted.entry_id.clone()) {
                        // No unconfirmed entry: the ack belongs to an
                        // in-flight immediate submit that the service
                        // queued behind a fresh turn (demotion race).
                        if let Some(draft) = self.submissions.pending_submission.take() {
                            self.submissions.pending_first_submission = false;
                            self.transcript.remove(&draft.echo_id);
                            let mut entry = QueuedSubmission::from_draft(draft, true);
                            entry.entry_id = accepted.entry_id;
                            self.prompt_queue.queued_submissions.push(entry);
                            self.prune_attachment_thumbnails();
                        }
                    }
                    self.steer_acknowledged_submission(cx);
                    self.try_send_pending_cancel(false);
                    return true;
                }
                // A response for the already started turn can arrive
                // after TurnStarted cleared its immediate submit. A
                // different id proves a queued draft won the idle race.
                if self.submissions.pending_submission.is_none() {
                    // `promote_oldest_queued_submission` mutates the queue and
                    // transcript on the idle-race path. Either exit below can
                    // follow a real mutation, so keep the invalidation.
                    if self.turn_lifecycle.active_turn_id.as_deref() == Some(accepted.turn_id.as_str())
                        || self.turn_lifecycle.finished_turn_id.as_deref() == Some(accepted.turn_id.as_str())
                        || !self.promote_oldest_queued_submission(cx)
                    {
                        return true;
                    }
                    if self.turn_lifecycle.active_turn_id.is_some() {
                        // The prior turn's terminal events are still in transit.
                        return true;
                    }
                }
                self.submissions.accept_pending();
                self.prune_attachment_thumbnails();
                self.turn_lifecycle.active_turn_id = Some(accepted.turn_id);
                self.running = true;
                self.status = rust_i18n::t!("app.service.running").to_string();
                self.try_send_pending_cancel(false);
            }
            protocol::method::TURN_QUEUE_TAKE_LATEST => {
                self.prompt_queue.take_latest_pending = false;
                let taken = serde_json::from_value::<protocol::TurnQueueTakeLatestResult>(result.clone())
                    .ok()
                    .filter(|taken| self.selected_session_id.as_deref() == Some(taken.session_id.as_str()));
                let Some(taken) = taken else {
                    self.error = Some(rust_i18n::t!("app.service.invalid_ack_detail").to_string());
                    return true;
                };
                let depth = taken.queue_depth;
                let Some(text) = taken.text else {
                    // Nothing popped (the service queue was already
                    // empty) and no snapshot follows an empty take:
                    // converge confirmed rows to the depth now.
                    self.truncate_dispatched_to_depth(depth);
                    return true;
                };
                let index = if let Some(entry_id) = taken.entry_id {
                    self.prompt_queue
                        .queued_submissions
                        .iter()
                        .position(|entry| entry.entry_id.as_ref() == Some(&entry_id))
                } else {
                    self.prompt_queue
                        .queued_submissions
                        .iter()
                        .rposition(|entry| entry.acknowledged)
                };
                if let Some(index) = index {
                    let entry = self.prompt_queue.queued_submissions.remove(index);
                    self.transcript.remove(&entry.echo_id);
                    self.retire_pending_dispatch_error_if_row_absent();
                }
                // A concurrent dispatch may have drained more than the
                // pop; converge to the authoritative depth.
                self.truncate_dispatched_to_depth(depth);
                if self.composer_panel.composer.read(cx).value().is_empty() {
                    self.composer_panel.pending_composer_restore = Some(text);
                } else {
                    // A draft arrived during the round trip: retain the
                    // popped text instead of clobbering it.
                    self.submissions.retained_submission = Some(SubmissionDraft {
                        prompt: text,
                        attachments: Vec::new(),
                        echo_id: format!("desktop-user-{}", uuid_like_id()),
                        delivery_uncertain: false,
                    });
                    self.prune_attachment_thumbnails();
                    self.status = rust_i18n::t!("app.composer.draft_restored").to_string();
                }
            }
            protocol::method::TURN_QUEUE_REMOVE => {
                let removed = serde_json::from_value::<protocol::TurnQueueRemoveResult>(result.clone())
                    .ok()
                    .filter(|removed| self.selected_session_id.as_deref() == Some(removed.session_id.as_str()));
                if let Some(removed) = removed {
                    if removed.removed
                        && let Some(entry_id) = &removed.entry_id
                    {
                        self.discard_queued_entries(std::slice::from_ref(entry_id));
                    }
                    self.truncate_dispatched_to_depth(removed.queue_depth);
                }
            }
            protocol::method::TURN_QUEUE_RESUME => {
                if let Ok(status) = serde_json::from_value::<protocol::TurnQueueStatus>(result.clone()) {
                    self.apply_queue_status(status);
                }
            }
            protocol::method::TURN_QUEUE_EDIT => {
                let pending = self.prompt_queue.queue_edit_pending.take();
                let edited = serde_json::from_value::<protocol::TurnQueueEditResult>(result.clone())
                    .ok()
                    .filter(|edited| self.selected_session_id.as_deref() == Some(edited.session_id.as_str()));
                match edited {
                    Some(edited) if edited.edited => {
                        self.truncate_dispatched_to_depth(edited.queue_depth);
                    }
                    _ => {
                        // Stale id or rejected edit: restore the prompt
                        // the service still holds for this row.
                        if let Some((echo_id, original)) = pending
                            && let Some(entry) = self
                                .prompt_queue
                                .queued_submissions
                                .iter_mut()
                                .find(|entry| entry.echo_id == echo_id)
                        {
                            entry.prompt = original;
                        }
                        self.error = Some("The queued prompt could not be updated.".to_string());
                    }
                }
            }
            protocol::method::TURN_STEER => {
                self.prompt_queue.steer_response_pending = false;
                let steered = serde_json::from_value::<protocol::TurnSteerResult>(result.clone())
                    .ok()
                    .filter(|steered| self.selected_session_id.as_deref() == Some(steered.session_id.as_str()));
                match steered {
                    Some(steered) if steered.steered => {
                        // The row stays visible until the runtime's
                        // terminal acknowledgment arrives. Bind the
                        // receipt id to the oldest in-flight row.
                        if let Some(echo_id) = self.prompt_queue.steer_pending.keys().next().cloned() {
                            let _ = self.prompt_queue.steer_pending.insert(echo_id, steered.receipt_id);
                        }
                    }
                    _ => {
                        // Immediate refusal: no receipt is coming, so
                        // release the oldest in-flight row and keep it queued.
                        let message =
                            "Could not steer the prompt (no live turn, or the turn did not reach a steering point in time). It stays queued and will run after this turn."
                                .to_string();
                        if let Some(echo_id) = self.prompt_queue.steer_pending.keys().next().cloned() {
                            let _ = self.prompt_queue.steer_pending.remove(&echo_id);
                            self.show_queued_steer_error(&echo_id, message);
                        } else {
                            self.error = Some(message);
                        }
                    }
                }
                self.steer_acknowledged_submission(cx);
                cx.notify();
            }
            protocol::method::TURN_CANCEL => {
                if let Some(status) = result.get(keys::QUEUE_STATUS)
                    && let Ok(status) = serde_json::from_value::<protocol::TurnQueueStatus>(status.clone())
                {
                    self.apply_queue_status(status);
                }
                self.status = rust_i18n::t!("app.service.cancel_accepted").to_string();
            }
            protocol::method::TURN_UNDO => {
                self.handle_turn_undo_response(result.clone());
            }
            protocol::method::GOAL_EXECUTE => {
                self.apply_goal_execute_response(result.clone(), cx);
            }
            protocol::method::EXEC_FORCE_CANCEL | protocol::method::EXEC_BACKGROUND => {
                self.apply_exec_command_response(method);
            }
            protocol::method::SESSION_QUIT_ASSESSMENT => {
                match serde_json::from_value::<protocol::QuitAssessmentResult>(result.clone()) {
                    Ok(assessment) => self.apply_quit_assessment(assessment, cx),
                    Err(_) => self.fail_quit_assessment(cx),
                }
            }
            _ => return false,
        }
        true
    }
}
