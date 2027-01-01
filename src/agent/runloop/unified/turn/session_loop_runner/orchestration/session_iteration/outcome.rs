//! Apply a finished turn: history, goal, plan handoff, checkpoint, automatic
//! follow-ups, and the blocked handoff.

use std::collections::BTreeSet;
use std::path::PathBuf;

use vtcode_commons::ui_protocol::ActivityState;
use vtcode_core::hooks::SessionEndReason;
use vtcode_core::llm::provider::Message;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use super::super::super::blocked_handoff::{self, SessionCheckpointOutcome, write_blocked_handoff_after_checkpoint};
use super::super::super::support::{
    approved_plan_execution_summary, build_withdrawn_turn_changes_note, format_workspace_relative_paths,
    remove_transient_system_notes,
};
use super::super::super::turn_tail::{FinishedTurn, persist_turn_tail};
use super::super::super::verification_recovery::{VerificationBlockResult, handle_verification_block};
use super::corrective::{self, CorrectiveFlow};
use super::goal_loop::{GoalBoundary, GoalReply, GoalTurn, GoalTurnEnd, settle_goal_turn};
use super::turn_prep::PreparedTurn;
use super::{Phase, RanTurn, Session, TurnExit, TurnInput, TurnOrigin, plan_handoff};
use crate::agent::runloop::git::normalize_workspace_path;
use crate::agent::runloop::unified::inline_events::harness::harness_event;
use crate::agent::runloop::unified::stop_requests::stop_outcome;
use crate::agent::runloop::unified::turn::TurnOutcomeContext;
use crate::agent::runloop::unified::turn::context::TurnLoopResult;
use crate::agent::runloop::unified::turn::tool_outcomes::helpers::tracker_auto_continue_is_recoverable_block;

