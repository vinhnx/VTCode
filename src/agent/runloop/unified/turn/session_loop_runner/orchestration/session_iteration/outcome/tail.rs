//! Blocked-handoff and final-match stages of `run_outcome_gate`.

use super::*;

use super::super::super::super::blocked_handoff::SessionCheckpointOutcome;

/// How the blocked-handoff stage ends.
pub(super) enum BlockedFlow {
    Proceed,
    BreakLoop,
    ContinueLoop,
}

#[allow(clippy::too_many_arguments, reason = "stage joins blocked-turn handoff inputs")]
pub(super) fn handle_blocked_handoff_stage(
    outcome_result: &RunLoopTurnLoopResult,
    turn_refused: bool,
    tracker_auto_continue_exhausted: bool,
    goal_stopped: bool,
    vt_cfg: &Option<VTCodeConfig>,
    tool_registry: &mut ToolRegistry,
    runtime: &mut AgentRuntime,
    session_stats: &mut SessionStats,
    renderer: &mut AnsiRenderer,
    session_end_reason: &SessionEndReason,
    last_turn_diagnostics: &Option<SnapshotTurnDiagnostics>,
    config: &CoreAgentConfig,
    harness_session_id: &str,
    checkpoint_outcome: &SessionCheckpointOutcome,
    harness_emitter: &Option<HarnessEventEmitter>,
    handle: &InlineHandle,
) -> BlockedFlow {
    if let RunLoopTurnLoopResult::Blocked { reason } = &outcome_result
        && !turn_refused
    {
        use crate::agent::runloop::unified::turn::tool_outcomes::helpers as verification_gate;

        let base = reason.as_deref().unwrap_or("Turn blocked due to repeated failing behavior.");
        use verification_recovery::VerificationBlockResult;

        let recovery = verification_recovery::handle_verification_block(
            base,
            vt_cfg.as_ref(),
            tool_registry,
            runtime,
            session_stats,
            goal_stopped,
        );
        // Tracker/plan budget ends already printed their exhausted nudge.
        let suppress_blocked_nudge = tracker_auto_continue_exhausted
            && matches!(recovery, VerificationBlockResult::NotVerification)
            && verification_gate::tracker_auto_continue_is_recoverable_block(Some(base));
        let base_owned = match recovery {
            VerificationBlockResult::NotVerification => base.to_owned(),
            VerificationBlockResult::Queued { status_line } => {
                let _ = renderer.line(MessageStyle::Info, &status_line);
                if matches!(session_end_reason, SessionEndReason::Exit) {
                    return BlockedFlow::BreakLoop;
                }
                return BlockedFlow::ContinueLoop;
            }
            VerificationBlockResult::Handoff { reason } => reason,
        };
        let summary = blocked_handoff::blocker_summary_with_diagnostics(
            &base_owned,
            last_turn_diagnostics.as_ref(),
            &session_stats.sorted_tools(),
        );
        if !suppress_blocked_nudge {
            write_blocked_handoff_after_checkpoint(
                &config.workspace,
                harness_session_id,
                &summary,
                checkpoint_outcome.blocked_handoff_resume(),
                renderer,
                harness_emitter.as_ref(),
                Some(handle),
                tool_registry.is_planning_active(),
            );
        } else {
            // Keep forensics artifacts without the user-nudge stack.
            blocked_handoff::persist_blocked_handoff_quiet(
                &config.workspace,
                harness_session_id,
                &summary,
                checkpoint_outcome.blocked_handoff_resume(),
                tool_registry.is_planning_active(),
            );
        }
    }
    BlockedFlow::Proceed
}

#[allow(clippy::too_many_arguments, reason = "stage joins final outcome-match inputs")]
pub(super) fn finalize_outcome_match(
    outcome_result: &RunLoopTurnLoopResult,
    turn_refused: bool,
    config: &CoreAgentConfig,
    harness_session_id: &str,
    harness_emitter: &Option<HarnessEventEmitter>,
    session_stats: &mut SessionStats,
    handle: &InlineHandle,
    input_status_state: &mut InputStatusState,
    tool_registry: &ToolRegistry,
    tracker_auto_continue_exhausted: bool,
    renderer: &AnsiRenderer,
    session_end_reason: &mut SessionEndReason,
) -> OutcomeFlow {
    match &outcome_result {
        RunLoopTurnLoopResult::Completed { .. } => {
            let handoff_resolved = vtcode_core::core::agent::blocked_handoff::clear_current_blocked_handoff_for_session(
                &config.workspace,
                harness_session_id,
            );
            match handoff_resolved {
                Ok(true) => {
                    if let Some(emitter) = harness_emitter.as_ref() {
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
                Err(err) => tracing::warn!(error = %err, "Failed to resolve current blocked handoff"),
            }
            session_stats.mark_turn_stalled(false, None);
            session_stats.reset_verification_recovery_episode();
        }
        RunLoopTurnLoopResult::Aborted => {
            session_stats.mark_turn_stalled(true, Some("Turn aborted due to an execution error.".to_string()));
        }
        RunLoopTurnLoopResult::Blocked { .. } if turn_refused => {
            handle
                .set_placeholder(Some("Request declined · Rephrase it, or use /model to switch models...".to_string()));
            // Blocked status makes the next input restore the
            // default placeholder.
            input_status_state.is_blocked = true;
            session_stats.mark_turn_stalled(false, None);
        }
        RunLoopTurnLoopResult::Blocked { reason } => {
            // Plan-mode QoL: a blocked placeholder that still says
            // `continue` re-blocks on the next turn. Name the mode
            // switch explicitly; the transcript lines written above
            // carry the full reasoning. Never auto-switch here.
            // Plan-mode guidance wins over the tracker-exhausted
            // hint because it names the actionable mode switch.
            if tool_registry.is_planning_active() {
                handle.set_placeholder(Some(
                    "Plan blocked (read-only) · `continue` to keep planning, `/mode build` to implement...".to_string(),
                ));
            } else if tracker_auto_continue_exhausted {
                handle.set_placeholder(Some(
                    "Tracker auto-continue exhausted · Type 'continue' to resume remaining steps...".to_string(),
                ));
            } else {
                handle.set_placeholder(Some(
                    "Turn blocked · Type 'continue' to retry or describe changes...".to_string(),
                ));
            }
            input_status_state.is_blocked = true;
            session_stats.mark_turn_stalled(
                true,
                reason
                    .clone()
                    .or_else(|| Some("Turn blocked due to repeated failing tool behavior.".to_string())),
            );
            if !renderer.supports_inline_ui()
                && session_stats.auto_permission_prompt_fallback_active()
                && session_stats.last_auto_permission_denial().is_some()
            {
                *session_end_reason = SessionEndReason::Error;
                return OutcomeFlow::BreakLoop;
            }
        }
        _ => {
            session_stats.mark_turn_stalled(false, None);
            // Cancelled/Exit ends the stall episode: a later
            // verification block starts with a fresh auto-recovery
            // budget and failure count instead of inheriting them.
            session_stats.reset_verification_recovery_episode();
        }
    }
    if matches!(session_end_reason, SessionEndReason::Exit) {
        return OutcomeFlow::BreakLoop;
    }
    OutcomeFlow::ContinueLoop
}
