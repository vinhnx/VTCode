//! Backend event intake: drain loop, dispatch, thread-event projection.

use super::super::notifications::BackgroundAgentActivity;
use super::*;

impl DesktopView {
    pub(super) fn drain_events(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.session_load.session_load_task.is_some() {
            return false;
        }
        let mut changed = self.restore_parked_answer(window, cx);
        let mut processed = 0;
        let mut pending_item_update = None;
        let mut pending_plan_delta = None;
        let lane = self.lanes.shown();
        // A returning thread catches up in as few frames as it can.
        let limit = self
            .lanes
            .replay
            .len()
            .clamp(MAX_UI_EVENTS_PER_TICK, MAX_REPLAY_EVENTS_PER_TICK);
        for _ in 0..limit {
            match self.next_event() {
                Ok(event) => {
                    processed += 1;
                    // Receipt alone is not a change: the handler reports
                    // whether it actually mutated view state.
                    // Consecutive plan deltas for one row fold into a single
                    // append: each unbatched delta re-copies the row's full
                    // text, so a 64-delta tick on a long plan copies MiBs.
                    let folded = pending_plan_delta
                        .as_mut()
                        .is_some_and(|pending| fold_plan_delta(pending, &event));
                    if folded {
                        continue;
                    }
                    if let Some(pending) = pending_plan_delta.take() {
                        changed |= self.process_drained_event(pending, window, cx);
                    }
                    if pending_item_update
                        .as_ref()
                        .is_some_and(|pending| can_coalesce_item_updates(pending, &event))
                    {
                        // Snapshot updates can skip intermediate renders.
                        // Delta-bearing output updates are excluded by the
                        // coalescing predicate.
                        pending_item_update = Some(event);
                        continue;
                    }
                    if let Some(pending) = pending_item_update.take() {
                        changed |= self.process_drained_event(pending, window, cx);
                    }
                    if event_signals::is_plan_delta_event(&event) {
                        pending_plan_delta = Some(event);
                    } else if event_signals::is_item_update_event(&event) {
                        pending_item_update = Some(event);
                    } else {
                        changed |= self.process_drained_event(event, window, cx);
                    }
                    if self.session_load.session_load_task.is_some() || self.lanes.shown() != lane {
                        break;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if let Some(pending) = pending_plan_delta.take() {
                        let _ = self.process_drained_event(pending, window, cx);
                    }
                    if let Some(pending) = pending_item_update.take() {
                        // The disconnect path below dirties the view anyway.
                        let _ = self.process_drained_event(pending, window, cx);
                    }
                    self.cancel_session_load_task();
                    self.settle_lost_answers(lane, cx);
                    self.interrupt_armed_running_switch();
                    self.interrupt_quit_confirm();
                    self.interrupt_output_requests(cx);
                    self.backend = None;
                    self.clear_pending_interaction();
                    self.activity.clear_session();
                    self.clear_pending_turn_undos();
                    self.question_answer.update(cx, |state, cx| state.set_value("", window, cx));
                    self.interrupt_review_requests(&rust_i18n::t!("app.service.review_disconnected"));
                    self.running = false;
                    self.clear_queue_state();
                    self.status = rust_i18n::t!("app.service.disconnected").to_string();
                    self.abandon_opening(cx);
                    changed = true;
                    break;
                }
            }
        }
        if let Some(pending) = pending_plan_delta {
            changed |= self.process_drained_event(pending, window, cx);
        }
        if let Some(pending) = pending_item_update {
            changed |= self.process_drained_event(pending, window, cx);
        }
        self.lanes.replay_clock = None;
        // The turn may have ended, or the service may be gone.
        changed |= self.end_stale_web_control();
        if changed {
            cx.notify();
        }
        self.session_load.session_load_task.is_none() && processed == limit
    }

    /// The oldest waiting event: what arrived while the thread was parked
    /// comes before what its service sends now.
    fn next_event(&mut self) -> Result<BackendEvent, TryRecvError> {
        match self.lanes.replay.pop_front() {
            Some(received) => {
                self.lanes.replay_clock = Some(received.at);
                Ok(received.event)
            }
            None => {
                self.lanes.replay_clock = None;
                self.event_rx.try_recv()
            }
        }
    }

    /// Fill the answer field again for a question whose thread was parked.
    fn restore_parked_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(answer) = self.interaction_panel.parked_answer.take() else {
            return false;
        };
        let step = self
            .interaction_panel
            .interaction
            .as_ref()
            .and_then(|interaction| interaction.steps.get(self.interaction_panel.interaction_step_index).cloned());
        if let Some(step) = step {
            self.apply_question_answer_step(&step, answer, window, cx);
        }
        true
    }

