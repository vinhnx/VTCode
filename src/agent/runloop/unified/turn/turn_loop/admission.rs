//! Per-iteration admission and setup for `run_turn_loop`: stop/steering
//! gates, settings application, planning-entry trigger, Build/Plan mode
//! switching, and the per-iteration model/budget/provider derivation.

use super::*;
use crate::agent::runloop::unified::turn::turn_processing::resolve_effective_request_model;

/// Outcome of one iteration's admission phase.
pub(super) enum IterationAdmission {
    /// Proceed with the derived per-iteration request identity.
    Proceed {
        active_model: String,
        context_budget: usize,
        provider_name: String,
    },
    /// Terminal state recorded in `state.result`; break the loop.
    Break,
}

#[allow(
    clippy::too_many_arguments,
    reason = "admission joins loop context, history, state, and config"
)]
pub(super) async fn admit_turn_iteration(
    ctx: &mut TurnLoopContext<'_>,
    working_history: &mut Vec<uni::Message>,
    state: &mut TurnLoopState,
    turn_config: &mut crate::agent::runloop::unified::turn::turn_loop_helpers::PrecomputedTurnConfig,
) -> Result<IterationAdmission> {
    if let Some(stop) = crate::agent::runloop::unified::stop_requests::stop_outcome(ctx.ctrl_c_state) {
        state.result = stop;
        return Ok(IterationAdmission::Break);
    }
    let settings_applied =
        apply_mid_turn_settings(ctx, working_history, turn_config, &mut state.turn_history_start_len).await?;
    if handle_steering_messages(ctx, working_history, &mut state.result).await? {
        return Ok(IterationAdmission::Break);
    }
    if ctx.session_stats.navigation_recovery.blocked() {
        state.result = TurnLoopResult::Blocked {
            reason: Some(crate::agent::runloop::unified::state::NAVIGATION_RECOVERY_BLOCK_REASON.to_string()),
        };
        return Ok(IterationAdmission::Break);
    }
    if settings_applied {
        // Double-check the new model receives the updated prompt verbatim
        // before the next LLM request is built: fresh steered input must
        // sit at the tail after compaction plus resume, not summarized away.
        verify_mid_turn_prompt_received(working_history, state.turn_history_start_len);
    }

    // A permanent interview denial can happen after this turn's initial
    // config snapshot (for example when the model's plan response
    // triggers the inline interview). Keep the parser and request builder
    // on the same capability set immediately; otherwise this turn can
    // still inject another `request_user_input` call even though the
    // catalog has already removed it.
    if ctx.plan_session.is_interview_denied() {
        turn_config.request_user_input_enabled = false;
    }

    state.step_count += 1;
    ctx.telemetry.record_turn();

    if maybe_handle_planning_enter_trigger(ctx, working_history, state.step_count, &mut state.result).await? {
        return Ok(IterationAdmission::Break);
    }

    // Build<->Plan auto-switch mid-turn (see `settings` for the starvation report).
    apply_mid_turn_mode_switch(ctx, &mut state.last_planning_active, turn_config);

    // The settings application and Build↔Plan mode switch above are the
    // only points that can change the request identity mid-iteration:
    // nothing after this line mutates `config.model`, the active primary
    // agent, or the live config, so derive the effective model, context
    // budget, and provider identity once and reuse them for the planning
    // exit, budget check, compaction, and telemetry below. `vt_cfg` is
    // re-read where needed: it borrows `ctx`, which is taken `&mut` by
    // the tool-loop-limit handler and request-context construction.
    let active_model = resolve_effective_request_model(&ctx.config.model, ctx.active_primary_agent.active());
    let context_budget = vtcode_core::compaction::effective_context_budget(
        effective_vt_cfg(ctx.vt_cfg, &ctx.live_vt_cfg),
        ctx.provider_client.as_ref(),
        &active_model,
    );
    let provider_name = ctx.provider_client.name().to_string();
    Ok(IterationAdmission::Proceed { active_model, context_budget, provider_name })
}
