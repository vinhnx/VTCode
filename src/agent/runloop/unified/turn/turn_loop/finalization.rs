//! Turn outcome events and bounded exec cleanup, in lifecycle order.

use std::future::Future;
use std::ops::ControlFlow;
use std::time::Duration;

use anyhow::Result;
use tokio::time::timeout;
use vtcode_commons::program_status::{ProgramState, ProgramStatusUpdate};
use vtcode_core::core::agent::events::{tool_invocation_completed_event, tool_output_completed_event};
use vtcode_core::exec::events::{ToolCallStatus, ToolOutcome, Usage as HarnessUsage};
use vtcode_core::llm::provider as uni;

use super::notifications::emit_turn_outcome_notification;
use super::post_tool_recovery::{PlanRecoveryEventContext, normalize_tool_free_recovery_break_outcome_with_events};
use super::responses::{
    COMPLETED_TURN_NO_RESPONSE_REASON, PLAN_RECOVERY_EXHAUSTED_REASON, completed_recovery_fallback_reason,
    completed_turn_requires_final_response, recovery_retry_directive,
};
use super::usage_accounting::has_turn_usage;
use super::{
    ASSISTANT_TEXT_RESPONSE_CAP_REASON, MAX_RECOVERY_RETRIES, RECOVERY_CONTRACT_VIOLATION_REASON, TurnLoopContext,
    UNDISPATCHED_TOOL_CALL_CLOSURE_TEXT, effective_vt_cfg,
};
use crate::agent::runloop::unified::inline_events::harness::{
    harness_event, turn_blocked_event, turn_completed_event, turn_completed_event_with_sessions, turn_failed_event,
};
use crate::agent::runloop::unified::turn::context::TurnLoopResult;

/// Outer budget for terminating exec sessions during turn-level Exit/Cancelled
/// teardown. With `Immediate` PTY mode a healthy close is milliseconds; the cap
/// only fires on a wedged backend close. On timeout the session-end backstop
/// re-runs (2 s cap) and the OS reaps any remainder at process exit — never
/// park the fullscreen TUI waiting for a child.
const TURN_EXIT_EXEC_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

/// What the terminal reports for a finished turn. A completed turn is still
/// working while an agent it started is running.
fn turn_program_state(result: &TurnLoopResult, waiting_on_agents: bool) -> ProgramState {
    match result {
        TurnLoopResult::Completed { .. } if waiting_on_agents => ProgramState::Working,
        TurnLoopResult::Completed { .. } => ProgramState::Done,
        TurnLoopResult::Aborted => ProgramState::Error,
        TurnLoopResult::Blocked { .. } => ProgramState::Blocked,
        TurnLoopResult::Cancelled | TurnLoopResult::Exit => ProgramState::Idle,
    }
}

