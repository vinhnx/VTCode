use super::*;

mod continuation;
mod plan_approval;
mod prep;
mod retries;

use continuation::ContinuationComputation;
use prep::TextPreparationOutcome;

impl<'a> TurnProcessingContext<'a> {
    pub(crate) async fn handle_text_response(
        &mut self,
        text: String,
        reasoning: Vec<ReasoningSegment>,
        reasoning_details: Option<Vec<String>>,
        proposed_plan: Option<String>,
        response_streamed: bool,
    ) -> anyhow::Result<TurnHandlerOutcome> {
        let mut prepared = match self.prepare_text_response(text, proposed_plan, response_streamed).await? {
            TextPreparationOutcome::Done(outcome) => return self.steer_before_early_outcome(outcome).await,
            TextPreparationOutcome::Prepared(prepared) => prepared,
        };
        let ContinuationComputation {
            decision: continuation_decision,
            navigation_resume_allowed,
            resume_note,
            directive,
        } = self.compute_text_continuation(&prepared).await;
        let assistant_phase = if continuation_decision.should_continue {
            Some(uni::AssistantPhase::Commentary)
        } else {
            Some(uni::AssistantPhase::FinalAnswer)
        };
        self.handle_assistant_response(
            prepared.text,
            reasoning,
            reasoning_details,
            response_streamed,
            assistant_phase,
        )?;

        // Directives follow the reply they answer. Pushed earlier, the reply's
        // own "tools are unavailable" would be the newest word on the matter.
        if let Some(note) = resume_note {
            self.push_system_message(note.to_string());
        }

        // Count this text response so the recovery loop can short-circuit
        // when the model has already produced a final answer but the loop
        // keeps re-prompting. See `MAX_ASSISTANT_TEXT_RESPONSES_PER_TURN`.
        self.harness_state.record_assistant_text_response();

        if prepared.recovery_pass_response && !(navigation_resume_allowed && continuation_decision.should_continue) {
            self.finish_recovery_pass();
        }

        if let Some(outcome) = self
            .run_text_retry_gates(
                &prepared.final_text,
                &mut prepared.proposed_plan,
                prepared.denied_interview_recovery_retry,
                prepared.denied_interview_plan_retry,
                prepared.pseudo_tool_call_markup_detected,
                prepared.tool_free_recovery_pass,
            )
            .await?
        {
            return self.steer_before_early_outcome(outcome).await;
        }

        tracing::info!(
            target: "vtcode.turn.metrics",
            metric = "text_response_decision",
            run_id = %self.harness_state.run_id.0,
            turn_id = %self.harness_state.turn_id.0,
            should_continue = continuation_decision.should_continue,
            reason = continuation_decision.reason,
            outcome = continuation_telemetry_outcome(self.full_auto, &continuation_decision),
            is_interim_progress = continuation_decision.is_interim_progress,
            last_user_follow_up = continuation_decision.last_user_follow_up,
            recent_tool_activity = continuation_decision.recent_tool_activity,
            last_user_requested_progressive_work =
                continuation_decision.last_user_requested_progressive_work,
            prepared.recovery_pass_response,
            prepared.tool_free_recovery_pass,
            planning_workflow = self.is_planning_active(),
            full_auto = self.full_auto,
            history_len = self.working_history.len(),
            "turn metric"
        );

        if continuation_decision.should_continue && prepared.proposed_plan.is_none() {
            if let Some(outcome) = self.handle_final_boundary_steering().await? {
                return Ok(outcome);
            }
            push_system_directive_once(self.working_history, directive);
            return Ok(TurnHandlerOutcome::Continue);
        }

        if let Some(hooks) = self.lifecycle_hooks {
            let outcome = hooks
                .run_stop(&prepared.final_text, self.harness_state.stop_hook_active)
                .await?;
            crate::agent::runloop::unified::turn::utils::render_hook_messages(self.renderer, &outcome.messages)?;
            if let Some(reason) = outcome.block_reason {
                if let Some(steering_outcome) = self.handle_final_boundary_steering().await? {
                    return Ok(steering_outcome);
                }
                push_system_directive_once(self.working_history, &reason);
                self.harness_state.stop_hook_active = true;
                return Ok(TurnHandlerOutcome::Continue);
            }
        }
        self.harness_state.stop_hook_active = false;

        // Terminal planless exit: every continuation path (interim-progress,
        // denied-interview retry, pseudo-tool-call reprompt, stop-hook) has
        // returned above, so the turn is ending. Now surface the deferred
        // no-approval-ready hint — rendered for the user AND appended to the
        // stored assistant message so it survives in history, ATIF, and
        // harness logs. A turn that continued never stores the hint. A
        // promoted untagged candidate skips the hint: it reaches the
        // persist/approval handoff below.
        if prepared.defer_no_ready_plan_hint && prepared.proposed_plan.is_none() {
            use vtcode_tui_runtime::utils::ansi::MessageStyle;
            let hint =
                crate::agent::runloop::unified::planning_workflow_state::PLANNING_WORKFLOW_NO_APPROVAL_READY_PLAN_HINT;
            self.renderer.line(MessageStyle::Info, hint)?;
            append_no_ready_plan_hint_to_last_assistant(self.working_history);
        }

        // Final-response boundary: drain live and deferred steering before
        // either plan approval or normal completion. A stop cancels the turn;
        // an admitted follow-up schedules another request so the model sees it
        // before the plan is approved or the turn ends.
        if let Some(outcome) = self.handle_final_boundary_steering().await? {
            return Ok(outcome);
        }

        if let Some(plan_text) = prepared.proposed_plan {
            return self
                .handle_plan_approval_handoff(plan_text, prepared.tool_free_recovery_pass)
                .await;
        }

        // Closing admission atomically with the final drain makes a later
        // arrival rejected rather than stranded in the channel.
        if self.finalize_steering_before_completion().await? {
            return Ok(TurnHandlerOutcome::Continue);
        }

        Ok(TurnHandlerOutcome::Break(TurnLoopResult::Completed { plan_approved_execution_pending: false }))
    }
}