/// Apply the turn outcome and queue whatever must follow it.
pub(super) async fn finish_turn(
    s: &mut Session<'_>,
    input: &TurnInput,
    prepared: &PreparedTurn,
    ran: RanTurn,
) -> Phase {
    let RanTurn {
        mut outcome,
        goal_turn,
        cross_turn_warning,
        started_at,
        history_snapshot_bytes,
    } = ran;
    let approved_plan = matches!(input.origin, TurnOrigin::ApprovedPlan);

    // A refused request must not stay in model-visible history: the next
    // request would replay it and be refused again. Roll back before any
    // post-turn history edits, checkpointing, or persistence; the refusal
    // notice already reached the transcript and the harness event stream.
    let refused = outcome.refused;
    let history = s.runtime.state.messages_mut();
    let rolled_back = refused && prepared.rollback.apply(history);
    if rolled_back {
        // The rollback removed the turn's tool calls, not their effects on
        // disk; name the files it changed so the next turn does not reason
        // from stale contents.
        history.extend(
            build_withdrawn_turn_changes_note(&s.config.workspace, &outcome.turn_modified_files).map(Message::system),
        );
    } else {
        remove_transient_system_notes(history, &prepared.transient_notes);
        if let Some(warning) = cross_turn_warning {
            tracing::warn!(%warning, "Cross-turn loop detector triggered");
            history.push(Message::system(warning));
        }
    }
    s.agent_touched_paths.extend(
        outcome
            .turn_modified_files
            .iter()
            .map(|path| normalize_workspace_path(&s.config.workspace, path)),
    );
    s.agent_touched_paths
        .extend(s.context_manager.tracked_instruction_activity_paths());

    let result = outcome.result.clone();
    let modified_files = std::mem::take(&mut outcome.turn_modified_files);
    let plan_target = outcome.pending_plan_execution_target.take();
    let switch_primary_agent = outcome.pending_primary_agent.take();
    let plan_approved = outcome.plan_approved_execution_pending;
    let was_fallback = outcome.final_response_was_fallback;
    let goal_reply = GoalReply::new(
        outcome.final_model_response.take(),
        outcome.capped_model_response.take(),
        outcome.turn_diagnostics.requested_tool_calls > 0,
    );
    let elapsed = started_at.elapsed();
    outcome.turn_diagnostics.elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    let diagnostics = outcome.turn_diagnostics.clone();
    s.last_turn_result = Some(result.clone());
    s.last_turn_response_was_fallback = was_fallback;
    s.last_turn_diagnostics = Some(diagnostics.clone());

    if let Err(error) = crate::agent::runloop::unified::turn::apply_turn_outcome(
        outcome,
        TurnOutcomeContext {
            conversation_history: s.runtime.state.messages_mut(),
            renderer: &mut s.renderer,
            handle: &s.handle,
            ctrl_c_state: &s.ctrl_c_state,
            default_placeholder: &s.default_placeholder,
            session_end_reason: &mut s.session_end_reason,
            turn_elapsed: elapsed,
            show_turn_timer: s.vt_cfg.as_ref().is_some_and(|cfg| cfg.ui.show_turn_timer),
        },
    ) {
        tracing::error!("Failed to apply turn outcome: {error}");
        let _ = s
            .renderer
            .line(MessageStyle::Error, &format!("Failed to finalize turn: {error}"));
    }
    if approved_plan {
        s.handle.set_activity_state(ActivityState::Idle);
    }
    let goal = settle_goal(s, &result, refused, &goal_reply, goal_turn).await;

    let finished = |diagnostics| FinishedTurn {
        result: &result,
        history_snapshot_bytes,
        elapsed,
        diagnostics: Some(diagnostics),
    };
    let agent_switched = plan_target.is_some() || switch_primary_agent.is_some();
    let abandoned = FinishedTurn {
        result: &TurnLoopResult::Aborted,
        ..finished(diagnostics.clone())
    };
    plan_handoff::switch_agent_after_turn(s, plan_target, switch_primary_agent, abandoned).await?;
    if plan_approved {
        plan_handoff::queue_approved_plan(s, plan_target, agent_switched).await?;
    }
    if approved_plan {
        summarize_approved_plan(s, &result, was_fallback, &modified_files).await;
    }
    let checkpoint = checkpoint_turn(s, finished(diagnostics)).await?;

    let corrective = corrective::run_corrective_gate(corrective::CorrectiveGate {
        session_stats: &mut s.session_stats,
        runtime: &mut s.runtime,
        renderer: &mut s.renderer,
        tool_registry: &s.tool_registry,
        plan_session: &s.plan_session,
        goal_tracker: &s.goal_tracker,
        goal_at_turn_end: goal,
        goal_reply: &goal_reply,
        vt_cfg: s.vt_cfg,
        outcome_result: &result,
        ctrl_c_state: &s.ctrl_c_state,
        next_turn_input: &input.text,
        turn_refused: refused,
        refused_turn_rolled_back: rolled_back,
        session_end_reason: s.session_end_reason,
    })
    .await?;
    let auto_continue_exhausted = match corrective {
        CorrectiveFlow::Proceed { tracker_auto_continue_exhausted } => tracker_auto_continue_exhausted,
        CorrectiveFlow::ContinueLoop => return Err(TurnExit::NextTurn),
        CorrectiveFlow::BreakLoop => return Err(TurnExit::EndSession),
        CorrectiveFlow::GoalContinuation(activation) => {
            s.pending_goal_continuation = Some(activation);
            return Err(TurnExit::NextTurn);
        }
    };
    if let TurnLoopResult::Blocked { reason } = &result
        && !refused
    {
        let reason = reason.as_deref().unwrap_or("Turn blocked due to repeated failing behavior.");
        hand_off_blocked_turn(s, reason, auto_continue_exhausted, goal.stopped, &checkpoint)?;
    }
    settle_turn_status(s, &result, refused, auto_continue_exhausted)
}

async fn settle_goal(
    s: &mut Session<'_>,
    result: &TurnLoopResult,
    refused: bool,
    reply: &GoalReply,
    goal_turn: GoalTurn,
) -> GoalBoundary {
    let stop_signalled = stop_outcome(&s.ctrl_c_state).is_some();
    // `Aborted` is an ordinary provider/request failure, not a user stop;
    // infra handling owns that path. Only cancellation and exit freeze the goal.
    let interrupted = stop_signalled || matches!(result, TurnLoopResult::Cancelled | TurnLoopResult::Exit);
    let settled_reply = (matches!(result, TurnLoopResult::Completed { .. })
        && !refused
        && !s.tool_registry.is_planning_active()
        && !stop_signalled)
        .then_some(reply);
    let retry_allowed =
        corrective::auto_continue_kill_switch(result, &s.ctrl_c_state, s.vt_cfg.as_ref(), &s.session_stats);
    settle_goal_turn(
        &s.goal_tracker,
        &s.session_stats,
        &mut s.renderer,
        s.harness_emitter.as_ref(),
        GoalTurnEnd {
            retry_allowed,
            ..GoalTurnEnd::new(goal_turn, settled_reply, interrupted, s.vt_cfg.as_ref())
        },
    )
    .await
}