/// Finalize the turn: terminate sessions if needed, emit outcome events,
/// and send notifications.
pub(super) async fn finalize_turn(
    ctx: &mut TurnLoopContext<'_>,
    working_history: &[uni::Message],
    result: &TurnLoopResult,
    turn_usage: &HarnessUsage,
) {
    // The session is not done while an agent it started is still running. The
    // idle loop resumes the parent, or reports completion, when they settle.
    let waiting_on_agents = matches!(result, TurnLoopResult::Completed { .. })
        && match ctx.tool_registry.subagent_controller() {
            Some(controller) => controller.agents_awaited().await > 0,
            None => false,
        };
    ctx.session_stats.turn_completion_held = waiting_on_agents;
    ctx.session_stats.goal_after_agents = None;
    ctx.handle
        .program_status(ProgramStatusUpdate::Outcome(turn_program_state(result, waiting_on_agents)));
    if let TurnLoopResult::Blocked { reason } = result {
        let reason_text = reason.as_deref().unwrap_or("turn blocked");
        let outcome = if reason_text.contains(ASSISTANT_TEXT_RESPONSE_CAP_REASON) {
            "safety_cap_handoff"
        } else {
            "blocked_handoff"
        };
        tracing::info!(
            target: "vtcode.turn.metrics",
            metric = "turn_handoff",
            outcome,
            reason = reason_text,
            run_id = %ctx.harness_state.run_id.0,
            turn_id = %ctx.harness_state.turn_id.0,
            "turn handoff metric"
        );
    }
    if matches!(result, TurnLoopResult::Cancelled) {
        terminate_exec_sessions_bounded(
            ctx.tool_registry.terminate_active_exec_sessions_for_exit_async(),
            "active exec sessions after turn cancellation",
        )
        .await;
    } else if matches!(result, TurnLoopResult::Exit) {
        terminate_exec_sessions_bounded(
            ctx.tool_registry.terminate_all_exec_sessions_for_exit_async(),
            "all exec sessions after turn exit",
        )
        .await;
    }
    if let Some(emitter) = ctx.harness_emitter {
        // Exit is a graceful user-initiated action, not a failure
        let mut event = match result {
            TurnLoopResult::Exit => turn_completed_event(turn_usage.clone()),
            TurnLoopResult::Completed { .. } => {
                // Capture live exec sessions only for the completed path so
                // `turn.completed` carries the same bounded id set as
                // `SnapshotTurnDiagnostics` for cross-turn resume correlation.
                // Backend-checked, newest first, capped at 4 by the helper.
                // Stops skip this optional lookup so reader contention cannot
                // delay accepted exit.
                let in_progress_ids: Vec<String> = crate::agent::runloop::unified::stop_requests::await_with_stop(
                    ctx.ctrl_c_state,
                    ctx.ctrl_c_notify,
                    ctx.tool_registry
                        .in_progress_exec_sessions(vtcode_core::exec::events::MAX_IN_PROGRESS_EXEC_SESSIONS),
                )
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|session| session.id.as_str().to_string())
                .collect();
                if in_progress_ids.is_empty() {
                    turn_completed_event(turn_usage.clone())
                } else {
                    turn_completed_event_with_sessions(turn_usage.clone(), in_progress_ids)
                }
            }
            TurnLoopResult::Aborted => turn_failed_event(
                ctx.harness_state.abort_reason().unwrap_or("turn aborted"),
                has_turn_usage(turn_usage).then_some(turn_usage.clone()),
            ),
            TurnLoopResult::Cancelled => {
                turn_failed_event("turn cancelled", has_turn_usage(turn_usage).then_some(turn_usage.clone()))
            }
            TurnLoopResult::Blocked { reason } => turn_failed_event(
                reason.as_deref().unwrap_or("turn blocked"),
                has_turn_usage(turn_usage).then_some(turn_usage.clone()),
            ),
        };
        if let vtcode_core::exec::events::ThreadEvent::TurnCompleted(completed) = &mut event {
            completed.final_response_item_id =
                ctx.harness_state.final_response_item_id().map(|id| Box::new(id.to_owned()));
        }
        // Close streamed tool-call items whose calls never reached the
        // pipeline. Entries only survive here when the call was rejected
        // pre-flight, dropped from a batch, or interrupted by the turn ending;
        // dispatched calls remove themselves on execution or rejection. This
        // runs BEFORE the terminal turn events so no item of this turn
        // completes after `turn.completed`/`turn.failed`/`turn.blocked`.
        for (tool_call_id, streamed) in ctx.harness_state.take_all_streamed_tool_call_item_ids() {
            let failed = ToolCallStatus::Failed;
            let raw_id = (!tool_call_id.trim().is_empty()).then_some(tool_call_id.as_str());
            let _ = emitter.emit(tool_invocation_completed_event(
                streamed.item_id.clone(),
                &streamed.tool_name,
                None,
                raw_id,
                failed.clone(),
                ToolOutcome::Cancelled,
            ));
            let _ = emitter.emit(tool_output_completed_event(
                streamed.item_id,
                raw_id,
                failed,
                None,
                None,
                UNDISPATCHED_TOOL_CALL_CLOSURE_TEXT,
                Vec::new(),
            ));
        }
        if let Err(e) = emitter.emit(event) {
            tracing::debug!(error = %e, "harness turn outcome event emission failed");
        }
        if let TurnLoopResult::Blocked { reason } = result {
            let message = reason.clone().unwrap_or_else(|| "turn blocked".to_string());
            // Blocked-call fuse telemetry (last tool, enforced caps) captured
            // at trip time; blocks that did not trip the fuse keep the
            // previous `None`/zero fields.
            let fuse_telemetry = ctx.harness_state.take_blocked_tool_recovery_telemetry();
            let (last_tool, consecutive_cap, total_cap, blocked_streak, blocked_total) = fuse_telemetry
                .map(|telemetry| {
                    (
                        Some(telemetry.last_tool),
                        telemetry.consecutive_cap,
                        telemetry.total_cap,
                        telemetry.blocked_streak,
                        telemetry.blocked_total,
                    )
                })
                .unwrap_or((
                    None,
                    0,
                    0,
                    ctx.harness_state.consecutive_blocked_tool_calls,
                    ctx.harness_state.blocked_tool_calls,
                ));
            let blocked_event = vtcode_core::exec::events::TurnBlockedEvent {
                completed_at: None,
                message: message.clone(),
                last_tool,
                blocked_streak,
                blocked_total,
                consecutive_cap,
                total_cap,
                recovery_active: ctx.harness_state.is_recovery_active() || ctx.harness_state.recovery_pass_used(),
                usage: has_turn_usage(turn_usage).then(|| turn_usage.clone()),
            };
            if let Err(e) = emitter.emit(turn_blocked_event(blocked_event)) {
                tracing::debug!(error = %e, "harness turn.blocked event emission failed");
            }
            if let Err(e) = emitter.emit(harness_event(
                vtcode_core::exec::events::HarnessEventKind::TurnBlocked,
                Some(message),
                None,
                None,
                None,
            )) {
                tracing::debug!(error = %e, "harness TurnBlocked event emission failed");
            }
        }
    }
    if waiting_on_agents {
        return;
    }
    let _ = crate::agent::runloop::unified::stop_requests::await_with_stop(
        ctx.ctrl_c_state,
        ctx.ctrl_c_notify,
        emit_turn_outcome_notification(
            effective_vt_cfg(ctx.vt_cfg, &ctx.live_vt_cfg),
            working_history,
            ctx.config.workspace.as_path(),
            ctx.harness_state,
            result,
        ),
    )
    .await;
}

