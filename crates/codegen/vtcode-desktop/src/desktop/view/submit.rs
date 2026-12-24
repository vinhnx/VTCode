//! Prompt submission, turn cancellation, and interaction decisions.

use super::*;

impl DesktopView {
    /// Whether submission is blocked on missing provider credentials.
    pub(super) fn credentials_missing(&self) -> bool {
        self.configuration
            .as_ref()
            .is_some_and(|configuration| !configuration.authenticated)
    }

    /// Banner the credential-guidance error for the current configuration.
    pub(super) fn set_provider_auth_error(&mut self) {
        self.error = Some(provider_auth_guidance(self.configuration.as_ref()));
    }

    /// Submit from Send or the explicit Queue button. Busy drafts stay in FIFO.
    pub(super) fn submit_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_prompt_with_intent(window, cx, QueuedSubmissionIntent::Queue { batchable: false });
    }

    /// Submit from Tab or Cmd+Enter. Busy drafts queue as their own FIFO turns
    /// (CLI Ctrl+Enter parity); the legacy batchable marker rides the wire.
    pub(super) fn submit_batched_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_prompt_with_intent(window, cx, QueuedSubmissionIntent::Queue { batchable: true });
    }

    /// Plain Enter steers eligible busy text; attachments and slash commands
    /// retain their ordinary queue path. Idle submissions start immediately.
    pub(super) fn submit_steered_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_prompt_with_intent(window, cx, QueuedSubmissionIntent::Steer);
    }

    fn submit_prompt_with_intent(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        intent: QueuedSubmissionIntent,
    ) {
        // Reverse search types the filter into the composer: abandon the
        // search (restoring the pre-search draft) before reading anything to
        // submit, so Cmd+Enter submits the draft instead of filter text.
        if self.palette_panel.palette.is_some() && self.palette_panel.palette_kind == PaletteKind::PromptHistory {
            self.close_palette(window, cx);
        }
        let prompt = self.composer_panel.composer.read(cx).value().to_string();
        // Reset before every early return: slash handlers consume the draft
        // without reaching the send block below.
        self.reset_history_recall();
        let desktop_slash_action = composer_controls::desktop_slash_action(&prompt);
        if desktop_slash_action.as_ref() == Some(&composer_controls::DesktopSlashAction::StopTurn) {
            let _handled =
                self.handle_desktop_slash_action(composer_controls::DesktopSlashAction::StopTurn, window, cx);
            return;
        }
        if !self.submit_allowed()
            || self.attachment_panel.attachments_picker_open
            || self.submissions.retained_submission.is_some()
        {
            return;
        }
        if prompt.trim().is_empty() {
            return;
        }
        if let Some(action) = desktop_slash_action {
            let unavailable_message = match &action {
                composer_controls::DesktopSlashAction::FastMode(_) => {
                    rust_i18n::t!("app.errors.fast_processing_unavailable").to_string()
                }
                composer_controls::DesktopSlashAction::ModelPicker => {
                    rust_i18n::t!("app.errors.model_selection_runtime_changing").to_string()
                }
                composer_controls::DesktopSlashAction::Modes | composer_controls::DesktopSlashAction::Permissions => {
                    rust_i18n::t!("app.errors.runtime_options_unavailable").to_string()
                }
                _ => rust_i18n::t!("app.errors.desktop_command_unavailable").to_string(),
            };
            if !self.handle_desktop_slash_action(action, window, cx) {
                self.error = Some(unavailable_message);
                cx.notify();
            }
            return;
        }
        if !self.workspace_permission_ready() {
            self.error = Some(rust_i18n::t!("app.composer.permission_restore_hint").to_string());
            cx.notify();
            return;
        }
        // Local slash commands above stay available so the provider can be
        // switched; only turn submission needs credentials.
        if self.credentials_missing() {
            self.set_provider_auth_error();
            cx.notify();
            return;
        }
        let draft = SubmissionDraft {
            prompt,
            attachments: std::mem::take(&mut self.attachment_panel.attachments),
            echo_id: format!("desktop-user-{}", uuid_like_id()),
            delivery_uncertain: false,
        };
        let sent = if self.selected_session_id.is_none() {
            if self.request_session_change(protocol::method::SESSION_CREATE, json!({ "title": null }), cx) {
                self.submissions.first_submission = Some(draft);
                self.status = rust_i18n::t!("app.composer.creating_session").to_string();
                true
            } else {
                self.attachment_panel.attachments = draft.attachments;
                false
            }
        } else if self.running || (self.queue_is_paused() && !draft.prompt.trim_start().starts_with('/')) {
            // A paused queue runs its preserved prompts first, so this one is
            // a queue row even though no turn is running. It must not steer
            // into the preserved prompt's turn. The service runs a slash
            // command at once and leaves the queue paused.
            let intent = if self.running {
                intent
            } else {
                QueuedSubmissionIntent::Queue { batchable: false }
            };
            match self.enqueue_queued_submission(draft, intent, cx) {
                Ok(()) => true,
                Err(draft) => {
                    self.attachment_panel.attachments = draft.attachments;
                    false
                }
            }
        } else {
            match self.enqueue_submission(draft, cx) {
                Ok(()) => true,
                Err(draft) => {
                    self.attachment_panel.attachments = draft.attachments;
                    false
                }
            }
        };
        if sent {
            self.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("", window, cx));
            self.composer_panel.composer_expanded = false;
            self.composer_panel.composer_collapse_override.set(false);
        }
        cx.notify();
    }

    /// The original Send intent can cross session creation without reading a newer composer draft.
    pub(super) fn enqueue_submission(
        &mut self,
        draft: SubmissionDraft,
        cx: &mut Context<Self>,
    ) -> Result<(), SubmissionDraft> {
        let Some(session_id) = self.selected_session_id.clone() else {
            return Err(draft);
        };
        // A deferred first submission can outlive the configuration it was
        // written under; re-check so a revoked credential fails with guidance
        // instead of a doomed turn.
        if self.credentials_missing() {
            self.set_provider_auth_error();
            return Err(draft);
        }
        let params =
            json!({ keys::SESSION_ID: session_id, keys::PROMPT: draft.prompt, keys::ATTACHMENTS: draft.attachments });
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
        self.push_submission_echo(&draft);
        self.submissions.pending_submission = Some(draft);
        self.submissions.pending_first_submission = false;
        self.transcript.follow_latest();
        self.running = true;
        self.turn_content_seen = false;
        self.turn_lifecycle.active_turn_id = None;
        self.turn_lifecycle.cancel_requested = false;
        self.turn_lifecycle.cancel_request_sent = false;
        self.status = rust_i18n::t!("app.composer.submitting_turn").to_string();
        cx.notify();
        Ok(())
    }

    pub(super) fn recover_pending_submission(&mut self, delivery_uncertain: bool) {
        self.submissions.pending_first_submission = false;
        if let Some(mut draft) = self.submissions.pending_submission.take() {
            draft.delivery_uncertain = delivery_uncertain;
            if !delivery_uncertain {
                self.transcript.remove(&draft.echo_id);
            }
            self.submissions.retained_submission = Some(draft);
        }
    }

    pub(super) fn restore_submission(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.composer_panel.composer.read(cx).value().is_empty()
            || !self.attachment_panel.attachments.is_empty()
            || self.attachment_panel.attachments_picker_open
            || self.session_load.session_request.is_some()
        {
            return;
        }
        if let Some(draft) = self.submissions.retained_submission.take() {
            self.transcript.remove(&draft.echo_id);
            self.replace_composer_text(draft.prompt, window, cx);
            self.reset_history_recall();
            self.attachment_panel.attachments = draft.attachments;
            self.clear_error();
            self.status = rust_i18n::t!("app.composer.draft_restored").to_string();
            cx.notify();
        }
    }

    pub(super) fn cancel_turn(&mut self, cx: &mut Context<Self>) {
        if !self.running {
            return;
        }
        self.turn_lifecycle.cancel_requested = true;
        // Every user press re-sends: a first signal can be lost when the
        // runloop resets its latch while processing the Submit, and the
        // service re-fires the out-of-band signal on repeats while deduping
        // the queued event. Swallowing repeats here would wedge the turn.
        // A repeat while a cancel is already outstanding escalates: the
        // service skips the cooperative grace period and starts the
        // teardown immediately. Every terminal path clears the sent flag,
        // so a fresh turn's first press is always cooperative.
        let force = self.turn_lifecycle.cancel_request_sent;
        self.turn_lifecycle.cancel_request_sent = false;
        self.status = rust_i18n::t!("app.composer.cancelling_turn").to_string();
        self.try_send_pending_cancel(force);
        cx.notify();
    }

    pub(super) fn try_send_pending_cancel(&mut self, force: bool) {
        if !self.turn_lifecycle.cancel_requested || self.turn_lifecycle.cancel_request_sent || !self.running {
            return;
        }
        let (Some(session_id), Some(turn_id)) =
            (self.selected_session_id.clone(), self.turn_lifecycle.active_turn_id.clone())
        else {
            // `turn_status: running` now binds the id even for a drained turn,
            // so this only happens before the turn is addressable. Retry on a
            // later event rather than firing a session-wide stop: with no live
            // turn that would kill unrelated foreground exec sessions.
            self.status = rust_i18n::t!("app.composer.cancellation_queued").to_string();
            return;
        };
        // An armed running switch rides along: the service discards queued
        // turns with the cancel, since the terminal pump would otherwise
        // auto-dispatch them and refuse the deferred switch. Read at send
        // time so a dropped wait degrades to a plain stop.
        let clear_queue = self.armed_running_switch.is_some();
        if self.request(
            protocol::method::TURN_CANCEL,
            json!({ keys::SESSION_ID: session_id.clone(), keys::TURN_ID: turn_id.clone(), keys::CLEAR_QUEUE: clear_queue, keys::FORCE: force }),
        ) {
            self.turn_lifecycle.cancel_request_sent = true;
            self.turn_lifecycle.cancel_sent_turn_id = Some(turn_id);
            // Stop means stop: a stuck foreground process holds the turn
            // past cooperative cancellation, so every delivered stop also
            // fires the forced stop signal, widening exec-session teardown
            // to every session, foreground and background. Best-effort — a
            // full queue here is near-impossible after the send above just
            // succeeded, and the cancel watchdog re-sends the kill before
            // tearing down.
            let _ = self.request(protocol::method::EXEC_FORCE_CANCEL, json!({ keys::SESSION_ID: session_id }));
        } else {
            self.error = Some(rust_i18n::t!("app.composer.cancellation_not_queued").to_string());
        }
    }

    /// Stop the turn for a confirmed running switch: like [`Self::cancel_turn`],
    /// but the cancel also discards queued turns (the modal promised it), so
    /// it re-sends even when a plain stop already went out — the service
    /// dedups the stop signal and still processes the discard. Always
    /// cooperative: a thread switch must not restart the runtime.
    pub(super) fn cancel_turn_for_running_switch(&mut self, cx: &mut Context<Self>) {
        if !self.running {
            return;
        }
        self.turn_lifecycle.cancel_requested = true;
        self.turn_lifecycle.cancel_request_sent = false;
        self.status = rust_i18n::t!("app.session.running_switch_stopping").to_string();
        self.try_send_pending_cancel(false);
        cx.notify();
    }

    pub(super) fn handle_cancel_state_after_turn_event(&mut self) {
        if !self.running {
            self.turn_lifecycle.cancel_requested = false;
            self.turn_lifecycle.cancel_request_sent = false;
            return;
        }
        self.try_send_pending_cancel(false);
    }

    pub(super) fn clear_pending_interaction(&mut self) {
        self.interaction_panel.interaction = None;
        self.interaction_panel.pending_interaction_response = None;
        self.interaction_panel.interaction_edit_pending = false;
        self.interaction_panel.interaction_choice_ids.clear();
        self.interaction_panel.interaction_choice_groups.clear();
        self.interaction_panel.interaction_answer_texts.clear();
        self.interaction_panel.interaction_step_index = 0;
        self.interaction_panel.interaction_immediate_choice_id = None;
        self.interaction_panel.interaction_plan_expanded = false;
    }

    pub(super) fn submit_interaction(
        &mut self,
        choice_ids: Vec<String>,
        cancelled: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.interaction_panel.pending_interaction_response.is_some() {
            return;
        }
        let Some(interaction) = self.interaction_panel.interaction.clone() else {
            return;
        };
        self.store_current_interaction_answer(cx);
        let answer_texts = if cancelled {
            Vec::new()
        } else {
            self.interaction_panel.interaction_answer_texts.clone()
        };
        let choice_ids = if cancelled { Vec::new() } else { choice_ids };
        let response = InteractionResponse {
            session_id: interaction.session_id,
            turn_id: interaction.turn_id,
            interaction_id: interaction.interaction_id,
            choice_id: choice_ids.first().cloned(),
            choice_id_groups: if !cancelled && interaction.steps.iter().any(|step| step.multi_select) {
                interaction
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(index, step)| {
                        if step.multi_select {
                            self.interaction_panel
                                .interaction_choice_groups
                                .get(index)
                                .cloned()
                                .unwrap_or_default()
                        } else {
                            self.interaction_panel
                                .interaction_choice_ids
                                .get(index)
                                .and_then(Clone::clone)
                                .into_iter()
                                .collect()
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            },
            choice_ids,
            text: answer_texts.iter().flatten().next().cloned(),
            answer_texts,
            cancelled,
            hotkey: None,
        };
        self.send_interaction_response(response, false, cx);
    }

    /// Signal a plan-edit hotkey for the pending approval. The service opens
    /// its configured editor and re-shows the approval; the panel stays
    /// locked until that follow-up request arrives.
    pub(super) fn submit_interaction_hotkey(&mut self, cx: &mut Context<Self>) {
        if self.interaction_panel.pending_interaction_response.is_some() {
            return;
        }
        let Some(interaction) = self.interaction_panel.interaction.clone() else {
            return;
        };
        if !has_viewable_plan_markdown(interaction.plan_markdown.as_deref()) {
            return;
        }
        let response = InteractionResponse {
            session_id: interaction.session_id,
            turn_id: interaction.turn_id,
            interaction_id: interaction.interaction_id,
            choice_id: None,
            choice_ids: Vec::new(),
            choice_id_groups: Vec::new(),
            text: None,
            answer_texts: Vec::new(),
            cancelled: false,
            hotkey: Some(protocol::InteractionHotkey::LaunchEditor),
        };
        self.send_interaction_response(response, true, cx);
    }

    fn send_interaction_response(&mut self, response: InteractionResponse, editing: bool, cx: &mut Context<Self>) {
        let params = json!(response);
        if !request_fits_frame(protocol::method::INTERACTION_RESPOND, &params) {
            self.error = Some(rust_i18n::t!("app.composer.answers_too_long").to_string());
            cx.notify();
            return;
        }
        if self.request(protocol::method::INTERACTION_RESPOND, params) {
            self.interaction_panel.pending_interaction_response = Some(response.interaction_id);
            self.interaction_panel.interaction_edit_pending = editing;
            self.clear_error();
            self.status = if editing {
                rust_i18n::t!("app.interaction.editing_plan").to_string()
            } else {
                rust_i18n::t!(i18n::COMPOSER_SENDING_DECISION).to_string()
            };
        } else {
            self.error = Some(rust_i18n::t!("app.composer.decision_not_sent").to_string());
        }
        cx.notify();
    }

    pub(super) fn choose_interaction_option(
        &mut self,
        step_index: usize,
        choice_id: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.interaction_panel.pending_interaction_response.is_some() {
            return;
        }
        let Some(interaction) = self.interaction_panel.interaction.as_ref() else {
            return;
        };
        if interaction_render::is_wizard_interaction(interaction) {
            if step_index != self.interaction_panel.interaction_step_index
                || !interaction
                    .steps
                    .get(step_index)
                    .is_some_and(|step| step.choices.iter().any(|choice| choice.id == choice_id))
            {
                return;
            }
            if interaction.steps.get(step_index).is_some_and(|step| step.multi_select) {
                if let Some(group) = self.interaction_panel.interaction_choice_groups.get_mut(step_index) {
                    if let Some(index) = group.iter().position(|id| id == &choice_id) {
                        let _removed = group.remove(index);
                    } else {
                        group.push(choice_id);
                    }
                }
                self.clear_error();
                cx.notify();
                return;
            }
            if let Some(selected) = self.interaction_panel.interaction_choice_ids.get_mut(step_index) {
                *selected = Some(choice_id);
            }
            self.clear_error();
            cx.notify();
            return;
        }
        // Immediate choices are select-then-confirm: activating the checked
        // card is a Kit-level no-op, so without a selection step the
        // preselected row could never be submitted by mouse.
        if !interaction_render::visible_choices(interaction, self.interaction_panel.interaction_step_index)
            .iter()
            .any(|choice| choice.id == choice_id)
        {
            return;
        }
        self.interaction_panel.interaction_immediate_choice_id = Some(choice_id);
        self.clear_error();
        cx.notify();
    }

    /// Move the highlighted choice one row (wrapping) for Up/Down keys.
    /// This reuses the exact selection state pointer clicks write, so the
    /// checked row, the Confirm button and arrow keys can never disagree.
    /// Digits keep their immediate-commit contract; arrows only select.
    pub(super) fn move_interaction_choice(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.interaction_panel.pending_interaction_response.is_some() {
            return;
        }
        let Some(interaction) = self.interaction_panel.interaction.clone() else {
            return;
        };
        let step_index = self.interaction_panel.interaction_step_index;
        let choices = interaction_render::visible_choices(&interaction, step_index);
        if choices.len() < 2 {
            return;
        }
        if interaction.steps.get(step_index).is_some_and(|step| step.multi_select) {
            return;
        }
        let current_id = if interaction_render::is_wizard_interaction(&interaction) {
            self.interaction_panel
                .interaction_choice_ids
                .get(step_index)
                .and_then(|id| id.clone())
        } else {
            self.effective_immediate_choice_id()
        };
        let current = current_id
            .as_deref()
            .and_then(|id| choices.iter().position(|choice| choice.id == id))
            .unwrap_or(0);
        let len = choices.len();
        let next = if down {
            (current + 1) % len
        } else {
            (current + len - 1) % len
        };
        if let Some(choice) = choices.get(next) {
            self.reveal_interaction_choice(next, cx);
            self.choose_interaction_option(step_index, choice.id.clone(), window, cx);
        }
    }

    /// Scroll the interaction body so the choice row at `index` is fully
    /// visible. The capped scroll region can put a highlighted row off-screen,
    /// and Confirm submits the highlight, so keyboard Up/Down must reveal the
    /// row it lands on. Bounds come from the last painted frame
    /// (`interaction_choice_bounds`); a no-op when the row is already visible
    /// or has not been painted yet.
    fn reveal_interaction_choice(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self
            .interaction_panel
            .interaction_choice_bounds
            .borrow()
            .get(index)
            .copied()
            .flatten()
        else {
            return;
        };
        let viewport = self.interaction_panel.interaction_scroll.bounds();
        let mut offset = self.interaction_panel.interaction_scroll.offset();
        if row.top() < viewport.top() {
            offset.y += viewport.top() - row.top();
        } else if row.bottom() > viewport.bottom() {
            offset.y -= row.bottom() - viewport.bottom();
        } else {
            return;
        }
        let max = self.interaction_panel.interaction_scroll.max_offset().y;
        offset.y = offset.y.clamp(-max, px(0.));
        self.interaction_panel.interaction_scroll.set_offset(point(offset.x, offset.y));
        cx.notify();
    }

    /// Submit the highlighted immediate choice (mouse selection, else the
    /// service default). Digit shortcuts bypass this and commit directly.
    pub(super) fn confirm_immediate_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.interaction_panel.pending_interaction_response.is_some() {
            return;
        }
        // Wizards commit through Next/Submit with per-step answers; a single
        // immediate choice would silently discard the other steps.
        if self
            .interaction_panel
            .interaction
            .as_ref()
            .is_some_and(interaction_render::is_wizard_interaction)
        {
            return;
        }
        let Some(choice_id) = self.effective_immediate_choice_id() else {
            return;
        };
        self.submit_interaction(vec![choice_id], false, window, cx);
    }

    /// The row Confirm submits: the mouse selection when it still names a
    /// visible row, else the service default (selected row, else first row).
    pub(super) fn effective_immediate_choice_id(&self) -> Option<String> {
        let interaction = self.interaction_panel.interaction.as_ref()?;
        let choices = interaction_render::visible_choices(interaction, self.interaction_panel.interaction_step_index);
        if choices.is_empty() {
            return None;
        }
        if self
            .interaction_panel
            .interaction_immediate_choice_id
            .as_deref()
            .is_some_and(|selected| choices.iter().any(|choice| choice.id == selected))
        {
            return self.interaction_panel.interaction_immediate_choice_id.clone();
        }
        choices
            .iter()
            .find(|choice| Some(choice.id.as_str()) == interaction.selected_choice_id.as_deref())
            .or(choices.first())
            .map(|choice| choice.id.clone())
    }

    fn store_current_interaction_answer(&mut self, cx: &App) {
        if self
            .interaction_panel
            .interaction
            .as_ref()
            .is_none_or(|interaction| interaction.steps.is_empty())
        {
            return;
        }
        let answer = self.question_answer.read(cx).value().to_string();
        if let Some(stored) = self
            .interaction_panel
            .interaction_answer_texts
            .get_mut(self.interaction_panel.interaction_step_index)
        {
            *stored = (!answer.trim().is_empty()).then_some(answer);
        }
    }

    pub(super) fn show_interaction_step(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.interaction_panel.pending_interaction_response.is_some()
            || index == self.interaction_panel.interaction_step_index
            || self.interaction_panel.interaction.as_ref().is_none_or(|interaction| {
                interaction.kind != protocol::InteractionKind::Question || interaction.steps.get(index).is_none()
            })
        {
            return;
        }
        self.store_current_interaction_answer(cx);
        self.interaction_panel.interaction_step_index = index;
        // Each step is its own page: land at its top, not at the previous
        // step's scroll offset.
        self.interaction_panel.interaction_scroll.set_offset(point(px(0.), px(0.)));
        let answer = self
            .interaction_panel
            .interaction_answer_texts
            .get(index)
            .and_then(Clone::clone)
            .unwrap_or_default();
        let step = self
            .interaction_panel
            .interaction
            .as_ref()
            .and_then(|interaction| interaction.steps.get(index).cloned());
        match step {
            Some(step) => {
                let answer = if answer.is_empty() {
                    step.freeform_default.clone().unwrap_or_default()
                } else {
                    answer
                };
                self.apply_question_answer_step(&step, answer, window, cx);
            }
            None => self.question_answer.update(cx, |state, cx| state.set_value(answer, window, cx)),
        }
        self.clear_error();
        cx.notify();
    }

    /// Apply one step's free-form presentation (placeholder) and initial
    /// answer text to the shared question-answer field. Rendering never
    /// mutates the field; callers run at event time (interaction arrival,
    /// step navigation) where the step is the newly visible one. Masking is
    /// carried by the protocol but not applied here — see the note inside.
    pub(super) fn apply_question_answer_step(
        &mut self,
        step: &InteractionStep,
        answer: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = step.freeform_placeholder.clone().unwrap_or_default();
        self.question_answer.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
            // `mask_input` is carried end-to-end for clients that can render
            // it, but gpui-base masking is single-line only: flipping it on
            // this multi-line textarea trips a layout assertion upstream, so
            // the desktop keeps the plain field (pre-existing behavior)
            // rather than crashing on a masked step.
            let _ = step.mask_input;
            state.set_value(answer, window, cx);
        });
    }

    pub(super) fn advance_interaction_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.interaction_panel.pending_interaction_response.is_some() {
            return;
        }
        let Some(interaction) = self.interaction_panel.interaction.as_ref() else {
            return;
        };
        let selected = self
            .interaction_panel
            .interaction_choice_ids
            .get(self.interaction_panel.interaction_step_index)
            .and_then(Option::as_deref);
        if interaction.steps.iter().any(|step| step.multi_select) {
            self.store_current_interaction_answer(cx);
            let Some(interaction) = self.interaction_panel.interaction.as_ref() else {
                return;
            };
            let answered = |index: usize, step: &InteractionStep| {
                let has_choice = if step.multi_select {
                    self.interaction_panel
                        .interaction_choice_groups
                        .get(index)
                        .is_some_and(|ids| !ids.is_empty())
                } else {
                    self.interaction_panel
                        .interaction_choice_ids
                        .get(index)
                        .is_some_and(Option::is_some)
                };
                has_choice
                    || (step.allow_freeform
                        && self
                            .interaction_panel
                            .interaction_answer_texts
                            .get(index)
                            .and_then(Option::as_ref)
                            .is_some_and(|text| !text.trim().is_empty()))
            };
            if !interaction
                .steps
                .get(self.interaction_panel.interaction_step_index)
                .is_some_and(|step| answered(self.interaction_panel.interaction_step_index, step))
            {
                self.error = Some(rust_i18n::t!("app.composer.choose_option").to_string());
                cx.notify();
                return;
            }
            if self.interaction_panel.interaction_step_index + 1 < interaction.steps.len() {
                self.show_interaction_step(self.interaction_panel.interaction_step_index + 1, window, cx);
                return;
            }
            if !interaction.steps.iter().enumerate().all(|(index, step)| answered(index, step)) {
                self.error = Some(rust_i18n::t!("app.composer.choose_all_options").to_string());
                cx.notify();
                return;
            }
            self.submit_interaction(Vec::new(), false, window, cx);
            return;
        }
        if !interaction
            .steps
            .get(self.interaction_panel.interaction_step_index)
            .is_some_and(|step| step.choices.iter().any(|choice| Some(choice.id.as_str()) == selected))
        {
            self.error = Some(rust_i18n::t!("app.composer.choose_option").to_string());
            cx.notify();
            return;
        }
        let final_step = self.interaction_panel.interaction_step_index + 1 >= interaction.steps.len();
        if final_step {
            let selections = self
                .interaction_panel
                .interaction_choice_ids
                .iter()
                .filter_map(Clone::clone)
                .collect::<Vec<_>>();
            if selections.len() != interaction.steps.len() {
                self.error = Some(rust_i18n::t!("app.composer.choose_all_options").to_string());
                cx.notify();
                return;
            }
            self.submit_interaction(selections, false, window, cx);
        } else {
            self.show_interaction_step(self.interaction_panel.interaction_step_index + 1, window, cx);
        }
    }
}
