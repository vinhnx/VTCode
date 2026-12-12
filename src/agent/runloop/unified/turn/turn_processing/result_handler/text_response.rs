//! Text-response outcome handling for a processed turn, including
//! completion-verification gating and recovery textual-tool-call salvage.

use super::*;

/// Handle a turn that produced a text response: verification accounting
/// and gating, recovery salvage, then the shared text-response handler.
#[allow(
    clippy::too_many_arguments,
    reason = "outcome handler mirrors the params fields it consumes"
)]
pub(super) async fn handle_text_response_result(
    ctx: &mut TurnProcessingContext<'_>,
    text: String,
    reasoning: Vec<vtcode_core::llm::providers::ReasoningSegment>,
    reasoning_details: Option<Vec<String>>,
    proposed_plan: Option<String>,
    response_streamed: bool,
    step_count: usize,
    repeated_tool_attempts: &mut helpers::LoopTracker,
    turn_modified_files: &mut BTreeSet<PathBuf>,
    tool_repeat_limit: usize,
) -> Result<TurnHandlerOutcome> {
    // Planning synthesis makes no workspace mutation, so a verification
    // checkpoint carried from an earlier build turn must not block the
    // `<proposed_plan>`. Without this, plan mode deadlocks: research
    // completes, but the plan draft counts towards the unverified-text
    // cap and the turn blocks every time.
    let is_planning_synthesis = proposed_plan.is_some() || ctx.is_planning_active();
    // Tool-free recovery synthesis cannot verify (tools are disabled
    // at the API level), so its texts bypass verification accounting
    // entirely: counting them toward the verification cap would punish
    // the model for obeying the recovery contract. Recovery budgets
    // bound this path instead, and the generic cap still refuses
    // unverified completion.
    let tool_free_synthesis = ctx.in_tool_free_recovery_synthesis();
    if !is_planning_synthesis && ctx.tool_registry.completion_verification_pending() {
        repeated_tool_attempts.mark_verification_pending();
    } else if ctx.tool_registry.has_current_completion_verification()
        || ctx.tool_registry.next_required_completion_verifier().is_none()
    {
        // Optional checker diagnostics cannot create new obligations;
        // retain explicit pending state when required checks remain.
        repeated_tool_attempts.mark_verification_complete();
    }
    if ctx.tool_registry.completion_verification_pending() && !is_planning_synthesis && !tool_free_synthesis {
        match ctx.handle_pending_verification_text_response(repeated_tool_attempts, &text, turn_modified_files)? {
            PendingVerificationTextOutcome::Block { reason } => {
                return Ok(TurnHandlerOutcome::Break(TurnLoopResult::Blocked { reason: Some(reason) }));
            }
            PendingVerificationTextOutcome::AutoVerify { command } => {
                let mut draft = CompletionDraft {
                    text,
                    reasoning,
                    reasoning_details,
                    response_streamed,
                    mutation_generation: ctx.tool_registry.completion_mutation_generation(),
                    user_messages: user_message_count(ctx.working_history),
                };
                let mut command = command;
                let mut results = Vec::new();
                let execution_ceiling = ctx
                    .tool_registry
                    .timeout_policy()
                    .ceiling_for(vtcode_core::tools::registry::ToolTimeoutCategory::LongRunningCommand)
                    .unwrap_or(Duration::from_secs(3600));
                let mut verifier_started_at: Option<Instant> = None;
                loop {
                    let control =
                        await_with_stop(ctx.ctrl_c_state, ctx.ctrl_c_notify, ctx.runtime_steering.poll_tool_control())
                            .await;
                    if let Some(stop) = stop_outcome(ctx.ctrl_c_state) {
                        return Ok(TurnHandlerOutcome::Break(stop));
                    }
                    if control.is_none()
                        || control == Some(vtcode_core::core::agent::runtime::RuntimeControl::StopRequested)
                    {
                        return Ok(TurnHandlerOutcome::Break(TurnLoopResult::Cancelled));
                    }
                    if !draft.is_current(ctx) {
                        // New steering or code invalidates the answer, not the owned check evidence.
                        return Ok(TurnHandlerOutcome::Continue);
                    }
                    if verifier_started_at.is_some_and(|started| started.elapsed() >= execution_ceiling) {
                        return Ok(block_verification_execution_limit(ctx, repeated_tool_attempts, &command).await);
                    }
                    if !ctx.tool_registry.completion_verification_pending() {
                        if !results.is_empty() {
                            // The draft predates these checks and may report an
                            // older failing run; label the chronology so the
                            // harness result never reads as contradicting it.
                            draft
                                .text
                                .push_str("\n\nHarness verification (run after this answer was drafted): ");
                            draft.text.push_str(&results.join("; "));
                            draft.text.push('.');
                        }
                        return ctx
                            .handle_text_response(
                                draft.text,
                                draft.reasoning,
                                draft.reasoning_details,
                                None,
                                draft.response_streamed,
                            )
                            .await;
                    }
                    let started = *verifier_started_at.get_or_insert_with(Instant::now);
                    let outcome = execute_harness_auto_verification(
                        &mut *ctx,
                        &mut *repeated_tool_attempts,
                        &mut *turn_modified_files,
                        step_count,
                        tool_repeat_limit,
                        command.clone(),
                    )
                    .await?;
                    if !matches!(outcome, TurnHandlerOutcome::Continue) {
                        return Ok(outcome);
                    }
                    if started.elapsed() >= execution_ceiling {
                        return Ok(block_verification_execution_limit(ctx, repeated_tool_attempts, &command).await);
                    }
                    if ctx.tool_registry.completion_verifier_passed(&command) {
                        results.push(format!("`{command}` exited 0"));
                        if let Some(next) = ctx.tool_registry.next_required_completion_verifier() {
                            command = next;
                            verifier_started_at = None;
                        }
                    }
                    // Running checks are resumed through write_stdin on the next iteration.
                    // Terminal failures and denied/lost results returned a blocked outcome above.
                }
            }
        }
    }

    if ctx.is_recovery_active()
        && ctx.recovery_pass_used()
        && ctx.recovery_is_tool_free()
        && (crate::agent::runloop::text_tools::detect_textual_tool_call(&text).is_some()
            || crate::agent::runloop::text_tools::contains_pseudo_tool_call_markers(&text))
    {
        // A complete, parseable textual tool call is an action attempt,
        // not a synthesis. Publishing the stripped preamble ("Applying
        // the fix now.") as the final answer would fabricate completion
        // while doing no work, so complete calls skip the prose-salvage
        // attempts below and take the contract-violation path: the
        // bounded retry asks for a plain-text summary, and the salvaged
        // prose feeds the labeled fallback instead of the canned answer.
        let attempted_complete_tool_call = crate::agent::runloop::text_tools::detect_textual_tool_call(&text).is_some();
        if !attempted_complete_tool_call {
            let cleaned = crate::agent::runloop::text_tools::strip_dsml_markup(&text).trim().to_string();
            // If DSML stripping produced a clean, markup-free text, use it.
            // Otherwise try stripping the entire detected non-DSML tool-call
            // region while preserving surrounding prose.
            if !cleaned.is_empty()
                && crate::agent::runloop::text_tools::detect_textual_tool_call(&cleaned).is_none()
                && !crate::agent::runloop::text_tools::contains_pseudo_tool_call_markers(&cleaned)
            {
                let _ = ctx
                    .renderer
                    .line(MessageStyle::Info, "[i] Cleaned recovery response (removed tool-call markup).");
                return ctx
                    .handle_text_response(cleaned, reasoning, reasoning_details, proposed_plan, response_streamed)
                    .await;
            }
            let cleaned = crate::agent::runloop::text_tools::strip_textual_tool_call_regions(&text)
                .trim()
                .to_string();
            if !cleaned.is_empty()
                && crate::agent::runloop::text_tools::detect_textual_tool_call(&cleaned).is_none()
                && !crate::agent::runloop::text_tools::contains_pseudo_tool_call_markers(&cleaned)
            {
                let _ = ctx
                    .renderer
                    .line(MessageStyle::Info, "[i] Cleaned recovery response (removed tool-call markup).");
                return ctx
                    .handle_text_response(cleaned, reasoning, reasoning_details, proposed_plan, response_streamed)
                    .await;
            }
        }
        // Both cleanup attempts failed (or the response attempted a
        // complete tool call, which skips the attempts above). Salvage
        // the best-effort stripped prose so an exhausted-retries
        // fallback can use it instead of the canned answer.
        let salvage = crate::agent::runloop::text_tools::strip_textual_tool_call_regions(
            &crate::agent::runloop::text_tools::strip_dsml_markup(&text),
        )
        .trim()
        .to_string();
        if ctx.is_planning_active() {
            if ctx.try_planning_violation_repair(&salvage)? {
                return Ok(TurnHandlerOutcome::Continue);
            }
            return ctx
                .break_planning_recovery_with_handoff(
                    "the synthesis response attempted tool-call markup",
                    (!salvage.is_empty()).then_some(salvage.as_str()),
                )
                .await;
        }
        ctx.harness_state.record_recovery_rejected_synthesis(salvage);
        return Ok(TurnHandlerOutcome::Break(TurnLoopResult::Blocked {
            reason: Some(RECOVERY_CONTRACT_VIOLATION_REASON.to_string()),
        }));
    }

    ctx.handle_text_response(text, reasoning, reasoning_details, proposed_plan, response_streamed)
        .await
}
