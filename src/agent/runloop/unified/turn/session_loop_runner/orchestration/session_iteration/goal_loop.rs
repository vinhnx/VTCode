//! Goal-loop turn-boundary policy.
//!
//! Every turn that ends while a goal is active is settled here before the
//! corrective gate may queue more work, and every automatic turn is charged
//! here before it starts. Together these guarantee the loop ends. The stop
//! guards, in order:
//!
//! 1. A stopped, cancelled, or exited turn pauses the goal.
//! 2. A final response whose first line is `GOAL ACHIEVED:` completes it.
//! 3. A final response whose first line is `GOAL BLOCKED:` blocks it.
//! 4. Usage at or over the token budget limits it.
//! 5. Consecutive automatic turns that end on the same remaining work
//!    (`goal_stall_turns`) pause it as stalled.
//! 6. A spent automatic-turn allowance (`goal_turns`) pauses it. Every
//!    automatic turn (goal, tracker, plan, or recovery follow-up) admitted
//!    while the goal is active is charged, so no follow-up mix can outrun it.
//!
//! `/goal resume` grants a fresh allowance and stall streak.

use std::sync::Arc;

use anyhow::Result;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::core::agent::runtime::AgentRuntime;
use vtcode_core::session::SessionId;
use vtcode_core::tools::ToolRegistry;
use vtcode_memory::{GoalPauseReason, GoalTracker, goal_residual_fingerprint};
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

use super::corrective::{CorrectiveFlow, auto_continue_kill_switch};
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::state::{CtrlCState, SessionStats};
use crate::agent::runloop::unified::turn::context::TurnLoopResult as RunLoopTurnLoopResult;
use crate::agent::runloop::unified::turn::session::interaction_loop::InteractionOutcome;
use crate::agent::runloop::unified::turn::session::slash_commands::{
    GOAL_ACHIEVED_MARKER, GOAL_AUTO_CONTINUE_PREFIX, GOAL_BLOCKED_MARKER, GOAL_COMPLETION_CONTRACT, SharedGoalTracker,
    TURN_STOP_PAUSE_MESSAGE, goal_activation_for_input, goal_indicator_line, goal_prompt_activation,
};
pub(super) use crate::agent::runloop::unified::turn::tool_outcomes::helpers::goal_cross_turn_turns;
use crate::agent::runloop::unified::turn::tool_outcomes::helpers::goal_stall_turns;
use crate::agent::runloop::unified::turn::{SteeredImageInput, is_internal_harness_follow_up};

/// The goal activation a turn's input requires, and the one the turn runs
/// under. `admitted` is set for a turn the goal gate queued itself.
pub(super) async fn turn_activations(
    admitted: Option<uuid::Uuid>,
    tracker: &SharedGoalTracker,
    input: &str,
) -> (Option<uuid::Uuid>, Option<uuid::Uuid>) {
    let required = admitted.or_else(|| goal_prompt_activation(input));
    let running = match admitted {
        Some(activation) => Some(activation),
        None => goal_activation_for_input(&*tracker.lock().await, input),
    };
    (required, running)
}

/// The goal binding of one turn, fixed when the turn is admitted.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct GoalTurn {
    /// Goal activation the turn ran under, if any.
    pub activation: Option<uuid::Uuid>,
    /// The turn was machine-queued (goal, tracker, plan, or recovery
    /// follow-up) rather than typed by the user.
    pub automatic: bool,
}

impl GoalTurn {
    /// Bind a turn about to run `input` to the goal `activation` it serves.
    pub(super) fn new(activation: Option<uuid::Uuid>, input: &str) -> Self {
        Self {
            activation,
            automatic: is_internal_harness_follow_up(input),
        }
    }

    /// Allowance an automatic turn charges at admission; user turns charge none.
    pub(super) fn automatic_limit(self, vt_cfg: Option<&VTCodeConfig>) -> Option<u8> {
        self.automatic.then(|| goal_cross_turn_turns(vt_cfg))
    }
}