async fn summarize_approved_plan(
    s: &mut Session<'_>,
    result: &TurnLoopResult,
    was_fallback: bool,
    modified_files: &BTreeSet<PathBuf>,
) {
    let summary =
        approved_plan_execution_summary(&s.tool_registry, result, was_fallback, !modified_files.is_empty()).await;
    s.last_approved_plan_summary_status = Some(summary.status);
    let changed_files = format_workspace_relative_paths(&s.config.workspace, modified_files);
    let _ = s.renderer.line(
        MessageStyle::Info,
        &format!(
            "Execution summary: {}; changed files: {changed_files}; verification: see the final response and task tracker; blockers: {}.",
            summary.status.as_str(),
            summary.blocker.as_deref().unwrap_or("none")
        ),
    );
}

/// Persist the finished turn, unless the user stops the wait.
async fn checkpoint_turn(s: &mut Session<'_>, turn: FinishedTurn<'_>) -> Phase<SessionCheckpointOutcome> {
    let (ctrl_c_state, ctrl_c_notify) = (s.ctrl_c_state.clone(), s.ctrl_c_notify.clone());
    let persisted =
        crate::agent::runloop::unified::stop_requests::await_with_stop(&ctrl_c_state, &ctrl_c_notify, async {
            vtcode_core::tools::cache::FILE_CACHE.check_pressure_and_evict().await;
            s.execution.tool_result_cache.write().await.check_pressure_and_evict();
            s.persist_primary_agent();
            persist_turn_tail(s, turn).await
        })
        .await;
    if let Some(checkpoint) = persisted {
        return Ok(checkpoint);
    }
    if s.ctrl_c_state.is_exit_requested() {
        s.session_end_reason = SessionEndReason::Exit;
        return Err(TurnExit::EndSession);
    }
    s.ctrl_c_state.mark_cancel_handled();
    s.session_end_reason = SessionEndReason::Cancelled;
    s.last_turn_result = Some(TurnLoopResult::Cancelled);
    s.handle.set_activity_state(ActivityState::Idle);
    Err(TurnExit::NextTurn)
}

/// Recover a turn that stopped on pending verification, or write down why the
/// turn is blocked so the next session can pick it up.
fn hand_off_blocked_turn(
    s: &mut Session<'_>,
    reason: &str,
    auto_continue_exhausted: bool,
    goal_stopped: bool,
    checkpoint: &SessionCheckpointOutcome,
) -> Phase {
    let recovery = handle_verification_block(
        reason,
        s.vt_cfg.as_ref(),
        &s.tool_registry,
        &mut s.runtime,
        &mut s.session_stats,
        goal_stopped,
    );
    // Tracker/plan budget ends already printed their exhausted nudge.
    let quiet = auto_continue_exhausted
        && recovery == VerificationBlockResult::NotVerification
        && tracker_auto_continue_is_recoverable_block(Some(reason));
    let reason = match recovery {
        VerificationBlockResult::NotVerification => reason.to_owned(),
        VerificationBlockResult::Handoff { reason } => reason,
        VerificationBlockResult::Queued { status_line } => {
            let _ = s.renderer.line(MessageStyle::Info, &status_line);
            return Err(next_turn_unless_exiting(s));
        }
    };
    let summary = blocked_handoff::blocker_summary_with_diagnostics(
        &reason,
        s.last_turn_diagnostics.as_ref(),
        &s.session_stats.sorted_tools(),
    );
    let session_id = s.harness_session_id();
    let planning_active = s.tool_registry.is_planning_active();
    if quiet {
        // Keep forensics artifacts without the user-nudge stack.
        blocked_handoff::persist_blocked_handoff_quiet(
            &s.config.workspace,
            &session_id,
            &summary,
            checkpoint.blocked_handoff_resume(),
            planning_active,
        );
    } else {
        write_blocked_handoff_after_checkpoint(
            &s.config.workspace,
            &session_id,
            &summary,
            checkpoint.blocked_handoff_resume(),
            &mut s.renderer,
            s.harness_emitter.as_ref(),
            Some(&s.handle),
            planning_active,
        );
    }
    Ok(())
}