/// Terminate exec sessions during turn-level Exit/Cancelled teardown, bounded
/// by [`TURN_EXIT_EXEC_SHUTDOWN_TIMEOUT`]. A timeout only skips waiting: the
/// session-end backstop re-runs the sweep and the OS reaps any remainder at
/// process exit.
async fn terminate_exec_sessions_bounded(termination: impl Future<Output = Result<()>>, phase: &str) {
    match timeout(TURN_EXIT_EXEC_SHUTDOWN_TIMEOUT, termination).await {
        Ok(Ok(())) => {}
        Ok(Err(err)) => tracing::warn!(error = %err, "Failed to terminate {phase}"),
        Err(_elapsed) => tracing::warn!("timed out terminating {phase}; continuing teardown"),
    }
}

/// Convert a completed turn with only a fallback/unpublished final into `Blocked`.
pub(super) fn convert_fallback_completion(
    ctx: &TurnLoopContext,
    result: &mut TurnLoopResult,
    primary_agent_handoff: bool,
    final_response_was_fallback: bool,
    working_history: &[uni::Message],
    turn_history_start_len: usize,
) {
    if !completed_turn_requires_final_response(result, primary_agent_handoff) {
        return;
    }
    if final_response_was_fallback {
        let reason = completed_recovery_fallback_reason(ctx.is_planning_active(), ctx.harness_state);
        // Diagnostic for false-Blocked reports (e.g. simple requests ending
        // with COMPLETED_TURN_FALLBACK_REASON despite a visible answer):
        // records whether a final was present in this turn's slice and on
        // which surfaces it was published, so the next recurrence is
        // triaged from logs instead of checkpoint archaeology.
        tracing::warn!(
            turn_history_start_len,
            working_history_len = working_history.len(),
            rendered = ctx.harness_state.final_response_rendered(),
            event_emitted = ctx.harness_state.final_response_event_emitted(),
            planning_active = ctx.is_planning_active(),
            "Completed turn had fallback final response; converting to Blocked"
        );
        *result = TurnLoopResult::Blocked { reason: Some(reason.to_string()) };
    } else if !ctx.harness_state.final_response_rendered() || !ctx.harness_state.final_response_event_emitted() {
        tracing::warn!(
            turn_history_start_len,
            working_history_len = working_history.len(),
            rendered = ctx.harness_state.final_response_rendered(),
            event_emitted = ctx.harness_state.final_response_event_emitted(),
            "Completed turn lacked a published final response; converting to Blocked"
        );
        *result = TurnLoopResult::Blocked {
            reason: Some(COMPLETED_TURN_NO_RESPONSE_REASON.to_string()),
        };
    } else if ctx.plan_session.is_recovery_exhausted() {
        *result = TurnLoopResult::Blocked {
            reason: Some(PLAN_RECOVERY_EXHAUSTED_REASON.to_string()),
        };
    }
}