/// How a finished turn ended, as seen by the goal loop.
pub(super) struct GoalTurnEnd<'a> {
    pub turn: GoalTurn,
    /// Final response of a completed, unrefused, non-planning, unstopped turn.
    pub final_text: Option<&'a str>,
    /// The turn was stopped, cancelled, or exited.
    pub interrupted: bool,
    /// Consecutive same-residual automatic turns that pause the goal; `0` disables.
    pub stall_limit: u8,
    /// Automatic turns allowed per activation.
    pub continuation_limit: u8,
}

impl<'a> GoalTurnEnd<'a> {
    /// Limits come from `[agent.harness.continuation]`.
    pub(super) fn new(
        turn: GoalTurn,
        final_text: Option<&'a str>,
        interrupted: bool,
        vt_cfg: Option<&VTCodeConfig>,
    ) -> Self {
        Self {
            turn,
            final_text,
            interrupted,
            stall_limit: goal_stall_turns(vt_cfg),
            continuation_limit: goal_cross_turn_turns(vt_cfg),
        }
    }
}

/// What settling a turn did to the goal.
#[derive(Debug, PartialEq, Eq)]
enum GoalSettlement {
    Continuing,
    Stopped,
    Completed,
    Blocked,
    BudgetLimited,
    Stalled,
    AllowanceSpent,
}

/// Settle goal accounting and stop guards before any handoff or recovery can
/// schedule more work. Returns the activation that may continue, if any.
///
/// Usage is observed while the goal is still Active so tokens produced by the
/// finished turn are charged before any pause freezes the goal.
pub(super) async fn settle_goal_turn(
    goal_tracker: &SharedGoalTracker,
    session_stats: &SessionStats,
    renderer: &mut AnsiRenderer,
    emitter: Option<&HarnessEventEmitter>,
    end: GoalTurnEnd<'_>,
) -> Option<uuid::Uuid> {
    let mut tracker = goal_tracker.lock().await;
    if !tracker.is_active() {
        return None;
    }
    tracker.account_elapsed();
    tracker.record_token_observation(session_stats.total_tokens_i64());
    let mut staged = tracker.clone();
    let settlement = decide_goal_settlement(&mut staged, &end);
    if let Err(err) = tracker.commit(staged) {
        tracing::warn!("goal snapshot persist failed: {err:#}");
        return None;
    }
    if let Some(line) = settlement_line(&tracker, &settlement) {
        let _ = renderer.line(MessageStyle::Info, &line);
    }
    emit_goal_update(emitter, &tracker);
    tracker.active_activation_id().filter(|id| Some(*id) == end.turn.activation)
}

fn decide_goal_settlement(staged: &mut GoalTracker, end: &GoalTurnEnd<'_>) -> GoalSettlement {
    // Config may be reloaded mid-session; keep the published allowance current.
    staged.set_continuation_limit(end.continuation_limit);
    let current = end.turn.activation.is_some() && end.turn.activation == staged.active_activation_id();
    if end.interrupted {
        // A stale turn tail must not pause a goal that was resumed or
        // replaced while the stop was still being processed: that would
        // discard the fresh activation and its queued continuation.
        return if current && staged.pause_with_message(GoalPauseReason::TurnStopped, TURN_STOP_PAUSE_MESSAGE.into()) {
            GoalSettlement::Stopped
        } else {
            GoalSettlement::Continuing
        };
    }
    if current && goal_first_line_marker(end.final_text, GOAL_ACHIEVED_MARKER).is_some() {
        staged.complete();
        return GoalSettlement::Completed;
    }
    if current && let Some(need) = goal_first_line_marker(end.final_text, GOAL_BLOCKED_MARKER) {
        staged.pause_with_message(GoalPauseReason::ModelBlocked, need.to_string());
        return GoalSettlement::Blocked;
    }
    if staged.token_budget().is_some_and(|budget| staged.tokens_used() >= budget) {
        staged.enforce_budget();
        return GoalSettlement::BudgetLimited;
    }
    if !current {
        return GoalSettlement::Continuing;
    }
    if !end.turn.automatic {
        // A user turn redirects the work: the stall streak starts over.
        staged.record_turn_residual(None);
    } else if let Some(text) = end.final_text {
        let streak = staged.record_turn_residual(goal_residual_fingerprint(text));
        if end.stall_limit > 0 && streak >= u32::from(end.stall_limit) {
            staged.pause_with_message(
                GoalPauseReason::NoProgress,
                format!("No progress: the last {streak} automatic turns ended on the same remaining work."),
            );
            return GoalSettlement::Stalled;
        }
    }
    if staged.auto_continue_turns() >= end.continuation_limit {
        pause_for_spent_allowance(staged, end.continuation_limit);
        return GoalSettlement::AllowanceSpent;
    }
    GoalSettlement::Continuing
}

