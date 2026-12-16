//! Backend-event dispatch: response routing, lifecycle, and interaction intake.
use super::*;
impl DesktopView {
    /// Test entry point: dispatches an event without needing the change signal.
    /// Production goes through [`Self::handle_backend_event_tracked`] so the
    /// drain can skip a window invalidation when nothing actually changed.
    #[cfg(test)]
    pub(in super::super) fn handle_backend_event(&mut self, event: BackendEvent, cx: &mut Context<Self>) {
        let _ = self.handle_backend_event_tracked(event, cx);
    }

    pub(super) fn handle_backend_event_tracked(&mut self, event: BackendEvent, cx: &mut Context<Self>) -> bool {
        if let BackendEvent::Response { method, .. } = &event
            && matches!(
                method.as_str(),
                protocol::method::SESSION_CREATE
                    | protocol::method::SESSION_LOAD
                    | protocol::method::SESSION_CLOSE
                    | protocol::method::CONFIG_SELECT
                    | protocol::method::CONFIG_OPTIONS
                    | protocol::method::CONFIG_THEME
                    | protocol::method::CONFIG_SETTINGS_WRITE
                    | protocol::method::WORKSPACE_TRUST_UPDATE
                    | protocol::method::CONFIG_SECRET_STORE
                    | protocol::method::TURN_SUBMIT
            )
        {
            self.invalidate_webmcp_status();
        }
        match event {
            BackendEvent::TurnBlockedByStartupInteraction { session_id } => {
                if self.selected_session_id.as_deref() != Some(session_id.as_str())
                    || self.submissions.pending_submission.is_none()
                {
                    return false;
                }
                self.invalidate_webmcp_status();
                let retry = self.submissions.pending_first_submission && !self.turn_lifecycle.cancel_requested;
                self.submissions.pending_first_submission = false;
                self.running = false;
                self.drop_armed_running_switch();
                self.turn_lifecycle.cancel_requested = false;
                self.turn_lifecycle.cancel_request_sent = false;
                if retry {
                    if let Some(draft) = self.submissions.pending_submission.take() {
                        self.transcript.remove(&draft.echo_id);
                        self.submissions.first_submission = Some(draft);
                        self.status = rust_i18n::t!("app.service.startup_wait").to_string();
                    }
                } else {
                    self.recover_pending_submission(false);
                    self.error = Some(rust_i18n::t!("app.service.startup_question").to_string());
                    self.status = rust_i18n::t!(i18n::COMPOSER_MESSAGE_NOT_SUBMITTED).to_string();
                }
            }
            BackendEvent::InteractionResponded { identity, error } => {
                if self.interaction_panel.pending_interaction_response.as_deref()
                    != Some(identity.interaction_id.as_str())
                    || !self.interaction_panel.interaction.as_ref().is_some_and(|interaction| {
                        interaction.interaction_id == identity.interaction_id
                            && interaction.session_id == identity.session_id
                            && interaction.turn_id == identity.turn_id
                    })
                {
                    return false;
                }
                if let Some(error) = error {
                    self.interaction_panel.pending_interaction_response = None;
                    self.interaction_panel.interaction_edit_pending = false;
                    self.error = Some(error);
                    self.status = rust_i18n::t!("app.service.decision_rejected").to_string();
                } else if self.interaction_panel.interaction_edit_pending {
                    // The service accepted the edit signal and will re-show
                    // the approval after the editor closes. Keep the pending
                    // lock so the panel stays on the editing copy instead of
                    // flashing away mid-edit.
                    self.status = rust_i18n::t!("app.interaction.editing_plan").to_string();
                } else {
                    self.interaction_panel.pending_interaction_response = None;
                    self.clear_pending_interaction();
                    self.invalidate_webmcp_status();
                    self.clear_error();
                    self.status = if identity.cancelled {
                        rust_i18n::t!("app.service.interaction_cancelled").to_string()
                    } else {
                        rust_i18n::t!("app.service.decision_accepted").to_string()
                    };
                    if identity.turn_id == protocol::SESSION_START_TURN_ID
                        && self.selected_session_id.as_deref() == Some(identity.session_id.as_str())
                        && self.session_load.session_request.is_none()
                        && let Some(draft) = self.submissions.first_submission.take()
                    {
                        match self.enqueue_submission(draft, cx) {
                            Ok(()) => {}
                            Err(draft) => {
                                self.submissions.retained_submission = Some(draft);
                                self.status = rust_i18n::t!(i18n::COMPOSER_MESSAGE_NOT_SUBMITTED).to_string();
                            }
                        }
                    }
                }
            }
            BackendEvent::Response { method, result, error } => {
                self.handle_response(method, result, error, cx);
            }
            BackendEvent::WorkspaceReviewResponse { request_id, result, error } => {
                if self
                    .review_screen
                    .workspace_review
                    .as_ref()
                    .is_some_and(|review| review.pending && review.request_id == request_id)
                {
                    if let Some(error) = error {
                        self.fail_workspace_review(error);
                    } else if let Ok(snapshot) =
                        serde_json::from_value::<protocol::WorkspaceReviewResult>(result.unwrap_or(Value::Null))
                    {
                        if self.review_screen.workspace_review.as_ref().is_some_and(|review| {
                            review.request_id == snapshot.request_id && review.workspace == snapshot.workspace
                        }) {
                            self.accept_workspace_review(snapshot, cx);
                        } else {
                            self.fail_workspace_review(rust_i18n::t!("app.service.review_invalid").to_string());
                        }
                    } else {
                        self.fail_workspace_review(rust_i18n::t!("app.service.review_invalid").to_string());
                    }
                    cx.notify();
                }
            }
            BackendEvent::SessionHistoryResponse { request_id, result, error } => {
                if self.session_load.history_page_request_id.as_deref() != Some(request_id.as_str()) {
                    return false;
                }
                if let Some(error) = error {
                    self.fail_history_page(error, cx);
                } else if let Some(result) = result {
                    self.begin_session_history_page(result, cx);
                } else {
                    self.fail_history_page(rust_i18n::t!("app.service.empty_history").to_string(), cx);
                }
            }
            BackendEvent::SessionOutputResponse { request_id, result, error } => {
                if self.handle_viewer_output_response(&request_id, result.clone(), error.clone(), cx) {
                    return true;
                }
                if self
                    .session_load
                    .output_page_pending
                    .as_ref()
                    .map(|pending| pending.request_id.as_str())
                    != Some(request_id.as_str())
                {
                    return false;
                }
                if error.is_some() {
                    self.fail_output_page(cx);
                } else if let Some(result) = result {
                    self.begin_session_output_page(result, cx);
                } else {
                    self.fail_output_page(cx);
                }
            }
            BackendEvent::McpAppResponse { request_id, result, error } => {
                if !self.resource_previews.mcp_app_pending.contains_key(request_id.as_str()) {
                    return false;
                }
                if error.is_some() {
                    self.fail_mcp_app_preview(request_id.as_str(), cx);
                } else if let Some(result) = result {
                    self.begin_mcp_app_preview(result, cx);
                } else {
                    self.fail_mcp_app_preview(request_id.as_str(), cx);
                }
            }
            BackendEvent::ComputerPreviewResponse { request_id, result, error } => {
                if !self
                    .resource_previews
                    .computer_preview_pending
                    .contains_key(request_id.as_str())
                {
                    return false;
                }
                if error.is_some() {
                    self.fail_computer_preview(request_id.as_str(), cx);
                } else if let Some(result) = result {
                    self.begin_computer_preview(result, cx);
                } else {
                    self.fail_computer_preview(request_id.as_str(), cx);
                }
            }
            BackendEvent::ThreadEvent(notification) => {
                if !self.notification_matches(&notification.session_id, notification.turn_id.as_deref()) {
                    return false;
                }
                // Deliberately falls through to the conservative `true`: a
                // tool-output delta also feeds the read-only terminal monitor,
                // whose grid has no shell pump and relies on this repaint.
                let was_running = self.running;
                self.handle_thread_event(notification);
                if was_running != self.running {
                    self.invalidate_webmcp_status();
                }
                if was_running && !self.running {
                    self.drain_armed_running_switch(cx);
                }
                self.refresh_selected_change(cx);
                self.handle_cancel_state_after_turn_event();
            }
            BackendEvent::PrimaryAgentChanged(notification) => {
                if self.selected_session_id.as_deref() != Some(notification.session_id.as_str()) {
                    return false;
                }
                self.active_primary_agent_display = notification
                    .display_name
                    .filter(|name| !name.trim().is_empty())
                    .map(|display_name| ActivePrimaryAgentDisplay {
                        session_id: notification.session_id,
                        display_name,
                    });
            }
            BackendEvent::Interaction(interaction) => {
                if self.selected_session_id.as_deref() != Some(interaction.session_id.as_str())
                    || (interaction.turn_id != protocol::SESSION_START_TURN_ID
                        && !self.notification_matches(&interaction.session_id, Some(&interaction.turn_id)))
                    || self
                        .interaction_panel
                        .interaction
                        .as_ref()
                        .is_some_and(|current| current.interaction_id == interaction.interaction_id)
                {
                    return false;
                }
                self.interaction_panel.interaction_choice_ids =
                    interaction.steps.iter().map(|step| step.selected_choice_id.clone()).collect();
                if self.interaction_panel.interaction_choice_ids.is_empty() {
                    self.interaction_panel.interaction_choice_ids =
                        interaction.selected_choice_ids.iter().cloned().map(Some).collect();
                }
                self.interaction_panel.interaction_choice_groups =
                    interaction.steps.iter().map(|step| step.selected_choice_ids.clone()).collect();
                self.interaction_panel.interaction_answer_texts = vec![None; interaction.steps.len()];
                self.interaction_panel.interaction_step_index = 0;
                self.interaction_panel.interaction_immediate_choice_id = None;
                self.interaction_panel.interaction_plan_expanded = false;
                // A new interaction renders fresh content in the shared scroll
                // region; a stale offset from the previous prompt would open
                // it mid-list.
                self.interaction_panel.interaction_scroll.set_offset(point(px(0.), px(0.)));
                self.interaction_panel.pending_interaction_response = None;
                self.interaction_panel.interaction_edit_pending = false;
                self.interaction_panel.interaction = Some(interaction);
                self.reset_hidden_inspector_tab_if_stranded();
                self.invalidate_webmcp_status();
                self.status = rust_i18n::t!("app.service.awaiting_decision").to_string();
            }
            BackendEvent::UiProgress(progress) => return self.handle_ui_progress(progress, cx),
            BackendEvent::Subagents(changed) => return self.handle_subagents_changed(changed, cx),
            BackendEvent::UpdateInstallProgress(state) => {
                // Download ticks are frequent and often identical; only a real
                // phase change may dirty the whole window (FPS/INV lesson).
                let changed = self.app_update.update_install_state != state;
                if changed {
                    self.handle_update_install_progress(state);
                    cx.notify();
                }
                return changed;
            }
            BackendEvent::TurnQueueStatus(status) => {
                let Ok(snapshot) = serde_json::from_value::<protocol::TurnQueueStatus>(status) else {
                    return false;
                };
                self.apply_queue_status(snapshot);
            }
            BackendEvent::TurnSteerResult(result) => {
                let Ok(outcome) = serde_json::from_value::<protocol::TurnSteerResultNotification>(result) else {
                    return false;
                };
                self.apply_queued_steer_result(outcome, cx);
            }
            BackendEvent::TurnStatus(status) => self.handle_turn_status(status),
            BackendEvent::Exited { status, authentication_required } => {
                self.cancel_session_load_task();
                self.interrupt_cli_config_write();
                self.interrupt_secret_save();
                self.interrupt_armed_running_switch();
                self.interrupt_quit_confirm();
                self.interrupt_output_requests(cx);
                self.reset_webmcp_state(Some(webmcp::WebmcpNotice::Disconnected));
                self.reset_update_state_on_disconnect();
                self.fail_workspace_review(rust_i18n::t!("app.service.review_exited").to_string());
                self.clear_pending_interaction();
                self.session_load.session_request = None;
                self.session_load.pending_new_thread = false;
                if let Some(draft) = self.submissions.first_submission.take() {
                    self.submissions.retained_submission = Some(draft);
                }
                self.recover_pending_submission(true);
                self.backend = None;
                self.running = false;
                self.ui_progress_active = false;
                self.background_activity_count = 0;
                self.tracker_snapshot = None;
                self.set_goal_snapshot(None);
                self.goal_bar.goal_expanded = false;
                self.goal_bar.goal_notified = None;
                self.reset_hidden_inspector_tab_if_stranded();
                self.turn_lifecycle.active_turn_id = None;
                self.turn_lifecycle.cancel_requested = false;
                self.turn_lifecycle.cancel_request_sent = false;
                self.clear_queue_state();
                if self.pending_workspace.is_none() {
                    self.fail_pending_navigation();
                }
                if let Some(workspace) = self.pending_workspace.take() {
                    self.start_workspace(workspace, cx);
                } else if authentication_required {
                    self.status = rust_i18n::t!("app.service.credentials_required").to_string();
                    let authentication_error = rust_i18n::t!(
                        "app.service.authentication_failed",
                        detail = service_reconnect_guidance(self.submissions.retained_submission.is_some())
                    )
                    .to_string();
                    self.error = Some(match self.error.take() {
                        Some(error) => format!("{error}\n\n{authentication_error}"),
                        None => authentication_error,
                    });
                } else {
                    self.status = match status {
                        Some(code) => rust_i18n::t!("app.service.exited_code", code = code).to_string(),
                        None => rust_i18n::t!("app.service.exited").to_string(),
                    };
                    let reconnect_error = rust_i18n::t!(
                        "app.service.disconnected_detail",
                        detail = service_reconnect_guidance(self.submissions.retained_submission.is_some())
                    )
                    .to_string();
                    self.error = Some(match self.error.take() {
                        Some(error) => format!("{error}\n\n{reconnect_error}"),
                        None => reconnect_error,
                    });
                }
            }
            BackendEvent::LaunchFailed(error) => {
                self.cancel_session_load_task();
                self.interrupt_output_requests(cx);
                self.reset_webmcp_state(Some(webmcp::WebmcpNotice::Disconnected));
                self.reset_update_state_on_disconnect();
                self.fail_workspace_review(rust_i18n::t!("app.service.review_no_start").to_string());
                self.clear_pending_interaction();
                self.session_load.session_request = None;
                self.session_load.pending_new_thread = false;
                if let Some(draft) = self.submissions.first_submission.take() {
                    self.submissions.retained_submission = Some(draft);
                }
                self.recover_pending_submission(true);
                self.report_service_launch_failure(error);
                self.interrupt_cli_config_write();
                self.interrupt_armed_running_switch();
                self.interrupt_quit_confirm();
                self.backend = None;
                self.running = false;
                self.ui_progress_active = false;
                self.background_activity_count = 0;
                self.tracker_snapshot = None;
                self.set_goal_snapshot(None);
                self.goal_bar.goal_expanded = false;
                self.goal_bar.goal_notified = None;
                self.reset_hidden_inspector_tab_if_stranded();
                self.turn_lifecycle.cancel_requested = false;
                self.turn_lifecycle.cancel_request_sent = false;
                self.clear_queue_state();
            }
        }
        // Conservatively assume every other arm mutated view state. Unknown or
        // newly added events must never produce a stale UI; only the proven
        // no-op guards above report `false`.
        true
    }
}
