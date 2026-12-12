//! Bounded retry gates after a text response is recorded: denied-interview
//! plan synthesis retries, the pseudo-tool-call reprompt, and untagged
//! plan validation/promotion.

use super::*;

impl TurnProcessingContext<'_> {
    /// Run the post-recording retry gates in order. `Some(outcome)` is
    /// terminal for this turn; `None` falls through to the terminal stage.
    #[allow(
        clippy::too_many_arguments,
        reason = "retry gates join the prepared flags and the plan candidate"
    )]
    pub(super) async fn run_text_retry_gates(
        &mut self,
        final_text: &str,
        proposed_plan: &mut Option<String>,
        denied_interview_recovery_retry: bool,
        denied_interview_plan_retry: bool,
        pseudo_tool_call_markup_detected: bool,
        tool_free_recovery_pass: bool,
    ) -> anyhow::Result<Option<TurnHandlerOutcome>> {
        // A tool-free pass is normally terminal, but a permanently denied
        // interview has one additional bounded contract: it must produce a
        // real draft before the user can approve anything. If the provider
        // ignored the recovery directive and returned prose without a plan,
        // retry once while tools remain disabled instead of ending mid-turn
        // with no approval-ready draft.
        //
        // EXCEPTION: if the text is a clarifying question (the text-mode
        // equivalent of the unavailable interview modal), end the turn so the
        // user can answer it. Forcing plan synthesis here would suppress the
        // question and proceed to propose a plan without user input
        // (checkpoint turn_856).
        if denied_interview_recovery_retry {
            if looks_like_clarifying_question(final_text) {
                tracing::info!(
                    target: "vtcode.planning_workflow",
                    "denied interview recovery produced a clarifying question; ending turn for user input instead of retrying plan synthesis"
                );
                // Fall through to normal turn completion — the question is
                // already in working_history as the assistant's final answer.
            } else if self.retry_denied_interview_plan_synthesis() {
                tracing::info!(
                    target: "vtcode.planning_workflow",
                    "retrying tool-free synthesis after denied interview returned no plan"
                );
                // The text above already incremented the generic text-response
                // streak; queue one bounded allowance so the scheduled retry
                // is not immediately cancelled by the cap on the next loop.
                self.plan_session.queue_bounded_planning_follow_up();
                return Ok(Some(TurnHandlerOutcome::Continue));
            }
        }

        // A permanent interview denial is different from a cancelled
        // interview: the model must still produce a real draft before the
        // user can approve it. The denial diagnostic is advisory, so some
        // models answer only with "type yes" instead of emitting a plan.
        // Give that response one bounded synthesis retry. This keeps the
        // approval path draft-backed without re-enabling the unavailable
        // interview tool or allowing an unbounded continuation loop.
        //
        // EXCEPTION: a clarifying question is the text-mode equivalent of
        // the unavailable interview modal — end the turn for user input
        // instead of suppressing it with a forced synthesis retry.
        if denied_interview_plan_retry && !looks_like_clarifying_question(final_text) {
            self.plan_session.mark_plan_synthesis_retry_used();
            self.push_system_message(DENIED_INTERVIEW_PLAN_SYNTHESIS_RETRY_DIRECTIVE);
            tracing::info!(
                target: "vtcode.planning_workflow",
                "retrying denied interview response as a bounded plan synthesis"
            );
            // See the tool-free branch above: allow the queued retry through
            // the generic text-response cap.
            self.plan_session.queue_bounded_planning_follow_up();
            return Ok(Some(TurnHandlerOutcome::Continue));
        }

        // Plan-mode pseudo-tool-call reprompt: a model with no tool schemas on
        // the wire (or a confused checkpoint) sometimes emits XML-ish
        // tool-call markup as text. No textual parser could execute it, and in
        // plan mode any text ends the turn, so the raw markup previously
        // became the user-visible final answer and leaked into history, ATIF,
        // and harness logs (turn_887/turn_888). The markup was already stripped
        // from the stored text above; give the model a bounded chance to call
        // tools natively or present the plan instead of ending mid-turn with
        // cleaned-up prose. When the reprompt budget is exhausted, fall through
        // to normal turn completion — the already-stripped text guarantees raw
        // markup never reaches the user.
        if pseudo_tool_call_markup_detected && self.plan_session.plan_pseudo_tool_call_reprompt_allowed() {
            self.plan_session.mark_plan_pseudo_tool_call_reprompt_used();
            self.push_system_message(PLAN_PSEUDO_TOOL_CALL_REPROMPT_DIRECTIVE);
            tracing::info!(
                target: "vtcode.planning_workflow",
                "re-prompting after pseudo-tool-call markup in plan mode"
            );
            // Bounded reprompt with its own budget; queue one cap allowance
            // so the cleanup pass is not blocked by the streak it just grew.
            self.plan_session.queue_bounded_planning_follow_up();
            return Ok(Some(TurnHandlerOutcome::Continue));
        }

        // Untagged plan-like text in normal planning mode (checkpoint
        // turn_1075): the model emitted a markdown plan without
        // `<proposed_plan>` tags, so extraction produced no candidate and the
        // turn would end with only the generic no-ready-plan hint. Route it
        // through the same bounded validation-repair path as tagged drafts
        // so the model learns the canonical step contract instead of
        // repeating the tagless shape every turn. Tool-free recovery keeps
        // its own salvage path above; clarifying questions still end the
        // turn for user input.
        //
        // A tagless draft that already validates promotes to a plan candidate
        // (mirroring the tool-free salvage above) so a complete plan is not
        // discarded with a planless hint just for missing tags. The interim
        // continuation and planless-hint branches below are skipped once a
        // candidate exists.
        if self.is_planning_active()
            && !tool_free_recovery_pass
            && proposed_plan.is_none()
            && !final_text.trim().is_empty()
            && !looks_like_clarifying_question(final_text)
            && looks_like_attempted_plan(final_text)
        {
            let validation = validate_plan_content(final_text);
            if !validation.is_ready() {
                let error = PlanArtifactError::Invalid {
                    reasons: validation.reasons().join("; "),
                    report: Box::new(validation),
                };
                if self.plan_session.plan_validation_repair_allowed() {
                    self.plan_session.mark_plan_validation_repair_used();
                    tracing::warn!(
                        target: "vtcode.planning_workflow",
                        error = %error,
                        repair_scheduled = true,
                        untagged = true,
                        "untagged plan-like text in planning mode; scheduling bounded repair"
                    );
                    append_rejected_plan_draft_to_last_assistant(self.working_history, final_text);
                    let directive = plan_repair_directive_for_error(&error);
                    self.push_system_message(directive);
                    return Ok(Some(TurnHandlerOutcome::Continue));
                }
                return Ok(Some(self.reject_plan_artifact(error, final_text, false).await?));
            }
            tracing::info!(
                target: "vtcode.planning_workflow",
                untagged = true,
                "untagged plan-like text validated; promoting to plan candidate"
            );
            *proposed_plan = Some(final_text.to_string());
        }
        Ok(None)
    }
}