/// Pause an Active goal whose automatic-turn allowance is spent.
fn pause_for_spent_allowance(staged: &mut GoalTracker, limit: u8) -> bool {
    let message = if limit == 0 {
        "Automatic goal turns are off (`goal_turns = 0`).".to_string()
    } else {
        format!("Used all {limit} automatic turns.")
    };
    staged.pause_with_message(GoalPauseReason::ContinuationLimit, message)
}

fn settlement_line(tracker: &GoalTracker, settlement: &GoalSettlement) -> Option<String> {
    const RESUME_HINT: &str = "`/goal resume` to continue.";
    let note = || tracker.pause_message().unwrap_or_default();
    match settlement {
        GoalSettlement::Continuing => None,
        GoalSettlement::Stopped => goal_indicator_line(tracker),
        GoalSettlement::Completed => Some(format!("[i] ✓ Goal complete: {}", tracker.objective().unwrap_or_default())),
        GoalSettlement::Blocked => Some(format!("[i] Goal blocked: {} Resolve it, then {RESUME_HINT}", note())),
        GoalSettlement::BudgetLimited => Some(
            "[i] Goal hit its token budget and is now limited. Clear it or set a new goal to continue.".to_string(),
        ),
        GoalSettlement::Stalled => {
            Some(format!("[i] Goal paused. {} {RESUME_HINT} Or refocus with `/goal <objective>`.", note()))
        }
        GoalSettlement::AllowanceSpent => Some(format!("[i] Goal paused. {} {RESUME_HINT}", note())),
    }
}

fn emit_goal_update(emitter: Option<&HarnessEventEmitter>, tracker: &GoalTracker) {
    if let Some(emitter) = emitter
        && let Err(err) = emitter.emit(tracker.to_goal_updated_event())
    {
        tracing::warn!("goal event emit failed: {err:#}");
    }
}

/// Charge one automatic turn to the active goal before the turn starts.
///
/// `required` binds an explicit goal prompt to its activation; a mismatch
/// means the goal was paused, cleared, or replaced after the prompt was
/// queued. `automatic_limit` is set for machine-queued turns: while the goal
/// is active each one spends allowance, and a spent allowance pauses the goal
/// and refuses the turn. Returns whether the turn may start.
pub(super) async fn admit_goal_turn(
    goal_tracker: &SharedGoalTracker,
    required: Option<uuid::Uuid>,
    automatic_limit: Option<u8>,
    renderer: &mut AnsiRenderer,
    emitter: Option<&HarnessEventEmitter>,
) -> bool {
    let mut tracker = goal_tracker.lock().await;
    if required.is_some_and(|expected| tracker.active_activation_id() != Some(expected)) {
        return false;
    }
    let Some(limit) = automatic_limit.filter(|_| tracker.is_active()) else {
        return true;
    };
    if tracker.claim_auto_continue_turn(limit).is_some() {
        return true;
    }
    let mut staged = tracker.clone();
    pause_for_spent_allowance(&mut staged, limit);
    if let Err(err) = tracker.commit(staged) {
        tracing::warn!("goal snapshot persist failed: {err:#}");
        return false;
    }
    if let Some(line) = settlement_line(&tracker, &GoalSettlement::AllowanceSpent) {
        let _ = renderer.line(MessageStyle::Info, &line);
    }
    emit_goal_update(emitter, &tracker);
    false
}