/// Normalize a `Break` turn outcome: retry tool-free contract violations,
/// mark wall-clock exhaustion, and normalize the recovery break outcome.
pub(super) async fn normalize_recovery_break(
    ctx: &mut TurnLoopContext<'_>,
    working_history: &mut Vec<uni::Message>,
    outcome_result: TurnLoopResult,
    tool_free_recovery: bool,
) -> ControlFlow<TurnLoopResult> {
    // When the model violates the tool-free recovery contract
    // (emits tool calls or textual tool-call markup instead of a
    // final answer), retry the synthesis pass with a corrective
    // directive instead of immediately concluding with the
    // deterministic fallback answer. Mirrors the Empty+tool_calls
    // retry path above. Observed in checkpoint turn_621: a single
    // textual `<tool_call>` block in the recovery response
    // terminated the turn and discarded ~60 messages of gathered
    // context.
    let contract_violation = matches!(
        outcome_result,
        TurnLoopResult::Blocked {
            reason: Some(ref reason)
        } if reason == RECOVERY_CONTRACT_VIOLATION_REASON
    );
    let recovery_retry_count = ctx.harness_state.recovery_retry_count();
    if tool_free_recovery
        && !ctx.is_planning_active()
        && contract_violation
        && recovery_retry_count < MAX_RECOVERY_RETRIES
        && ctx.harness_state.retry_recovery_pass()
    {
        tracing::warn!(
            retry = recovery_retry_count,
            max = MAX_RECOVERY_RETRIES,
            "Recovery contract violation; retrying tool-free synthesis pass"
        );
        // The guard above requires `!is_planning_active()`, so the
        // non-plan-mode directives always apply here. `recovery_retry_count`
        // was captured before `retry_recovery_pass` incremented it, so the
        // first retry reads 0 and carries the base directive.
        working_history.push(uni::Message::system(recovery_retry_directive(recovery_retry_count).to_string()));
        return ControlFlow::Continue(());
    }
    // Wall-clock-exhausted planning turns must finalize instead of
    // re-forcing the interview (see `dispatch_post_tool_failure`).
    if tool_free_recovery
        && (ctx.harness_state.wall_clock_exhausted_emitted || ctx.harness_state.wall_clock_exhausted())
        && ctx.is_planning_active()
    {
        ctx.plan_session.mark_recovery_exhausted();
    }
    let salvaged = ctx.harness_state.take_recovery_rejected_synthesis();
    let planning = ctx.is_planning_active();
    let plan_session_opt = planning.then_some(&mut *ctx.plan_session);
    let plan_state = ctx.tool_registry.planning_workflow_state();
    let plan_state_opt = planning.then_some(&plan_state);
    let event_thread_id = ctx.harness_state.run_id.0.clone();
    let event_turn_id = ctx.harness_state.turn_id.0.clone();
    let event_context = PlanRecoveryEventContext {
        emitter: ctx.harness_emitter,
        thread_id: &event_thread_id,
        turn_id: &event_turn_id,
    };
    ControlFlow::Break(
        normalize_tool_free_recovery_break_outcome_with_events(
            working_history,
            outcome_result,
            tool_free_recovery,
            salvaged,
            plan_session_opt,
            plan_state_opt,
            Some(event_context),
            Some(&mut *ctx.harness_state),
        )
        .await,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_completed_turn_without_live_agents_is_done() {
        let completed = TurnLoopResult::Completed { plan_approved_execution_pending: false };
        assert_eq!(turn_program_state(&completed, false), ProgramState::Done);
        assert_eq!(turn_program_state(&completed, true), ProgramState::Working);
        assert_eq!(turn_program_state(&TurnLoopResult::Aborted, true), ProgramState::Error);
        assert_eq!(turn_program_state(&TurnLoopResult::Cancelled, true), ProgramState::Idle);
    }
}
