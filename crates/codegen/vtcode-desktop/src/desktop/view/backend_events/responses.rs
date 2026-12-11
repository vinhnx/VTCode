//! Backend `Response` routing: per-method RPC result application.

use super::*;

impl DesktopView {
    #[expect(
        clippy::cognitive_complexity,
        reason = "per-method response router; split per method family"
    )]
    pub(super) fn handle_response(
        &mut self,
        method: String,
        result: Option<Value>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let gate_freed =
            self.session_load.session_request == Some(method.as_str()) && method != protocol::method::SESSION_LOAD;
        if gate_freed {
            self.session_load.session_request = None;
        }
        if let Some(error) = error {
            self.handle_response_error(&method, error, gate_freed, cx);
            return;
        }
        let result = result.unwrap_or(Value::Null);
        match method.as_str() {
            protocol::method::WORKSPACE_REVIEW => {
                match serde_json::from_value::<protocol::WorkspaceReviewResult>(result) {
                    Ok(snapshot) => self.accept_workspace_review(snapshot, cx),
                    Err(_) => self.fail_workspace_review(rust_i18n::t!("app.service.review_invalid").to_string()),
                }
            }
            protocol::method::INITIALIZE => {
                let initialized = serde_json::from_value::<protocol::InitializeResult>(result);
                match initialized {
                    Ok(info) if info.protocol == protocol::PROTOCOL_VERSION => {
                        if valid_slash_command_catalog(&info.slash_commands) {
                            self.composer_panel.slash_commands = info.slash_commands.clone();
                        } else {
                            self.composer_panel.slash_commands.clear();
                            self.error = Some(rust_i18n::t!("app.service.invalid_slash_catalog").to_string());
                        }
                        self.localize_slash_catalog();
                        self.service_info = Some(info);
                        self.status = rust_i18n::t!("app.service.connected_service").to_string();
                        vtcode_commons::startup_trace::record_milestone("desktop_backend_ready");
                        let mut discovery_queued = true;
                        for method in [
                            protocol::method::CONFIG_DISCOVER,
                            protocol::method::CONFIG_SETTINGS_READ,
                            protocol::method::CONFIG_MODELS,
                        ] {
                            if !self.request(method, json!({})) {
                                self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
                                discovery_queued = false;
                                break;
                            }
                        }
                        // The page resets on workspace change in
                        // `prepare_workspace`; discovery re-requests the
                        // current depth either way.
                        let limit = self.session_list.session_list_limit;
                        if discovery_queued && !self.request_session_list(limit) {
                            self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
                            discovery_queued = false;
                        }
                        if discovery_queued {
                            self.request_webmcp_status();
                            self.request_update_status();
                        }
                    }
                    _ => {
                        self.service_info = None;
                        self.backend = None;
                        self.fail_pending_navigation();
                        self.error = Some(rust_i18n::t!("app.service.invalid_init").to_string());
                        self.status = rust_i18n::t!("app.service.init_failed").to_string();
                    }
                }
            }
            protocol::method::CONFIG_DISCOVER => {
                self.configuration = serde_json::from_value::<ConfigurationSnapshot>(result).ok();
                self.sync_cli_theme(cx);
                self.sync_onboarding_with_cli_setup(cx);
                self.restore_workspace_permission(cx);
                if self.credentials_missing() {
                    self.set_provider_auth_error();
                }
            }
            protocol::method::CONFIG_SETTINGS_READ => {
                self.handle_cli_config_read_response(result, cx);
            }
            protocol::method::CONFIG_SETTINGS_WRITE => {
                self.handle_cli_config_write_response(result, cx);
            }
            protocol::method::WORKSPACE_TRUST_UPDATE => {
                self.apply_workspace_trust_response(result, cx);
            }
            protocol::method::CONFIG_OPEN_FILE => {
                self.handle_config_open_file_response(cx);
            }
            protocol::method::CONFIG_SECRET_STORE => {
                self.handle_secret_store_response(result, cx);
            }
            protocol::method::WEBMCP_STATUS | protocol::method::WEBMCP_PAIR | protocol::method::WEBMCP_STOP => {
                let _handled = self.handle_webmcp_response(&method, result, cx);
            }
            protocol::method::UPDATE_STATUS => {
                self.handle_update_status_response(result);
            }
            protocol::method::UPDATE_CHECK => {
                self.handle_update_check_response(result);
            }
            protocol::method::DIAGNOSTICS_CHECKUP => {
                self.handle_diagnostics_checkup_response(result);
            }
            protocol::method::DIAGNOSTICS_APPLY => {
                self.handle_diagnostics_apply_response(result);
            }
            protocol::method::UPDATE_INSTALL => {
                // The response only acknowledges the start; phases
                // arrive on `update/installProgress`. Adopt the echoed
                // state so the UI never lags a rejected install.
                match serde_json::from_value::<protocol::UpdateInstallState>(result) {
                    Ok(state) => self.app_update.update_install_state = state,
                    Err(_) => {
                        self.app_update.update_install_state = protocol::UpdateInstallState::Failed {
                            message: rust_i18n::t!("app.service.invalid_updates").to_string(),
                        };
                    }
                }
            }
            protocol::method::UPDATE_ACKNOWLEDGE => {
                // Enhancement, not a requirement: an older service
                // lacks the method, and the banner already retired
                // itself locally. Apply the echoed snapshot without
                // touching the status-request in-flight flag.
                self.apply_update_status(result);
            }
            protocol::method::CONFIG_MODELS => match serde_json::from_value::<Vec<protocol::ModelInfo>>(result) {
                Ok(models) => self.models = models,
                Err(_) => self.error = Some(rust_i18n::t!("app.service.invalid_catalog").to_string()),
            },
            protocol::method::COMPOSER_RESOURCES => {
                self.composer_panel.resources_loading = false;
                match serde_json::from_value::<Vec<protocol::ComposerResource>>(result) {
                    Ok(resources)
                        if resources.len() <= 192
                            && resources.iter().all(|resource| {
                                protocol::ComposerResource::is_valid_name(&resource.name)
                                    && resource.description.chars().count() <= 400
                            }) =>
                    {
                        self.composer_panel.composer_resources = resources;
                        self.composer_panel.resources_loaded = true;
                    }
                    _ => self.error = Some(rust_i18n::t!("app.service.invalid_resource_catalog").to_string()),
                }
            }
            protocol::method::CONFIG_OPTIONS => match serde_json::from_value::<ConfigurationSnapshot>(result) {
                Ok(snapshot) => {
                    if let Some(choice) = self.pending_permission_choice.take()
                        && snapshot
                            .session_options
                            .as_ref()
                            .is_some_and(|options| options.permission_mode == choice)
                    {
                        self.save_workspace_permission(choice);
                    }
                    // The service restarts the runtime under the same
                    // session id; keep the thread, transcript, and tabs.
                    self.configuration = Some(snapshot);
                    self.status = rust_i18n::t!("app.service.runtime_updated").to_string();
                }
                Err(_) => {
                    self.pending_permission_choice = None;
                    self.backend = None;
                    self.error = Some(rust_i18n::t!("app.service.invalid_runtime").to_string());
                }
            },
            protocol::method::CONFIG_THEME => match serde_json::from_value::<ConfigurationSnapshot>(result) {
                Ok(snapshot) => {
                    let theme = snapshot
                        .shared_ui
                        .as_ref()
                        .map(|preferences| preferences.theme.clone())
                        .filter(|theme| themes::find(theme).is_some());
                    if let Some(theme) = theme {
                        // A theme change leaves the live session
                        // untouched; keep the thread and transcript.
                        self.configuration = Some(snapshot);
                        self.preferences.follow_cli_theme = Some(true);
                        self.apply_theme_state(theme, None, cx);
                        self.status = rust_i18n::t!("app.service.theme_saved").to_string();
                    } else {
                        self.backend = None;
                        self.error = Some(rust_i18n::t!("app.service.unsupported_theme").to_string());
                        self.status = rust_i18n::t!("app.service.theme_failed").to_string();
                    }
                }
                Err(_) => {
                    self.backend = None;
                    self.error = Some(rust_i18n::t!("app.service.invalid_theme").to_string());
                }
            },
            protocol::method::CONFIG_SELECT => match serde_json::from_value::<ConfigurationSnapshot>(result) {
                Ok(snapshot) => {
                    // The service restarted the runtime with the new
                    // provider/model under the same session id; keep the
                    // thread, transcript, and tabs.
                    let model = snapshot.model.clone();
                    self.configuration = Some(snapshot);
                    self.models.clear();
                    let _ = self.request(protocol::method::CONFIG_MODELS, json!({}));
                    self.status = rust_i18n::t!("app.service.switched_model", model = model.as_str()).to_string();
                }
                Err(_) => {
                    self.backend = None;
                    self.error = Some(rust_i18n::t!("app.service.invalid_runtime").to_string());
                }
            },
            protocol::method::STORAGE_SUMMARY => self.apply_storage_summary(result),
            protocol::method::SESSION_RECENT_PROMPTS => self.apply_recent_prompts(result),
            protocol::method::SESSION_DELETE => self.apply_session_delete(result, cx),
            protocol::method::WORKTREE_LIST => self.apply_worktree_list(result),
            protocol::method::WORKTREE_REMOVE => self.apply_worktree_remove(result, cx),
            protocol::method::SESSION_LIST => self.apply_session_list(result, cx),
            protocol::method::SESSION_CREATE => {
                let first_submission = self.submissions.first_submission.take();
                if let Some(session) = serde_json::from_value::<SessionSummary>(result)
                    .ok()
                    .filter(|session| !session.session_id.is_empty())
                {
                    self.selected_session_id = Some(session.session_id.clone());
                    self.ensure_tab(session.session_id.clone());
                    self.session_list.sessions.insert(0, session);
                    // The first draft rides out the reset in a local:
                    // restore its thumbnails, then prune once it lands
                    // in the pending or retained slot.
                    let thumbnails = std::mem::take(&mut self.attachment_panel.attachment_thumbnails);
                    self.reset_session_state();
                    self.attachment_panel.attachment_thumbnails = thumbnails;
                    self.record_current_navigation();
                    self.status = rust_i18n::t!("app.service.session_ready").to_string();
                    if let Some(draft) = first_submission {
                        match self.enqueue_submission(draft, cx) {
                            Ok(()) => self.submissions.pending_first_submission = true,
                            Err(draft) => {
                                self.submissions.retained_submission = Some(draft);
                                self.status = rust_i18n::t!(i18n::COMPOSER_MESSAGE_NOT_SUBMITTED).to_string();
                            }
                        }
                    }
                    self.prune_attachment_thumbnails();
                } else {
                    self.status = rust_i18n::t!("app.service.creation_failed").to_string();
                    self.submissions.retained_submission = first_submission;
                    self.error = Some(rust_i18n::t!("app.service.invalid_session").to_string());
                }
            }
            protocol::method::SESSION_CLOSE => {
                self.refresh_session_options_after_full_access();
                let pending_navigation = self.pending_navigation.take();
                let new_thread = self.session_load.pending_new_thread;
                let closing = self.selected_session_id.clone();
                let preserved = (new_thread || pending_navigation.is_some()).then(|| {
                    (
                        std::mem::take(&mut self.attachment_panel.attachments),
                        std::mem::take(&mut self.attachment_panel.attachment_thumbnails),
                    )
                });
                self.selected_session_id = None;
                if !new_thread
                    && pending_navigation.is_none()
                    && let Some(closing) = closing.as_deref()
                {
                    self.remove_tab(closing);
                }
                self.reset_session_state();
                if let Some((attachments, thumbnails)) = preserved {
                    self.attachment_panel.attachments = attachments;
                    self.attachment_panel.attachment_thumbnails = thumbnails;
                    self.prune_attachment_thumbnails();
                }
                if let Some(pending) = pending_navigation {
                    let _moved = self.navigation_history.navigate_to(pending.target_index);
                } else {
                    self.record_current_navigation();
                }
                self.status = if new_thread || pending_navigation.is_some() {
                    rust_i18n::t!(i18n::SESSION_THREAD_READY).to_string()
                } else {
                    rust_i18n::t!("app.session.closed_new").to_string()
                };
            }
            protocol::method::SESSION_LOAD => {
                self.refresh_session_options_after_full_access();
                self.begin_session_load(result, cx);
            }
            protocol::method::SESSION_HISTORY => self.begin_session_history_page(result, cx),
            protocol::method::SUBAGENT_HISTORY => self.apply_subagent_history(result, cx),
            protocol::method::TURN_SUBMIT => {
                let accepted = serde_json::from_value::<protocol::TurnAccepted>(result)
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
                    return;
                };
                if accepted.queued {
                    if let Some(entry_id) = accepted.entry_id.as_deref()
                        && self.take_early_dispatched_submission(entry_id, cx)
                    {
                        self.try_send_pending_cancel(false);
                        return;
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
                    return;
                }
                // A response for the already started turn can arrive
                // after TurnStarted cleared its immediate submit. A
                // different id proves a queued draft won the idle race.
                if self.submissions.pending_submission.is_none() {
                    // TURN_SUBMIT invalidates WebMCP status before dispatch, and
                    // `promote_oldest_queued_submission` mutates the queue and
                    // transcript on the idle-race path. Either exit below can
                    // follow a real mutation, so keep the invalidation.
                    if self.turn_lifecycle.active_turn_id.as_deref() == Some(accepted.turn_id.as_str())
                        || self.turn_lifecycle.finished_turn_id.as_deref() == Some(accepted.turn_id.as_str())
                        || !self.promote_oldest_queued_submission(cx)
                    {
                        return;
                    }
                    if self.turn_lifecycle.active_turn_id.is_some() {
                        // The prior turn's terminal events are still in transit.
                        return;
                    }
                }
                self.submissions.pending_submission = None;
                self.submissions.pending_first_submission = false;
                self.prune_attachment_thumbnails();
                self.turn_lifecycle.active_turn_id = Some(accepted.turn_id);
                self.running = true;
                self.status = rust_i18n::t!("app.service.running").to_string();
                self.try_send_pending_cancel(false);
            }
            protocol::method::TURN_QUEUE_TAKE_LATEST => {
                self.prompt_queue.take_latest_pending = false;
                let taken = serde_json::from_value::<protocol::TurnQueueTakeLatestResult>(result)
                    .ok()
                    .filter(|taken| self.selected_session_id.as_deref() == Some(taken.session_id.as_str()));
                let Some(taken) = taken else {
                    self.error = Some(rust_i18n::t!("app.service.invalid_ack_detail").to_string());
                    return;
                };
                let depth = taken.queue_depth;
                let Some(text) = taken.text else {
                    // Nothing popped (the service queue was already
                    // empty) and no snapshot follows an empty take:
                    // converge confirmed rows to the depth now.
                    self.truncate_dispatched_to_depth(depth);
                    return;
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
                let removed = serde_json::from_value::<protocol::TurnQueueRemoveResult>(result)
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
            protocol::method::TURN_QUEUE_EDIT => {
                let pending = self.prompt_queue.queue_edit_pending.take();
                let edited = serde_json::from_value::<protocol::TurnQueueEditResult>(result)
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
                let steered = serde_json::from_value::<protocol::TurnSteerResult>(result)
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
                self.handle_turn_undo_response(result);
            }
            protocol::method::GOAL_EXECUTE => {
                self.apply_goal_execute_response(result, cx);
            }
            protocol::method::EXEC_FORCE_CANCEL | protocol::method::EXEC_BACKGROUND => {
                self.apply_exec_command_response(method.as_str());
            }
            _ => {}
        }
        if gate_freed {
            // The freed gate may unblock a waiting workspace
            // handoff; a no-op unless one is armed and the list
            // landed. Runs after handling so status and error
            // settle before the retried load overwrites them.
            self.continue_pending_workspace_navigation(cx);
        }
    }
}