/// Inputs for the goal-loop tail gate.
pub(super) struct GoalGateTail<'a> {
    pub session_stats: &'a mut SessionStats,
    pub runtime: &'a mut AgentRuntime,
    pub tool_registry: &'a ToolRegistry,
    pub goal_tracker: &'a SharedGoalTracker,
    pub goal_at_turn_end: Option<uuid::Uuid>,
    pub goal_final_text: Option<&'a str>,
    pub vt_cfg: &'a Option<VTCodeConfig>,
    pub outcome_result: &'a RunLoopTurnLoopResult,
    pub ctrl_c_state: &'a Arc<CtrlCState>,
    pub turn_refused: bool,
    pub incoming_exhausted: bool,
}

/// Goal-loop fallback gate: one auto-continue attempt for a goal that
/// settled Active. Completed-only continuation keeps hard budget stops (a
/// handoff, never auto-continue) idle.
pub(super) async fn run_goal_gate_tail(tail: GoalGateTail<'_>) -> Result<CorrectiveFlow> {
    let GoalGateTail {
        session_stats,
        runtime,
        tool_registry,
        goal_tracker,
        goal_at_turn_end,
        goal_final_text,
        vt_cfg,
        outcome_result,
        ctrl_c_state,
        turn_refused,
        incoming_exhausted,
    } = tail;
    let idle = CorrectiveFlow::Proceed {
        tracker_auto_continue_exhausted: incoming_exhausted,
    };
    let (Some(activation_id), Some(final_text)) = (goal_at_turn_end, goal_final_text) else {
        return Ok(idle);
    };
    let tracker = goal_tracker.lock().await;
    let should_queue = tracker.active_activation_id() == Some(activation_id)
        // Settlement pauses a goal whose allowance is spent; this keeps a
        // goal that is somehow still Active from queueing past it.
        && tracker.auto_continue_turns() < goal_cross_turn_turns(vt_cfg.as_ref())
        && auto_continue_kill_switch(outcome_result, ctrl_c_state, vt_cfg.as_ref(), session_stats)
        && !tool_registry.is_planning_active()
        && matches!(outcome_result, RunLoopTurnLoopResult::Completed { .. })
        && !vtcode_core::core::agent::completion::tracker_final_text_requires_user_input(final_text)
        && !vtcode_core::core::agent::completion::tracker_final_text_is_safety_handoff(final_text)
        && !session_stats.last_turn_ended_on_safety_block()
        && !turn_refused
        // Already-queued input runs first; the gate re-runs after that
        // turn, so idling here only defers the follow-up by one turn.
        && !runtime.has_pending_follow_up_inputs();
    Ok(if should_queue {
        CorrectiveFlow::GoalContinuation(activation_id)
    } else {
        idle
    })
}

/// Inputs for admitting one pending goal continuation at turn setup.
pub(super) struct PendingGoalAdmission<'a> {
    pub(super) pending: &'a mut Option<uuid::Uuid>,
    pub(super) can_resume: bool,
    pub(super) pending_approved_plan_execution_input: bool,
    pub(super) queued_inputs:
        &'a std::collections::VecDeque<crate::agent::runloop::unified::inline_events::QueuedInput>,
    pub(super) session: &'a vtcode_ui::tui::app::InlineSession,
    pub(super) tool_registry: &'a ToolRegistry,
    pub(super) goal_tracker: &'a SharedGoalTracker,
    pub(super) runtime: &'a mut AgentRuntime,
    pub(super) ctrl_c_state: &'a Arc<CtrlCState>,
    pub(super) vt_cfg: Option<&'a VTCodeConfig>,
}

