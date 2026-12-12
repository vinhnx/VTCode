//! Pre-request phase of `run_turn_loop`: planning-exit trigger, monetary
//! budget validation, native compaction, and the text-response cap.

use super::*;

/// Outcome of the pre-request phase.
pub(super) enum PreRequestOutcome {
    /// Proceed to context construction and the LLM request.
    Proceed,
    /// Terminal state recorded in `state.result`; break the loop.
    Break,
}

#[allow(
    clippy::too_many_arguments,
    reason = "pre-request joins loop context, history, state, and request identity"
)]
pub(super) async fn prepare_turn_request(
    ctx: &mut TurnLoopContext<'_>,
    working_history: &mut Vec<uni::Message>,
    state: &mut TurnLoopState,
    active_model: &str,
    context_budget: usize,
) -> Result<PreRequestOutcome> {
    let transition = maybe_handle_planning_exit_trigger(
        ctx.renderer,
        ctx.tool_registry,
        ctx.plan_session,
        ctx.handle,
        working_history,
        ctx.auto_finish_planning_attempted,
        crate::agent::runloop::unified::planning_workflow::PlanningExitContext {
            session: ctx.session,
            ctrl_c_state: ctx.ctrl_c_state,
            ctrl_c_notify: ctx.ctrl_c_notify,
            vt_cfg: effective_vt_cfg(ctx.vt_cfg, &ctx.live_vt_cfg),
            skip_confirmations: ctx.skip_confirmations,
            full_auto: ctx.full_auto,
            context_usage_percent: ctx.context_manager.context_usage_percent(context_budget),
            auto_agent_active: ctx
                .active_primary_agent
                .active()
                .name()
                .eq_ignore_ascii_case(vtcode_config::builtin_primary_auto_agent().name.as_str()),
            telemetry: crate::agent::runloop::unified::planning_workflow::PlanApprovalTelemetryContext {
                emitter: ctx.harness_emitter,
                thread_id: &ctx.harness_state.run_id.0,
                turn_id: &ctx.harness_state.turn_id.0,
            },
        },
    )
    .await?;

    if transition.should_break() {
        let (loop_result, target) = transition.into_result_and_target();
        state.result = loop_result;
        state.pending_plan_execution_target = target;
        return Ok(PreRequestOutcome::Break);
    }

    // Shared config view for the budget check and compaction decisions
    // below; the borrow ends before the request context is constructed.
    let vt_cfg = effective_vt_cfg(ctx.vt_cfg, &ctx.live_vt_cfg);
    // A configured monetary budget is an enforcement contract. Validate
    // pricing before any compaction path because native compaction can
    // itself dispatch a provider request.
    if let Some(max_budget_usd) = vt_cfg.and_then(|cfg| cfg.agent.harness.max_budget_usd)
        && let Err(error) = vtcode_core::llm::usage_cost::require_budget_pricing(
            ctx.provider_client.name(),
            active_model,
            Some(max_budget_usd),
        )
    {
        state.result = TurnLoopResult::Blocked { reason: Some(error.to_string()) };
        return Ok(PreRequestOutcome::Break);
    }
    if let Some(blocked) = compaction::compact_before_request(
        ctx,
        working_history,
        &mut state.turn_history_start_len,
        &mut state.repeated_tool_attempts,
        active_model,
        context_budget,
    )
    .await
    {
        state.result = blocked;
        return Ok(PreRequestOutcome::Break);
    }

    // Anti-runaway guard: cap consecutive text-only responses without
    // admitted tool progress (see `text_cap` for the observed failure mode).
    if let Some(capped) = enforce_text_response_cap(ctx, &mut *working_history, state.turn_history_start_len) {
        state.stopped_at_text_cap = true;
        state.result = capped;
        return Ok(PreRequestOutcome::Break);
    }
    Ok(PreRequestOutcome::Proceed)
}