fn next_turn_unless_exiting(s: &Session<'_>) -> TurnExit {
    match s.session_end_reason {
        SessionEndReason::Exit => TurnExit::EndSession,
        _ => TurnExit::NextTurn,
    }
}

/// Record whether the turn stalled, and tell the user how to go on.
fn settle_turn_status(
    s: &mut Session<'_>,
    result: &TurnLoopResult,
    refused: bool,
    auto_continue_exhausted: bool,
) -> Phase {
    match result {
        TurnLoopResult::Completed { .. } => {
            resolve_blocked_handoff(s);
            s.session_stats.mark_turn_stalled(false, None);
            s.session_stats.reset_verification_recovery_episode();
        }
        TurnLoopResult::Aborted => {
            s.session_stats
                .mark_turn_stalled(true, Some("Turn aborted due to an execution error.".to_string()));
        }
        TurnLoopResult::Blocked { .. } if refused => {
            block_input(s, "Request declined · Rephrase it, or use /model to switch models...");
            s.session_stats.mark_turn_stalled(false, None);
        }
        TurnLoopResult::Blocked { reason } => {
            // Plan-mode QoL: a blocked placeholder that still says `continue`
            // re-blocks on the next turn. Name the mode switch explicitly; the
            // transcript lines written above carry the full reasoning. Never
            // auto-switch here. Plan-mode guidance wins over the
            // tracker-exhausted hint because it names the actionable switch.
            block_input(
                s,
                if s.tool_registry.is_planning_active() {
                    "Plan blocked (read-only) · `continue` to keep planning, `/mode build` to implement..."
                } else if auto_continue_exhausted {
                    "Tracker auto-continue exhausted · Type 'continue' to resume remaining steps..."
                } else {
                    "Turn blocked · Type 'continue' to retry or describe changes..."
                },
            );
            let reason = reason
                .as_deref()
                .unwrap_or("Turn blocked due to repeated failing tool behavior.");
            s.session_stats.mark_turn_stalled(true, Some(reason.to_owned()));
            if !s.renderer.supports_inline_ui()
                && s.session_stats.auto_permission_prompt_fallback_active()
                && s.session_stats.last_auto_permission_denial().is_some()
            {
                s.session_end_reason = SessionEndReason::Error;
                return Err(TurnExit::EndSession);
            }
        }
        TurnLoopResult::Cancelled | TurnLoopResult::Exit => {
            // Cancelled/Exit ends the stall episode: a later verification block
            // starts with a fresh auto-recovery budget and failure count
            // instead of inheriting them.
            s.session_stats.mark_turn_stalled(false, None);
            s.session_stats.reset_verification_recovery_episode();
        }
    }
    Err(next_turn_unless_exiting(s))
}

/// Blocked status makes the next input restore the default placeholder.
fn block_input(s: &mut Session<'_>, placeholder: &str) {
    s.handle.set_placeholder(Some(placeholder.to_owned()));
    s.input_status_state.is_blocked = true;
}

fn resolve_blocked_handoff(s: &Session<'_>) {
    match vtcode_core::core::agent::blocked_handoff::clear_current_blocked_handoff_for_session(
        &s.config.workspace,
        &s.harness_session_id(),
    ) {
        Ok(true) => {
            if let Some(emitter) = s.harness_emitter.as_ref() {
                let _ = emitter.emit(harness_event(
                    vtcode_core::exec::events::HarnessEventKind::BlockedHandoffResolved,
                    Some("Blocked handoff resolved (turn recovered; task may remain incomplete)".to_owned()),
                    None,
                    None,
                    None,
                ));
            }
        }
        Ok(false) => {}
        Err(error) => tracing::warn!(%error, "Failed to resolve current blocked handoff"),
    }
}
