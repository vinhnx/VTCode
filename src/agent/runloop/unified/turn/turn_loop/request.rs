//! Request phase of `run_turn_loop`: turn-processing context construction,
//! proactive guards, the LLM request, and response intake (usage, budget,
//! plan-condense retry, and response parsing).

use super::*;
use crate::agent::runloop::unified::turn::context::TurnHandlerOutcome;
use crate::agent::runloop::unified::turn::guards::run_proactive_guards;
use crate::agent::runloop::unified::turn::turn_processing::{execute_llm_request, process_llm_response};

/// Values the request phase hands to the dispatch phase.
pub(super) struct TurnRequestProceed<'a> {
    pub(super) turn_processing_ctx: crate::agent::runloop::unified::turn::context::TurnProcessingContext<'a>,
    pub(super) processing_result: crate::agent::runloop::unified::turn::context::TurnProcessingResult,
    pub(super) response_usage: Option<uni::Usage>,
    pub(super) response_streamed: bool,
    pub(super) tool_free_recovery: bool,
    pub(super) restore_status_left: Option<String>,
    pub(super) restore_status_right: Option<String>,
    pub(super) response_has_tool_calls: bool,
    pub(super) response_content: Option<String>,
}

/// Outcome of the request phase.
pub(super) enum TurnRequestPhase<'a> {
    Proceed(Box<TurnRequestProceed<'a>>),
    /// Loop again without a result change.
    Retry,
    /// Terminal state recorded in `state.result`; break the loop.
    Break,
}