    /// Returns whether processing this event changed view state, so the drain
    /// can skip a whole-window invalidation for events that did nothing.
    fn process_drained_event(&mut self, event: BackendEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let BackendEvent::TaskResponse { request, result, error } = event {
            return self.handle_task_response(request, result, error, window, cx);
        }
        if let BackendEvent::Browser(request) = event {
            self.handle_browser_request(request, window, cx);
            return false;
        }
        self.lanes.shown_answered(&event);
        let accepted_decision = matches!(&event,
            BackendEvent::InteractionResponded { identity, error: None }
                if self.interaction_panel.pending_interaction_response.as_deref() == Some(identity.interaction_id.as_str()))
            && self.interaction_panel.interaction_focus.contains_focused(window, cx);
        let new_interaction = matches!(&event, BackendEvent::Interaction(_));
        let previous_interaction_id = new_interaction
            .then(|| {
                self.interaction_panel
                    .interaction
                    .as_ref()
                    .map(|interaction| interaction.interaction_id.clone())
            })
            .flatten();
        // What happened while the thread was parked was announced then.
        if self.lanes.replay_clock.is_none() {
            self.notify_agent_activity(&event, window, cx);
        }
        self.notify_turn_undo(&event, window, cx);
        self.maybe_notify_update_available(&event, window, cx);
        // First sight of unseen release notes auto-opens the what's-new
        // dialog. Captured before the handler applies the snapshot; only a
        // successful launch-path status refresh can trigger it, never a
        // manual check or a failed response.
        let update_status_refresh = matches!(
            &event,
            BackendEvent::Response { method, result: Some(_), error: None }
                if method == protocol::method::UPDATE_STATUS
        );
        let config_discover_refresh = matches!(
            &event,
            BackendEvent::Response { method, result: Some(_), error: None }
                if method == protocol::method::CONFIG_DISCOVER
        );
        let session_created = matches!(
            &event,
            BackendEvent::Response { method, result: Some(_), error: None }
                if method == protocol::method::SESSION_CREATE
        );
        let was_running = self.running;
        let mut changed = self.handle_backend_event_tracked(event, cx);
        if session_created {
            self.keep_page_of_new_session(window, cx);
        }
        self.follow_live_output(cx);
        if was_running && !self.running {
            self.workspace_disk_changed(cx);
        }
        if update_status_refresh {
            self.maybe_autoshow_release_notes(window, cx);
            changed = true;
        }
        if config_discover_refresh {
            // Workspace trust is security-critical, so it owns the first modal
            // slot; the skills card retries from the trust dialog's close path.
            self.maybe_open_workspace_trust_consent(window, cx);
            self.maybe_open_skills_consent(window, cx);
            changed = true;
        }
        if let Some(text) = self.composer_panel.pending_composer_restore.take() {
            self.replace_composer_text(text, window, cx);
            self.reset_history_recall();
            self.status = rust_i18n::t!("app.composer.draft_restored").to_string();
            changed = true;
        }
        let interaction_replaced = new_interaction
            && previous_interaction_id.as_deref()
                != self
                    .interaction_panel
                    .interaction
                    .as_ref()
                    .map(|interaction| interaction.interaction_id.as_str());
        if (self.interaction_panel.interaction.is_none() || interaction_replaced)
            && !self.question_answer.read(cx).value().is_empty()
        {
            self.question_answer.update(cx, |state, cx| state.set_value("", window, cx));
        }
        if interaction_replaced
            && let Some(step) = self
                .interaction_panel
                .interaction
                .as_ref()
                .and_then(|interaction| interaction.steps.first().cloned())
        {
            // First visible step owns the answer field's presentation initial
            // value; later steps re-apply it in `show_interaction_step`.
            let answer = step.freeform_default.clone().unwrap_or_default();
            self.apply_question_answer_step(&step, answer, window, cx);
        }
        let overlay_open =
            self.current_route() != Route::Workspace || self.palette_panel.palette.is_some() || self.modal_open();
        // Digits commit an approval, so focus never jumps out from under
        // someone typing in the pane: a shell, a filter, or a file name.
        if interaction_replaced && !overlay_open && !self.side_pane_contains_focus(window, cx) {
            self.show_interaction(window, cx);
        }
        if accepted_decision && self.interaction_panel.interaction.is_none() && !overlay_open {
            self.focus_composer(window, cx);
        }
        changed
    }