/// Admit a pending goal continuation when this turn setup owns the
/// boundary: resumable, no approved-plan handoff, no queued or buffered
/// user input, and no active planning session. The pending id is
/// single-shot — taken even when this turn cannot admit it — and the
/// prepared prompt plus its activation id are returned on success.
pub(super) async fn admit_pending_goal_continuation(ctx: PendingGoalAdmission<'_>) -> Option<(String, uuid::Uuid)> {
    let id = ctx.pending.take()?;
    if !ctx.can_resume
        || ctx.pending_approved_plan_execution_input
        || !ctx.queued_inputs.is_empty()
        || !ctx.session.events.is_empty()
        || ctx.tool_registry.is_planning_active()
    {
        return None;
    }
    prepare_goal_continuation(ctx.goal_tracker, id, ctx.runtime, ctx.ctrl_c_state, goal_cross_turn_turns(ctx.vt_cfg))
        .await
        .map(|input| (input, id))
}

/// Insert the reserved goal prompt for preparation. Final admission
/// ([`admit_goal_turn`]) spends its allowance.
pub(super) async fn prepare_goal_continuation(
    goal_tracker: &SharedGoalTracker,
    activation_id: uuid::Uuid,
    runtime: &mut AgentRuntime,
    ctrl_c_state: &Arc<CtrlCState>,
    max_turns: u8,
) -> Option<String> {
    let tracker = goal_tracker.lock().await;
    if tracker.active_activation_id() != Some(activation_id)
        || runtime.has_pending_follow_up_inputs()
        || crate::agent::runloop::unified::stop_requests::stop_outcome(ctrl_c_state).is_some()
        || tracker.auto_continue_turns() >= max_turns
    {
        return None;
    }
    let objective = tracker.objective().unwrap_or_default();
    let input = format!(
        "{GOAL_AUTO_CONTINUE_PREFIX}\"{objective}\". Build on prior turns in this thread and do not redo finished work. {GOAL_COMPLETION_CONTRACT}"
    );
    runtime.state.add_synthetic_user_message(input.clone());
    Some(input)
}

/// The same-line text after `marker` when the first non-empty line of
/// `final_text` starts with it and carries a summary. Same trust class as the
/// sibling final-text classifiers; a spurious claim changes the goal visibly
/// and the user can resume or re-set it in one command.
fn goal_first_line_marker<'t>(final_text: Option<&'t str>, marker: &str) -> Option<&'t str> {
    final_text?
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .strip_prefix(marker)
        .map(str::trim)
        .filter(|summary| !summary.is_empty())
}

/// Prepare a turn-boundary follow-up pop: drop queue-edit-cancelled
/// pending steers first, then report whether the pop may run. The pop
/// stays deferred while UI events are buffered so a pending edit can
/// tombstone its steer via the interaction poll first.
/// One freshly minted internal turn continuation.
pub(super) fn continue_outcome(input: String, prompt_message_index: Option<usize>) -> InteractionOutcome {
    InteractionOutcome::Continue {
        input,
        prompt_message_index,
        turn_id: SessionId::generate().into_inner(),
    }
}

/// Start a turn with a follow-up that arrived too late to steer the last one.
/// It is an ordinary prompt by now, so images it names are attached.
pub(super) async fn delivered_follow_up_outcome(
    runtime: &mut AgentRuntime,
    renderer: &mut AnsiRenderer,
    images: SteeredImageInput<'_>,
    text: String,
) -> InteractionOutcome {
    let message = runtime
        .state
        .messages_mut()
        .last_mut()
        .filter(|message| !message.metadata.as_ref().is_some_and(|metadata| metadata.is_synthetic()));
    if message.is_some()
        && let Err(error) = images.attach(renderer, message, &text).await
    {
        tracing::warn!(%error, "Failed to report images of a delivered follow-up");
    }
    continue_outcome(text, None)
}

pub(super) fn prepare_follow_up_pop(
    runtime: &mut AgentRuntime,
    ctrl_c_state: &CtrlCState,
    can_resume: bool,
    events_empty: bool,
) -> bool {
    if events_empty {
        ctrl_c_state.drop_cancelled_pending_intents(runtime.split_mut().1);
    }
    can_resume && events_empty
}

#[cfg(test)]
mod tests;
