//! Post-loop finalization for `run_turn_loop`: terminal stop override,
//! verification/preflight blocking, final-response guarantees, deferred
//! plan-entry switch application, and `TurnLoopOutcome` assembly.

use std::collections::HashSet;

use super::*;

/// Run the post-loop finalization phases and assemble the turn outcome.
#[allow(clippy::too_many_arguments, reason = "finalization joins the loop's terminal state")]
pub(super) async fn finalize_turn_loop_outcome(
    ctx: &mut TurnLoopContext<'_>,
    working_history: &mut Vec<uni::Message>,
    mut result: TurnLoopResult,
    pending_primary_agent: &mut Option<String>,
    pending_plan_execution_target: &mut Option<crate::agent::runloop::unified::planning_workflow::PlanExecutionTarget>,
    repeated_tool_attempts: &mut LoopTracker,
    turn_modified_files: BTreeSet<PathBuf>,
    touched_at_turn_start: &HashSet<String>,
    turn_history_start_len: usize,
    stopped_at_text_cap: bool,
    turn_usage: &HarnessUsage,
) -> Result<TurnLoopOutcome> {
    if let Some(stop) = crate::agent::runloop::unified::stop_requests::stop_outcome(ctx.ctrl_c_state) {
        result = stop;
        *pending_primary_agent = None;
        *pending_plan_execution_target = None;
    }
    if !ctx.is_planning_active()
        && matches!(result, TurnLoopResult::Completed { plan_approved_execution_pending: false })
        && ctx.tool_registry.completion_verification_pending()
    {
        repeated_tool_attempts.mark_verification_pending();
        ctx.session_stats
            .set_verification_snapshot(repeated_tool_attempts.verification_snapshot());
        result = TurnLoopResult::Blocked {
            reason: Some(ctx.tool_registry.unverified_completion_reason()),
        };
    }
    // A terminal or failed synthesis cannot leave a stale resume grant for an internal follow-up.
    ctx.session_stats.navigation_recovery.consume();
    ctx.session_stats.preflight_recovery.finish_corrective_turn();
    if ctx.session_stats.preflight_recovery.exhausted()
        && !ctx.harness_state.turn_refused()
        && matches!(result, TurnLoopResult::Completed { plan_approved_execution_pending: false })
        && pending_primary_agent.is_none()
        && pending_plan_execution_target.is_none()
    {
        result = TurnLoopResult::Blocked {
        reason: Some("Automatic preflight validation recovery stopped after one corrective turn without a successful correction. Type continue to resume with corrected arguments.".to_string()),
    };
    }
    if let TurnLoopResult::Blocked { reason } = &result {
        ensure_blocked_turn_response(
            ctx,
            working_history,
            turn_history_start_len,
            reason.as_deref().unwrap_or("blocked"),
        )?;
    }

    // An approved-plan handoff or plan-entry handoff is a completed control-
    // flow turn, not a user-visible assistant turn. Its follow-up request is
    // constructed by the outer session loop, so requiring a final assistant
    // response here would convert the handoff into `Blocked` before the
    // implementation/planning turn can start.
    //
    // Consume the deferred plan-entry switch *before* the guard: mid-turn
    // `start_planning` queues it without breaking the turn, and the handoff
    // must be exempt like an explicit `SwitchPrimaryAgent("plan")`.
    let deferred_plan_entry_switch = ctx.plan_session.take_plan_entry_agent_switch()
        && !matches!(result, TurnLoopResult::Cancelled | TurnLoopResult::Exit);
    let primary_agent_handoff = is_primary_agent_handoff(
        pending_primary_agent.as_deref(),
        pending_plan_execution_target.as_ref(),
        deferred_plan_entry_switch,
    );
    let final_response_was_fallback = if completed_turn_requires_final_response(&result, primary_agent_handoff) {
        ensure_completed_turn_response(ctx, working_history, turn_history_start_len)?
    } else {
        ctx.harness_state.final_response_was_fallback()
    };
    convert_fallback_completion(
        ctx,
        &mut result,
        primary_agent_handoff,
        final_response_was_fallback,
        working_history,
        turn_history_start_len,
    );

    // Apply the deferred plan-entry agent switch at this turn boundary unless
    // a stronger handoff (approved-plan policy target / explicit switch) owns
    // the boundary. Apply on Blocked too: plan mode often blocks tools in the
    // entry turn, and discarding here would leave the build agent selected
    // forever while planning stays active.
    if deferred_plan_entry_switch {
        if pending_primary_agent.is_none() && pending_plan_execution_target.is_none() {
            *pending_primary_agent =
                Some(crate::agent::runloop::unified::planning_workflow_state::PLAN_PRIMARY_AGENT_NAME.to_string());
            tracing::info!(
                target: "vtcode.planning_workflow",
                switch_path = "plan_entry",
                agent = %crate::agent::runloop::unified::planning_workflow_state::PLAN_PRIMARY_AGENT_NAME,
                "Applying deferred plan primary-agent switch after turn boundary"
            );
        } else {
            tracing::info!(
                target: "vtcode.planning_workflow",
                switch_path = "plan_entry",
                has_primary_agent = pending_primary_agent.is_some(),
                has_plan_execution_target = pending_plan_execution_target.is_some(),
                "Discarding deferred plan primary-agent switch; stronger handoff owns the boundary"
            );
        }
    }

    ctx.renderer.flush_compact_command_group();
    ctx.renderer.end_session_poll_run();
    // Exactly one clock per turn: intermediate agent responses rendered above
    // (pre-tool commentary, plan prose) leave the footer pending, and this
    // stamp closes the turn's final message.
    if let Err(err) = ctx.renderer.finish_turn_message_timestamp() {
        tracing::debug!(error = %err, "turn timestamp footer emission failed");
    }
    ctx.set_phase(TurnPhase::Finalizing);
    finalize_turn(ctx, working_history, &result, turn_usage).await;

    ctx.session_stats.record_turn_completed();
    let plan_approved_execution_pending =
        matches!(&result, TurnLoopResult::Completed { plan_approved_execution_pending: true });
    ctx.session_stats
        .set_verification_snapshot(repeated_tool_attempts.verification_snapshot());
    let in_progress_sessions = if matches!(result, TurnLoopResult::Cancelled | TurnLoopResult::Exit) {
        Vec::new()
    } else {
        crate::agent::runloop::unified::stop_requests::await_with_stop(
            ctx.ctrl_c_state,
            ctx.ctrl_c_notify,
            ctx.tool_registry.in_progress_exec_sessions(4),
        )
        .await
        .unwrap_or_default()
    };
    let turn_diagnostics = ctx
        .harness_state
        .snapshot_turn_diagnostics(turn_usage.clone(), repeated_tool_attempts.low_signal_tool_calls)
        .with_in_progress_exec_sessions(in_progress_sessions);
    let mut turn_touched_files: BTreeSet<PathBuf> = turn_modified_files.clone();
    for touched in ctx.session_stats.recent_touched_files() {
        let trimmed = touched.trim();
        if !trimmed.is_empty() && !touched_at_turn_start.contains(trimmed) {
            turn_touched_files.insert(PathBuf::from(trimmed));
        }
    }
    let model_response = if final_response_was_fallback {
        None
    } else {
        responses::latest_final_assistant_response(working_history, turn_history_start_len)
    };
    let (final_model_response, capped_model_response) = if stopped_at_text_cap {
        (None, model_response)
    } else {
        (model_response, None)
    };
    Ok(TurnLoopOutcome {
        result,
        turn_modified_files,
        turn_touched_files,
        turn_diagnostics,
        pending_primary_agent: pending_primary_agent.take(),
        pending_plan_execution_target: pending_plan_execution_target.take(),
        plan_approved_execution_pending,
        final_response_was_fallback,
        final_model_response,
        capped_model_response,
        refused: ctx.harness_state.turn_refused(),
    })
}
