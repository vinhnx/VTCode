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
            TextPreparationOutcome::Done(outcome) => return Ok(outcome),
            TextPreparationOutcome::Prepared(prepared) => prepared,
        };
        let ContinuationComputation {
            decision: continuation_decision,
            navigation_resume_allowed,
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
            return Ok(outcome);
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
            push_system_directive_once(self.working_history, AUTONOMOUS_CONTINUE_DIRECTIVE);
            return Ok(TurnHandlerOutcome::Continue);
        }

        if let Some(hooks) = self.lifecycle_hooks {
            let outcome = hooks
                .run_stop(&prepared.final_text, self.harness_state.stop_hook_active)
                .await?;
            crate::agent::runloop::unified::turn::utils::render_hook_messages(self.renderer, &outcome.messages)?;
            if let Some(reason) = outcome.block_reason {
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

        if let Some(plan_text) = prepared.proposed_plan {
            return self
                .handle_plan_approval_handoff(plan_text, prepared.tool_free_recovery_pass)
                .await;
        }

        // Final-response boundary: a steer that arrived while this model
        // response was in flight must be admitted to model-facing history so
        // another request sees it before the turn completes. Closing admission
        // atomically with this drain makes a later arrival rejected rather
        // than stranded in the channel.
        if self.finalize_steering_before_completion().await? {
            return Ok(TurnHandlerOutcome::Continue);
        }

        Ok(TurnHandlerOutcome::Break(TurnLoopResult::Completed { plan_approved_execution_pending: false }))
    }
}

impl TurnProcessingContext<'_> {
    /// Drain and admit steering received during the in-flight final response,
    /// apply admitted intents to `working_history`, then close admission.
    /// Returns `true` when a steer was admitted (the turn must continue).
    pub(crate) async fn finalize_steering_before_completion(&mut self) -> anyhow::Result<bool> {
        let Some(mut receiver) = self.runtime_steering.take_receiver() else {
            self.runtime_steering.close_admission();
            return Ok(false);
        };
        while let Ok(message) = receiver.try_recv() {
            if let vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(steer) = message {
                // The receipt is resolved at admission, so a steer received
                // after this point is explicitly rejected with `TurnClosing`.
                let _ = self.runtime_steering.admit_follow_up_steer(steer);
            }
        }
        self.runtime_steering.set_receiver(Some(receiver));
        let admitted = crate::agent::runloop::unified::turn::turn_loop_helpers::apply_pending_follow_ups_mid_turn(
            self.renderer,
            self.runtime_steering,
            self.working_history,
            &self.goal_tracker,
            self.ctrl_c_state,
            self.handle,
        )
        .await?;
        self.runtime_steering.close_admission();
        // Validation may await the goal tracker. Reject anything that arrived
        // during that wait so its receipt resolves and the sender can use its
        // normal fallback instead of leaving the prompt stranded in the channel.
        if let Some(mut receiver) = self.runtime_steering.take_receiver() {
            while let Ok(message) = receiver.try_recv() {
                if let vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(steer) = message {
                    steer.reject(vtcode_core::core::agent::steering::SteerRejection::TurnClosing);
                }
            }
            self.runtime_steering.set_receiver(Some(receiver));
        }
        Ok(admitted)
    }
}
