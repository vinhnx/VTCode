//! Text-response preparation: provider-noise stripping, plan-mode salvage,
//! and denied-interview flag computation before continuation routing.

use super::*;

/// Inputs threaded from preparation through continuation, recording, and
/// the terminal stage of `handle_text_response`.
pub(super) struct PreparedTextResponse {
    pub(super) text: String,
    pub(super) proposed_plan: Option<String>,
    pub(super) final_text: String,
    pub(super) recovery_pass_response: bool,
    pub(super) tool_free_recovery_pass: bool,
    pub(super) navigation_summary_valid: bool,
    pub(super) pseudo_tool_call_markup_detected: bool,
    pub(super) denied_interview_plan_retry: bool,
    pub(super) denied_interview_recovery_retry: bool,
    pub(super) defer_no_ready_plan_hint: bool,
}

pub(super) enum TextPreparationOutcome {
    Done(TurnHandlerOutcome),
    Prepared(PreparedTextResponse),
}

impl TurnProcessingContext<'_> {
    /// Strip provider noise and plan-mode markup, run the tool-free
    /// planning salvage block, and compute the denied-interview flags.
    pub(super) async fn prepare_text_response(
        &mut self,
        text: String,
        proposed_plan: Option<String>,
        response_streamed: bool,
    ) -> anyhow::Result<TextPreparationOutcome> {
        let recovery_pass_response = self.is_recovery_active() && self.recovery_pass_used();
        let tool_free_recovery_pass = recovery_pass_response && self.recovery_is_tool_free();
        let navigation_summary_valid =
            !crate::agent::runloop::unified::turn::provider_noise::strip_provider_noise(&text)
                .trim()
                .is_empty();
        // Tool-free recovery normally ends the turn; navigation has one bounded
        // continuation below. Either path needs meaningful synthesis text.
        // Some providers (e.g. MiniMax) emit a noise prefix like `]<]minimax[>[`
        // before/instead of real content. When the model has nothing to
        // synthesize, this residue becomes the user-visible final answer — the
        // "agent just stops with garbage" symptom (checkpoints turn_609/613).
        // Strip known noise and, if nothing meaningful remains, substitute a
        // clear fallback so the user gets an actionable message instead of
        // provider noise.
        // Strip provider noise (e.g. MiniMax `]<]minimax[>[`) from ALL assistant
        // text — commentary, normal final answers, and recovery final answers.
        // This prevents noise from leaking into the user-visible output and,
        // more importantly, from being echoed back to the API via
        // `working_history` on follow-up calls (polluted context degrades
        // subsequent responses and contributes to post-tool follow-up
        // failures). For tool-free recovery passes, additionally substitute a
        // fallback when nothing meaningful remains after stripping.
        let text = if tool_free_recovery_pass {
            crate::agent::runloop::unified::turn::provider_noise::sanitize_recovery_answer(text)
        } else {
            crate::agent::runloop::unified::turn::provider_noise::strip_provider_noise(&text)
        };
        let mut proposed_plan = proposed_plan;
        let text = if proposed_plan.is_some() {
            strip_plan_persistence_policy_line(&text)
        } else {
            text
        };
        // Plan-mode salvage: a model with no tool schemas on the wire (or a
        // confused checkpoint) sometimes answers with XML-ish tool-call markup
        // as text. No textual parser could execute it, and in plan mode any
        // text ends the turn, so the raw markup became the user-visible final
        // answer and leaked into history, ATIF, and harness logs
        // (turn_887/turn_888). Strip the markup from the stored/visible text;
        // a bounded re-prompt below gives the model a chance to call tools
        // natively or present the plan instead.
        let pseudo_tool_call_markup_detected = self.is_planning_active()
            && !tool_free_recovery_pass
            && proposed_plan.is_none()
            && crate::agent::runloop::text_tools::contains_pseudo_tool_call_markers(&text);
        let mut text = if pseudo_tool_call_markup_detected {
            crate::agent::runloop::text_tools::strip_textual_tool_call_regions(&text)
                .trim()
                .to_string()
        } else {
            text
        };
        let recovery_plan_was_extracted = proposed_plan.is_some();
        if tool_free_recovery_pass && self.is_planning_active() {
            if proposed_plan.is_none() && looks_like_clarifying_question(&text) && !looks_like_attempted_plan(&text) {
                self.plan_session.recovery.outcome =
                    vtcode_core::exec::events::planning::PlanningOutcome::AwaitingInput;
                self.plan_session.recovery.input_prompt_shown = true;
                self.persist_planning_recovery().await?;
                self.handle_assistant_response(
                    text,
                    Vec::new(),
                    None,
                    response_streamed,
                    Some(uni::AssistantPhase::FinalAnswer),
                )?;
                self.finish_recovery_pass();
                return Ok(TextPreparationOutcome::Done(TurnHandlerOutcome::Break(TurnLoopResult::Completed {
                    plan_approved_execution_pending: false,
                })));
            }
            if proposed_plan.is_none() {
                if text.trim().is_empty() {
                    return Ok(TextPreparationOutcome::Done(
                        self.break_planning_recovery_with_handoff(
                            "the response did not contain exactly one completed <proposed_plan> block",
                            None,
                        )
                        .await?,
                    ));
                }
                proposed_plan = Some(text.clone());
                tracing::info!(
                    target: "vtcode.planning_workflow",
                    "treating unwrapped recovery text as a plan candidate for validation"
                );
            }
            // Prose-tolerant recovery: models often add a one-line intro
            // ("Here is the plan:") around an otherwise valid block. The
            // extractor already split `proposed_plan` from `text`, so drop the
            // surrounding prose and validate the plan instead of ending
            // Blocked. The plan-approval flow renders the plan once; the
            // intro carries no approval state.
            if recovery_plan_was_extracted && !text.trim().is_empty() {
                tracing::info!(
                    target: "vtcode.planning_workflow",
                    prose_len = text.trim().len(),
                    "dropping bounded surrounding prose around valid recovery plan block"
                );
                text.clear();
            }
        }
        let denied_interview_plan_retry = self.is_planning_active()
            && !tool_free_recovery_pass
            && proposed_plan.is_none()
            && !text.trim().is_empty()
            && self.plan_session.plan_synthesis_retry_allowed();
        let denied_interview_recovery_retry = self.is_planning_active()
            && tool_free_recovery_pass
            && proposed_plan.is_none()
            && self.plan_session.plan_synthesis_retry_allowed();
        let denied_interview_without_ready_plan = self.is_planning_active()
            && !tool_free_recovery_pass
            && self.plan_session.is_interview_denied()
            && proposed_plan.is_none()
            && !persisted_plan_is_ready(&self.tool_registry.planning_workflow_state()).await
            && !looks_like_clarifying_question(&text);
        let text = if denied_interview_without_ready_plan {
            crate::agent::runloop::unified::planning_workflow_state::PLANNING_WORKFLOW_NO_APPROVAL_READY_PLAN_HINT
                .to_string()
        } else {
            text
        };
        // Dead-end guard (checkpoint turn_912): decide whether this planning
        // response qualifies for the no-approval-ready hint, but DEFER the
        // append until terminality is known — the pseudo-tool-call reprompt
        // and stop-hook paths below can still return `Continue`, and storing
        // the hint before a continuation would leave stale "no approval-ready
        // plan" guidance in history for a turn that kept going. Clarifying
        // questions are excluded — the turn ends intentionally for the user's
        // answer — and the denied-interview path above already surfaced the
        // hint as the response text. Responses carrying a `proposed_plan` are
        // also excluded: the plan-validation/persistence branch owns their
        // terminal messaging.
        let defer_no_ready_plan_hint = self.is_planning_active()
            && !tool_free_recovery_pass
            && proposed_plan.is_none()
            && should_render_no_ready_plan_hint(denied_interview_without_ready_plan, &text)
            && !persisted_plan_is_ready(&self.tool_registry.planning_workflow_state()).await;
        Ok(TextPreparationOutcome::Prepared(PreparedTextResponse {
            final_text: text.clone(),
            text,
            proposed_plan,
            recovery_pass_response,
            tool_free_recovery_pass,
            navigation_summary_valid,
            pseudo_tool_call_markup_detected,
            denied_interview_plan_retry,
            denied_interview_recovery_retry,
            defer_no_ready_plan_hint,
        }))
    }
}