impl TurnProcessingContext<'_> {
    /// Replay steering before an early text-response exit so deferred controls
    /// cannot be cleared at the next turn boundary without taking effect.
    async fn steer_before_early_outcome(&mut self, outcome: TurnHandlerOutcome) -> anyhow::Result<TurnHandlerOutcome> {
        if let Some(steering_outcome) = self.handle_final_boundary_steering().await? {
            return Ok(steering_outcome);
        }
        Ok(outcome)
    }

    /// Run the normal steering boundary before final completion or plan
    /// approval. Returns an outcome only when steering interrupts the turn or
    /// adds model-facing input that requires another request.
    async fn handle_final_boundary_steering(&mut self) -> anyhow::Result<Option<TurnHandlerOutcome>> {
        loop {
            let history_len = self.working_history.len();
            let mut boundary_result = TurnLoopResult::Completed { plan_approved_execution_pending: false };
            let interrupted = {
                let (mut loop_ctx, working_history) = self.as_turn_loop_context_with_history();
                crate::agent::runloop::unified::turn::turn_loop_helpers::handle_steering_messages(
                    &mut loop_ctx,
                    working_history,
                    &mut boundary_result,
                )
                .await?
            };
            if interrupted {
                return Ok(Some(TurnHandlerOutcome::Break(boundary_result)));
            }
            if self
                .working_history
                .iter()
                .skip(history_len)
                .any(|message| message.role == uni::MessageRole::User)
            {
                return Ok(Some(TurnHandlerOutcome::Continue));
            }
            // The boundary handler may await goal validation or persistence.
            // Drain once more without awaiting so a control that arrived during
            // those waits cannot slip through to plan approval or completion.
            if !self.drain_late_final_steering()? {
                break;
            }
        }
        Ok(None)
    }

    /// Reject follow-ups that arrived after the final boundary's application
    /// phase, but preserve controls observed during its awaits. Returns true
    /// when those controls still need the normal boundary handler.
    fn drain_late_final_steering(&mut self) -> anyhow::Result<bool> {
        let Some(mut receiver) = self.runtime_steering.take_receiver() else {
            let interrupt = self.runtime_steering.has_deferred_control_interrupt();
            if !interrupt {
                self.runtime_steering.clear_deferred_control_messages();
            }
            return Ok(interrupt);
        };
        let mut pending = Vec::new();
        while let Ok(message) = receiver.try_recv() {
            pending.push(message);
        }
        let stop_in_batch = pending
            .iter()
            .any(|message| matches!(message, vtcode_core::core::agent::steering::SteeringMessage::SteerStop));
        if stop_in_batch {
            self.runtime_steering.set_cancellation_precedence(true);
        }
        for message in pending {
            match message {
                vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(steer) => {
                    let reason = if stop_in_batch {
                        vtcode_core::core::agent::steering::SteerRejection::CancellationPrecedence
                    } else {
                        vtcode_core::core::agent::steering::SteerRejection::TurnClosing
                    };
                    steer.reject(reason);
                }
                control => self.runtime_steering.defer_control_message(control),
            }
        }
        self.runtime_steering.set_receiver(Some(receiver));
        let interrupt = self.runtime_steering.has_deferred_control_interrupt();
        if !interrupt {
            self.runtime_steering.clear_deferred_control_messages();
        }
        Ok(interrupt)
    }

    /// Drain and admit steering received during the in-flight final response,
    /// apply admitted intents to `working_history`, then close admission.
    /// Returns `true` when a steer was admitted (the turn must continue).
    pub(crate) async fn finalize_steering_before_completion(&mut self) -> anyhow::Result<bool> {
        if self.runtime_steering.has_deferred_control_interrupt() {
            // Let the normal steering boundary observe the control before
            // admission closes; completing here would silently drop it.
            return Ok(true);
        }
        self.runtime_steering.clear_deferred_control_messages();
        let Some(mut receiver) = self.runtime_steering.take_receiver() else {
            self.runtime_steering.close_admission();
            return Ok(false);
        };
        let mut pending = Vec::new();
        while let Ok(message) = receiver.try_recv() {
            pending.push(message);
        }
        let stop_in_batch = pending
            .iter()
            .any(|message| matches!(message, vtcode_core::core::agent::steering::SteeringMessage::SteerStop));
        if stop_in_batch {
            self.runtime_steering.set_cancellation_precedence(true);
        }
        for message in pending {
            match message {
                vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(steer) => {
                    if stop_in_batch {
                        steer.reject(vtcode_core::core::agent::steering::SteerRejection::CancellationPrecedence);
                    } else {
                        let _ = self.runtime_steering.admit_follow_up_steer(steer);
                    }
                }
                control => self.runtime_steering.defer_control_message(control),
            }
        }
        self.runtime_steering.set_receiver(Some(receiver));
        if self.runtime_steering.has_deferred_control_interrupt() {
            return Ok(true);
        }
        self.runtime_steering.clear_deferred_control_messages();
        let applied = crate::agent::runloop::unified::turn::turn_loop_helpers::apply_pending_follow_ups_mid_turn(
            self.renderer,
            self.runtime_steering,
            self.working_history,
            &self.goal_tracker,
            self.ctrl_c_state,
            self.handle,
            self.harness_emitter,
            crate::agent::runloop::unified::turn::turn_loop_helpers::SteeredImageInput::new(
                self.config,
                self.provider_client.as_ref(),
                self.ctrl_c_state,
                self.ctrl_c_notify,
            ),
        )
        .await?;
        if applied.goal_activation.is_some() {
            self.harness_state.goal.bind(applied.goal_activation);
        }
        // Validation may await the goal tracker. Preserve the existing
        // late-follow-up rejection contract, but do not discard controls that
        // arrived during the wait: an interrupt must force another boundary.
        if self.drain_late_final_steering()? {
            return Ok(true);
        }
        self.runtime_steering.close_admission();
        // Admission is closed. Reject anything that arrived after the final
        // drain so its receipt resolves and the sender can use its normal
        // fallback instead of leaving the prompt stranded in the channel.
        if let Some(mut receiver) = self.runtime_steering.take_receiver() {
            while let Ok(message) = receiver.try_recv() {
                if let vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(steer) = message {
                    steer.reject(vtcode_core::core::agent::steering::SteerRejection::TurnClosing);
                }
            }
            self.runtime_steering.set_receiver(Some(receiver));
        }
        Ok(applied.user_input)
    }
}