#[allow(
    clippy::too_many_arguments,
    reason = "request phase joins loop context, history, state, config, and request identity"
)]
pub(super) async fn execute_turn_request<'a>(
    ctx: &'a mut TurnLoopContext<'_>,
    working_history: &'a mut Vec<uni::Message>,
    state: &mut TurnLoopState,
    turn_config: &crate::agent::runloop::unified::turn::turn_loop_helpers::PrecomputedTurnConfig,
    active_model: &str,
    provider_name: &str,
) -> Result<TurnRequestPhase<'a>> {
    // Clone validation cache arc to avoid borrow conflict
    let validation_cache = ctx.session_stats.validation_cache.clone();

    // Prepare turn processing context
    // Capture input status state before constructing the context, which
    // mutably borrows the turn loop context for the request lifetime.
    let restore_status_left = ctx.input_status_state.left.clone();
    let restore_status_right = ctx.input_status_state.right.clone();
    let mut turn_processing_ctx = ctx.as_turn_processing_context(working_history);

    // === PROACTIVE GUARDS (HP-2: Pre-request checks) ===
    run_proactive_guards(&mut turn_processing_ctx, state.step_count).await?;

    match turn_processing_ctx.admit_planning_recovery_request(active_model).await {
        Ok(true) => {}
        Ok(false) => {
            match turn_processing_ctx
                .await_planning_recovery_input("The planning recovery allowance is exhausted.")
                .await?
            {
                TurnHandlerOutcome::Continue => return Ok(TurnRequestPhase::Retry),
                TurnHandlerOutcome::Break(outcome) => {
                    state.result = outcome;
                    return Ok(TurnRequestPhase::Break);
                }
                _ => {
                    state.result = TurnLoopResult::Blocked { reason: Some("planning awaiting input".into()) };
                    return Ok(TurnRequestPhase::Break);
                }
            }
        }
        Err(error) => {
            turn_processing_ctx.plan_session.recovery.outcome =
                vtcode_core::exec::events::planning::PlanningOutcome::AwaitingInput;
            turn_processing_ctx.renderer.line(
                MessageStyle::Error,
                &format!("Planning could not save recovery state. Retry after fixing persistence. Details: {error}"),
            )?;
            state.result = TurnLoopResult::Blocked {
                reason: Some("planning persistence failed; awaiting input".into()),
            };
            return Ok(TurnRequestPhase::Break);
        }
    }

    // Execute the LLM request
    turn_processing_ctx.set_phase(TurnPhase::Requesting);
    // `active_model` is the per-iteration resolution from above; the
    // proactive guards between there and here cannot change the model.
    let recovery_pass = turn_processing_ctx.consume_recovery_pass();

    let tool_free_recovery = recovery_pass && turn_processing_ctx.recovery_is_tool_free();
    // Capture input status state for potential restoration after a
    // pre-request block or provider failure.
    // Cache-gap advisory (Phase E1): warn once per gap when the user
    // paused long enough for the provider prompt cache to have expired,
    // so this request may unexpectedly re-pay full input cost.
    if let Some(threshold) = turn_processing_ctx.vt_cfg.and_then(|cfg| {
        cfg.prompt_cache.gap_threshold_secs_for_route(
            provider_name,
            active_model,
            turn_processing_ctx.provider_client.requested_prompt_cache_ttl(active_model),
        )
    }) {
        let threshold = Duration::from_secs(threshold);
        if turn_processing_ctx.session_stats.total_usage().cached_input_tokens > 0
            && let Some(elapsed) = turn_processing_ctx.session_stats.cache_gap_exceeds(threshold)
        {
            let _ = turn_processing_ctx.renderer.line(
            MessageStyle::Info,
            &format!(
                "~{} since the last request; the provider prompt cache may have expired, so this request may rebuild cached input.",
                vtcode_core::llm::request_gap::format_gap(elapsed)
            ),
        );
        }
    }
    turn_processing_ctx.session_stats.note_request_sent();

    let suppress_unverified_output = turn_processing_ctx.tool_registry.completion_verification_pending();
    let request_result = if suppress_unverified_output
        || turn_processing_ctx
            .config
            .provider
            .eq_ignore_ascii_case(vtcode_core::copilot::COPILOT_PROVIDER_KEY)
    {
        turn_processing_ctx
            .execute_llm_request_with_options(
                state.step_count,
                active_model,
                tool_free_recovery.then_some(RECOVERY_SYNTHESIS_MAX_TOKENS),
                tool_free_recovery,
                None, // parallel_cfg_opt
                suppress_unverified_output,
                Some(&mut state.repeated_tool_attempts),
            )
            .await
    } else {
        execute_llm_request(
            &mut turn_processing_ctx,
            state.step_count,
            active_model,
            tool_free_recovery.then_some(RECOVERY_SYNTHESIS_MAX_TOKENS),
            tool_free_recovery,
            None, // parallel_cfg_opt
        )
        .await
    };
    let (response, response_streamed) = match request_result {
        Ok(val) => val,
        Err(err) => {
            match handle_llm_request_error(
                &mut turn_processing_ctx,
                &err,
                state.step_count,
                state.turn_history_start_len,
                restore_status_left.clone(),
                restore_status_right.clone(),
                tool_free_recovery,
            )
            .await?
            {
                ControlFlow::Continue(()) => return Ok(TurnRequestPhase::Retry),
                ControlFlow::Break(r) => {
                    state.result = r;
                    return Ok(TurnRequestPhase::Break);
                }
            }
        }
    };

    if let Some(stop) = crate::agent::runloop::unified::stop_requests::stop_outcome(turn_processing_ctx.ctrl_c_state) {
        state.result = stop;
        return Ok(TurnRequestPhase::Break);
    }
    turn_processing_ctx.record_planning_response(&response).await?;

    // Track turn usage and context pressure before later processing borrows `response`.
    let response_usage = response.usage.clone();
    // Usage normalization and pricing must follow the provider instance
    // that will serve the request. Configuration may contain an alias or
    // an inferred route, while the provider trait is authoritative. The
    // per-iteration `provider_name` binding is that provider's identity.
    record_response_usage(
        &mut turn_processing_ctx,
        provider_name,
        &mut state.turn_usage,
        response_usage.as_ref(),
        &response.finish_reason,
    );
    if let Some(blocked) =
        enforce_response_budget(&mut turn_processing_ctx, provider_name, active_model, response_usage.as_ref()).await
    {
        state.result = blocked;
        return Ok(TurnRequestPhase::Break);
    }
    if !response.tool_references.is_empty() {
        turn_processing_ctx
            .tool_catalog
            .note_tool_references(turn_processing_ctx.tools, &response.tool_references)
            .await;
    }

    {
        if turn_processing_ctx.is_planning_active() {
            turn_processing_ctx.plan_session.increment_turns();
        }
    }

    // Plan-mode robustness: if the planning synthesis was truncated at the
    // model's output token limit, the emitted plan is incomplete ("cut off
    // mid-flight"). Rather than accept a partial plan or re-enter the
    // recovery path (which previously looped forever), ask for a tighter
    // spec and retry once. Bounded so a genuinely oversized plan cannot
    // loop. The policy lives in the planning-workflow facade so this loop
    // stays free of plan-mode specifics.
    let planning_active = turn_processing_ctx.is_planning_active();
    if crate::agent::runloop::unified::planning_workflow::maybe_condense_truncated_plan(
        &mut *turn_processing_ctx.working_history,
        &mut *turn_processing_ctx.renderer,
        planning_active,
        tool_free_recovery,
        &mut state.plan_condense_attempts,
        &response,
    ) {
        return Ok(TurnRequestPhase::Retry);
    }

    // A successful provider response may race the user's stop. Never admit
    // its tools or planning continuation after that stop is accepted.
    if let Some(stop) = crate::agent::runloop::unified::stop_requests::stop_outcome(turn_processing_ctx.ctrl_c_state) {
        state.result = stop;
        return Ok(TurnRequestPhase::Break);
    }
    // Process the LLM response
    let processing_result_outcome = {
        let allow_plan_interview = turn_processing_ctx.is_planning_active()
            && turn_config.request_user_input_enabled
            && crate::agent::runloop::unified::turn::turn_processing::planning_workflow_interview_ready(
                turn_processing_ctx.session_stats,
                turn_processing_ctx.plan_session,
            );
        process_llm_response(
            &response,
            turn_processing_ctx.renderer,
            turn_processing_ctx.working_history.len(),
            turn_processing_ctx.is_planning_active(),
            allow_plan_interview,
            turn_config.request_user_input_enabled,
            !tool_free_recovery,
            Some(&validation_cache),
            Some(turn_processing_ctx.tool_registry),
        )
    };
    let processing_result = match processing_result_outcome {
        Ok(result) => result,
        Err(err) => {
            match handle_response_parse_error(
                &mut turn_processing_ctx,
                err,
                state.step_count,
                state.turn_history_start_len,
                restore_status_left.clone(),
                restore_status_right.clone(),
            )
            .await?
            {
                ControlFlow::Continue(()) => return Ok(TurnRequestPhase::Retry),
                ControlFlow::Break(r) => {
                    state.result = r;
                    return Ok(TurnRequestPhase::Break);
                }
            }
        }
    };
    let response_has_tool_calls = response.tool_calls.as_ref().is_some_and(|tc| !tc.is_empty());
    let response_content = response.content;
    Ok(TurnRequestPhase::Proceed(Box::new(TurnRequestProceed {
        turn_processing_ctx,
        processing_result,
        response_usage,
        response_streamed,
        tool_free_recovery,
        restore_status_left,
        restore_status_right,
        response_has_tool_calls,
        response_content,
    })))
}
