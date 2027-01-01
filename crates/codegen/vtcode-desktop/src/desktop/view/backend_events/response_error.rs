//! Response-error routing: how a failed backend request is surfaced.
//!
//! Each method owns its own failure surface (a pane-level error, a
//! silent acknowledgement, or the generic banner); the routing here keeps
//! that decision in one place instead of inside the response dispatcher.

use super::*;

impl DesktopView {
    /// Route a failed backend response.
    ///
    /// `gate_freed` says the request already released the transition gate,
    /// so a waiting handoff may resume once the error state is settled.
    pub(super) fn handle_response_error(
        &mut self,
        method: &str,
        error: String,
        gate_freed: bool,
        cx: &mut Context<Self>,
    ) {
        if method == protocol::method::BROWSER_RESPOND {
            // The service no longer waits for this answer: the turn is over.
            return;
        }
        if method == protocol::method::SESSION_QUIT_ASSESSMENT {
            self.fail_quit_assessment(cx);
            return;
        }
        if method == protocol::method::SESSION_HISTORY {
            self.fail_history_page(error, cx);
            return;
        }
        if self.session_load.session_request == Some(method) {
            self.session_load.session_request = None;
        }
        if matches!(
            method,
            protocol::method::INITIALIZE
                | protocol::method::SESSION_LIST
                | protocol::method::SESSION_LOAD
                | protocol::method::SESSION_CLOSE
        ) {
            self.fail_pending_navigation();
        }
        if matches!(method, protocol::method::INITIALIZE | protocol::method::SESSION_LIST) {
            self.session_list.session_list_failed = true;
        }
        if method == protocol::method::CONFIG_OPTIONS {
            self.pending_permission_choice = None;
        }
        if method == protocol::method::TURN_QUEUE_CLEAR {
            self.clear_queue_by_row(cx);
            return;
        }
        if method == protocol::method::COMPOSER_RESOURCES {
            self.composer_panel.resources_loading = false;
        }
        if method == protocol::method::CONFIG_SETTINGS_WRITE {
            self.config_page.config_write_pending = false;
            self.config_page.config_editor_error = Some(error.clone());
        }
        if method == protocol::method::WORKSPACE_TRUST_UPDATE {
            self.fail_workspace_trust(error, cx);
            return;
        }
        if method == protocol::method::DIAGNOSTICS_CHECKUP || method == protocol::method::DIAGNOSTICS_APPLY {
            // Surface in the group and re-enable its buttons; fall through
            // for the generic banner and transition-gate continuation.
            self.diagnostics_panel.diagnostics_pending = false;
            self.diagnostics_panel.diagnostics_notice = Some(error.clone());
        }
        if method == protocol::method::CONFIG_SECRET_STORE {
            // Form-scoped: the inline error carries it; the
            // generic banner would duplicate it away from the field.
            self.handle_secret_store_error(error.clone(), cx);
            return;
        }
        if method == protocol::method::STORAGE_SUMMARY || method == protocol::method::SESSION_DELETE {
            self.fail_storage_summary(error.clone(), cx);
            return;
        }
        if method == protocol::method::SESSION_RECENT_PROMPTS {
            // Enhancement, not a requirement: older services lack
            // the method, and the live thread still searches fine.
            self.palette_panel.recent_prompts_loading = false;
            return;
        }
        if method == protocol::method::WORKTREE_LIST || method == protocol::method::WORKTREE_REMOVE {
            self.fail_storage_worktrees(error.clone(), cx);
            return;
        }
        if method == protocol::method::UPDATE_ACKNOWLEDGE {
            // Enhancement, not a requirement: an older service
            // lacks the method, and the local banner already
            // retired itself. Never banner for bookkeeping.
            return;
        }
        if method == protocol::method::UPDATE_CHECK && self.app_update.update_backfill_in_flight {
            // Best-effort backfill, never user-visible: an offline
            // launch must not paint an error for a quiet refresh.
            self.app_update.update_request_pending = false;
            self.app_update.update_backfill_in_flight = false;
            return;
        }
        if method == protocol::method::UPDATE_STATUS || method == protocol::method::UPDATE_CHECK {
            self.app_update.update_request_pending = false;
        }
        if method == protocol::method::UPDATE_INSTALL {
            // A rejected install must not leave the UI showing an
            // in-flight download; report the failure instead and
            // skip the generic banner below, which would repeat
            // the raw error the row already sanitizes.
            self.app_update.update_install_state = protocol::UpdateInstallState::Failed {
                message: rust_i18n::t!("app.service.invalid_updates").to_string(),
            };
            return;
        }
        if method == protocol::method::WORKSPACE_REVIEW {
            self.fail_workspace_review(error);
            return;
        }
        if method == protocol::method::TURN_UNDO {
            self.clear_pending_turn_undos();
        }
        if method == protocol::method::INITIALIZE {
            self.backend = None;
        }
        if method == protocol::method::SESSION_CREATE
            && let Some(draft) = self.submissions.first_submission.take()
        {
            self.submissions.retained_submission = Some(draft);
        }
        self.error = Some(error);
        if method == protocol::method::TURN_SUBMIT {
            let had_pending = self.submissions.pending_submission.is_some();
            self.recover_pending_submission(false);
            if had_pending {
                self.running = false;
                self.turn_lifecycle.cancel_requested = false;
                self.turn_lifecycle.cancel_request_sent = false;
                self.drop_armed_running_switch();
            } else if let Some(index) = self
                .prompt_queue
                .queued_submissions
                .iter()
                .position(|entry| !entry.acknowledged)
            {
                // The failed submit is the oldest unconfirmed
                // queued entry (FIFO); the running turn it waited
                // on is untouched.
                let entry = self.prompt_queue.queued_submissions.remove(index);
                self.transcript.remove(&entry.echo_id);
                self.submissions.retain_refused(SubmissionDraft {
                    prompt: entry.prompt,
                    attachments: entry.attachments,
                    echo_id: entry.echo_id,
                    delivery_uncertain: false,
                });
            }
        } else if method == protocol::method::TURN_CANCEL {
            self.turn_lifecycle.cancel_request_sent = false;
            // The service is authoritative: if it rejects a cancel
            // for our live turn, our running state is stale (e.g. a
            // dropped terminal event) — reconcile instead of
            // spinning forever. Correlated against the last-sent
            // turn so a late error cannot clear a newer turn.
            let stale = matches!(
                (&self.turn_lifecycle.cancel_sent_turn_id, &self.turn_lifecycle.active_turn_id),
                (Some(sent), Some(active)) if sent == active
            );
            if stale && let Some(message) = self.error.clone() {
                let was_running = self.running;
                self.finish_unverified_turn(&message, None);
                if was_running {
                    self.drain_armed_running_switch(cx);
                }
            }
        } else if method == protocol::method::TURN_QUEUE_TAKE_LATEST {
            self.prompt_queue.take_latest_pending = false;
        } else if method == protocol::method::TURN_STEER {
            // Leave the row queued: a rejected steer must not lose the prompt.
            // Release both halves of the single-flight gate so later steers and
            // take-latest are not blocked forever by this failed RPC.
            self.prompt_queue.steer_response_pending = false;
            if let Some(echo_id) = self.prompt_queue.steer_pending.keys().next().cloned() {
                let _ = self.prompt_queue.steer_pending.remove(&echo_id);
            }
            self.steer_acknowledged_submission(cx);
        } else if method == protocol::method::TURN_QUEUE_EDIT {
            // Restore the pre-edit prompt the service still holds.
            if let Some((echo_id, original)) = self.prompt_queue.queue_edit_pending.take()
                && let Some(entry) = self
                    .prompt_queue
                    .queued_submissions
                    .iter_mut()
                    .find(|entry| entry.echo_id == echo_id)
            {
                entry.prompt = original;
            }
        }
        // A busy thread is actionable, not generic: surface the close-and-reload /
        // fork remedy in the status line too, so it survives banner dismissal.
        // Detection shares the service's marker so the two cannot drift.
        self.status = if method == protocol::method::SESSION_LOAD
            && let Some(message) = self.error.as_deref()
            && protocol::is_session_busy_message(message)
        {
            message.to_owned()
        } else {
            rust_i18n::t!("app.service.request_failed").to_string()
        };
        if matches!(method, protocol::method::INITIALIZE | protocol::method::SESSION_LOAD) {
            self.abandon_opening(cx);
        }
        if gate_freed {
            // A failed request still frees the transition gate:
            // retry a waiting handoff now that error state is
            // settled. Fatal errors already cleared pending, so
            // this only proceeds for survivable ones.
            self.continue_pending_workspace_navigation(cx);
        }
    }
}