    /// Bring the pending request into view and focus the control that answers
    /// it.
    pub(super) fn show_interaction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.uncover_conversation(window, cx);
        if self.interaction_panel.interaction.as_ref().is_some_and(|interaction| {
            interaction.kind == protocol::InteractionKind::Question
                && interaction.steps.first().is_some_and(|step| step.allow_freeform)
        }) {
            self.question_answer.read(cx).focus_handle(cx).focus(window, cx);
        } else if self.composer_panel.composer.read(cx).value().trim().is_empty() {
            // Digit shortcuts commit approval choices, so a pending draft
            // keeps focus: keystrokes mid-sentence must not become grants.
            self.interaction_panel.interaction_focus.focus(window, cx);
        } else {
            self.focus_composer(window, cx);
        }
    }

    fn notify_agent_activity(&self, event: &BackendEvent, window: &mut Window, cx: &mut Context<Self>) {
        let activity = match event {
            BackendEvent::ThreadEvent(notification) => {
                if self.selected_session_id.as_deref() != Some(notification.session_id.as_str())
                    || !self.running
                    || !notification
                        .turn_id
                        .as_deref()
                        .is_some_and(|turn_id| self.turn_lifecycle.active_turn_id.as_deref() == Some(turn_id))
                    || !self.notification_matches(&notification.session_id, notification.turn_id.as_deref())
                {
                    return;
                }
                let target = NotificationTarget::Thread { session_id: notification.session_id.clone() };
                let key = format!(
                    "thread:{}:{}",
                    notification.session_id,
                    notification.turn_id.as_deref().unwrap_or_default()
                );
                match notification.event.event() {
                    vtcode_exec_events::ThreadEvent::TurnCompleted(_) => {
                        Some((BackgroundAgentActivity::Completed, target, key))
                    }
                    vtcode_exec_events::ThreadEvent::TurnFailed(_)
                    | vtcode_exec_events::ThreadEvent::TurnBlocked(_) => {
                        Some((BackgroundAgentActivity::NeedsAttention, target, key))
                    }
                    _ => None,
                }
            }
            BackendEvent::Interaction(interaction) => {
                let current_turn = interaction.turn_id == protocol::SESSION_START_TURN_ID
                    || (self.running
                        && self.turn_lifecycle.active_turn_id.as_deref() == Some(interaction.turn_id.as_str())
                        && self.notification_matches(&interaction.session_id, Some(&interaction.turn_id)));
                if self.selected_session_id.as_deref() != Some(interaction.session_id.as_str())
                    || !current_turn
                    || self
                        .interaction_panel
                        .interaction
                        .as_ref()
                        .is_some_and(|current| current.interaction_id == interaction.interaction_id)
                {
                    return;
                }
                Some((
                    super::super::notifications::activity_for_interaction_kind(interaction.kind),
                    NotificationTarget::Interaction {
                        session_id: interaction.session_id.clone(),
                        interaction_id: interaction.interaction_id.clone(),
                    },
                    format!("interaction:{}", interaction.interaction_id),
                ))
            }
            // The transport reports its terminal state before the channel
            // drops, so these fire exactly once per disconnect. Intentional
            // restarts (workspace switch, settings reload) carry a pending
            // workspace and clean exits need no banner; `backend.is_some()`
            // collapses a LaunchFailed+Exited pair into one banner because the
            // first handler clears the backend before the second arrives.
            BackendEvent::Exited { status, .. }
                if self.backend.is_some() && self.pending_workspace.is_none() && *status != Some(0) =>
            {
                Some((
                    BackgroundAgentActivity::ServiceDisconnected,
                    NotificationTarget::Workspace,
                    "service-disconnect".to_string(),
                ))
            }
            BackendEvent::LaunchFailed(_) if self.backend.is_some() && self.pending_workspace.is_none() => Some((
                BackgroundAgentActivity::ServiceDisconnected,
                NotificationTarget::Workspace,
                "service-disconnect".to_string(),
            )),
            _ => None,
        };
        let Some((activity, target, key)) = activity else {
            return;
        };
        self.deliver_agent_activity(activity, target, key, false, window, cx);
    }

    /// Announce agent activity as the preferences allow. A thread that is not
    /// on screen counts as out of focus.
    pub(super) fn deliver_agent_activity(
        &self,
        activity: BackgroundAgentActivity,
        target: NotificationTarget,
        key: String,
        hidden: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.notifications_disabled_in_config() {
            return;
        }
        if !super::super::notifications::activity_allowed(
            activity,
            &self.preferences.notifications,
            window.is_window_active() && !hidden,
        ) {
            return;
        }
        // Backgrounded windows banner through the OS center; focused windows
        // toast in-app, with HITL activities additionally reaching the OS
        // center (see `background_agent_activity`). Either way the click
        // resolves the same target.
        let system = !window.is_window_active();
        let weak = cx.entity().downgrade();
        super::super::notifications::background_agent_activity(
            window,
            activity,
            key,
            system,
            notification_click_handler(target, weak),
            cx,
        );
    }
}

mod event_signals;
mod handle;
mod response_error;
mod thread_events;

pub(super) use event_signals::{can_coalesce_item_updates, fold_plan_delta, item_update_identity};

mod responses;
