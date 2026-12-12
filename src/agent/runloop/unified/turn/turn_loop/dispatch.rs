//! Dispatch phase of `run_turn_loop`: post-response gates, tool-call
//! dispatch, and turn-outcome application.

use super::*;
use crate::agent::runloop::unified::turn::context::{TurnHandlerOutcome, TurnProcessingContext, TurnProcessingResult};
use crate::agent::runloop::unified::turn::turn_processing::{
    HandleTurnProcessingResultParams, force_planning_interview_for_turn, handle_turn_processing_result,
};

/// Outcome of the post-response gates.
pub(super) enum PostResponseGates {
    Proceed(TurnProcessingResult),
    /// Loop again without a result change.
    Retry,
    /// Terminal state recorded in `state.result`; break the loop.
    Break,
}

#[allow(
    clippy::too_many_arguments,
    reason = "post-response gates join the processing context, result, and loop state"
)]
pub(super) async fn run_post_response_gates(
    turn_processing_ctx: &mut TurnProcessingContext<'_>,
    mut processing_result: TurnProcessingResult,
    response_has_tool_calls: bool,
    response_content: Option<&str>,
    tool_free_recovery: bool,
    restore_status_left: Option<String>,
    restore_status_right: Option<String>,
    state: &mut TurnLoopState,
    turn_config: &crate::agent::runloop::unified::turn::turn_loop_helpers::PrecomputedTurnConfig,
) -> Result<PostResponseGates> {
    // When in tool-free recovery and the model returns no text (e.g. producing
    // tool calls that get discarded), retry with a more explicit directive
    // rather than immediately falling back to the deterministic final answer.
    let recovery_retry_count = turn_processing_ctx.recovery_retry_count();
    if tool_free_recovery
        && !turn_processing_ctx.is_planning_active()
        && matches!(processing_result, TurnProcessingResult::Empty { .. })
        && response_has_tool_calls
        && recovery_retry_count < MAX_RECOVERY_RETRIES
    {
        // The guard above requires `!is_planning_active()`, so the
        // non-plan-mode directives always apply here. `recovery_retry_count`
        // was captured before `retry_recovery_pass` increments it below, so
        // the first retry reads 0 and carries the base directive.
        turn_processing_ctx
            .working_history
            .push(uni::Message::system(recovery_retry_directive(recovery_retry_count).to_string()));
        turn_processing_ctx.retry_recovery_pass();
        return Ok(PostResponseGates::Retry);
    }
    // During the tool-free recovery pass, tools are disabled at the API
    // level, so an injected `request_user_input` interview call can never
    // be executed — it only trips the recovery contract guard and collapses
    // the turn to a dead-end fallback. Skip interview synthesis/forcing
    // here; the recovery synthesis can still produce a valid text answer.
    if turn_config.request_user_input_enabled && !tool_free_recovery {
        processing_result = force_planning_interview_for_turn(turn_processing_ctx, processing_result, response_content);
    }

    if let Some(flow) = handle_stale_approved_plan_pause(
        turn_processing_ctx,
        &mut state.repeated_tool_attempts,
        &mut state.turn_modified_files,
        &processing_result,
        state.step_count,
        turn_config.tool_repeat_limit,
    )
    .await?
    {
        match flow {
            ControlFlow::Continue(()) => return Ok(PostResponseGates::Retry),
            ControlFlow::Break(result_) => {
                state.result = result_;
                return Ok(PostResponseGates::Break);
            }
        }
    }

    // Restore input status if there are no tool calls (turn is completing)
    // This handles the case where defer_restore was set but no tool spinners will take over
    let has_tool_calls = matches!(processing_result, TurnProcessingResult::ToolCalls { .. });
    if !has_tool_calls {
        turn_processing_ctx.restore_input_status(restore_status_left, restore_status_right);
    }

    if has_tool_calls {
        turn_processing_ctx.set_phase(TurnPhase::ExecutingTools);
    } else {
        turn_processing_ctx.set_phase(TurnPhase::Finalizing);
    }
    Ok(PostResponseGates::Proceed(processing_result))
}

#[allow(
    clippy::too_many_arguments,
    reason = "tool dispatch mirrors the result-handler params"
)]
pub(super) async fn dispatch_tool_result<'a>(
    turn_processing_ctx: &'a mut TurnProcessingContext<'a>,
    processing_result: TurnProcessingResult,
    response_streamed: bool,
    state: &'a mut TurnLoopState,
    turn_config: &crate::agent::runloop::unified::turn::turn_loop_helpers::PrecomputedTurnConfig,
) -> Result<TurnHandlerOutcome> {
    handle_turn_processing_result(HandleTurnProcessingResultParams {
        ctx: turn_processing_ctx,
        processing_result,
        response_streamed,
        step_count: state.step_count,
        repeated_tool_attempts: &mut state.repeated_tool_attempts,
        turn_modified_files: &mut state.turn_modified_files,
        tool_repeat_limit: turn_config.tool_repeat_limit,
    })
    .await
}

/// Outcome of applying a turn outcome.
pub(super) enum DispatchOutcome {
    /// Loop again.
    Retry,
    /// Terminal state recorded in `state.result`; break the loop.
    Break,
}

#[allow(
    clippy::too_many_arguments,
    reason = "outcome application joins loop context, history, state, and usage"
)]
pub(super) async fn apply_turn_outcome(
    ctx: &mut TurnLoopContext<'_>,
    working_history: &mut Vec<uni::Message>,
    outcome: TurnHandlerOutcome,
    state: &mut TurnLoopState,
    tool_free_recovery: bool,
    response_usage: &Option<uni::Usage>,
) -> Result<DispatchOutcome> {
    // Record token usage before continuing or breaking
    ctx.context_manager.update_token_usage(response_usage.as_ref());
    #[cfg(debug_assertions)]
    ctx.context_manager.validate_token_tracking(response_usage.as_ref());

    match outcome {
        TurnHandlerOutcome::Continue => Ok(DispatchOutcome::Retry),
        TurnHandlerOutcome::SwitchPrimaryAgent(agent) => {
            // Primary-agent handoff after the turn. Plan *entry* selects the
            // plan agent without claiming an approved-plan execution turn;
            // plan→build/auto still uses the approved-plan path below.
            let plan_entry = is_plan_entry_handoff(&agent);
            state.pending_primary_agent = Some(agent);
            state.result = TurnLoopResult::Completed { plan_approved_execution_pending: !plan_entry };
            Ok(DispatchOutcome::Break)
        }
        TurnHandlerOutcome::SwitchPrimaryAgentWithPolicy { target } => {
            state.pending_plan_execution_target = Some(target);
            state.result = TurnLoopResult::Completed { plan_approved_execution_pending: true };
            Ok(DispatchOutcome::Break)
        }
        TurnHandlerOutcome::BreakWithPolicy { result: outcome_result, target } => {
            state.pending_plan_execution_target = Some(target);
            state.result = outcome_result;
            Ok(DispatchOutcome::Break)
        }
        TurnHandlerOutcome::Break(outcome_result) => {
            match normalize_recovery_break(ctx, working_history, outcome_result, tool_free_recovery).await {
                ControlFlow::Continue(()) => Ok(DispatchOutcome::Retry),
                ControlFlow::Break(r) => {
                    state.result = r;
                    Ok(DispatchOutcome::Break)
                }
            }
        }
    }
}
