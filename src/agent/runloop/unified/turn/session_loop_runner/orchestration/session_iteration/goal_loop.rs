//! Goal-loop turn-boundary policy.
//!
//! Every turn that ends while a goal is active is settled here before the
//! corrective gate may queue more work, and every automatic turn is charged
//! here before it starts. Together these guarantee the loop ends. The stop
//! guards, in order:
//!
//! 1. A stopped, cancelled, or exited turn pauses the goal.
//! 2. A final response whose first line is `GOAL ACHIEVED:` completes it.
//! 3. A final response whose first line is `GOAL BLOCKED:` blocks it, unless it
//!    was written while tools were withheld and a fresh turn may still run.
//! 4. Usage at or over the token budget limits it.
//! 5. Consecutive automatic turns that end on the same remaining work
//!    (`goal_stall_turns`) pause it as stalled. A reply without a tool call
//!    that reports background news, or waits for a delegated agent, is not
//!    counted.
//! 6. A spent automatic-turn allowance (`goal_turns`) pauses it. Every
//!    automatic turn (goal, tracker, plan, or recovery follow-up) admitted
//!    while the goal is active is charged, so no follow-up mix can outrun it.
//!
//! A turn that only waits for a delegated agent queues nothing: the agent's
//! result starts the next turn. If the last agent ends without one, because
//! the user stopped it, the goal goes on by itself.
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
use crate::agent::runloop::unified::goal_claim::{GoalClaim, TurnGoal};
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::state::{CtrlCState, SessionStats};
use crate::agent::runloop::unified::turn::context::TurnLoopResult as RunLoopTurnLoopResult;
use crate::agent::runloop::unified::turn::session::interaction_loop::InteractionOutcome;
use crate::agent::runloop::unified::turn::session::slash_commands::{
    GOAL_AUTO_CONTINUE_PREFIX, GOAL_COMPLETION_CONTRACT, SharedGoalTracker, TURN_STOP_PAUSE_MESSAGE,
    goal_activation_for_input, goal_indicator_line, goal_prompt_activation,
};
pub(super) use crate::agent::runloop::unified::turn::tool_outcomes::helpers::goal_cross_turn_turns;
use crate::agent::runloop::unified::turn::tool_outcomes::helpers::goal_stall_turns;
use crate::agent::runloop::unified::turn::{SteeredImageInput, is_background_wake_up, is_internal_harness_follow_up};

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
    /// Finished background work or a monitor match started the turn.
    pub woken: bool,
    /// The turn's last reply was written while tools were withheld.
    pub tools_withheld: bool,
}

/// How a turn boundary left the goal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct GoalBoundary {
    /// Activation that may continue, if any.
    pub active: Option<uuid::Uuid>,
    /// The turn's goal stopped, during the turn or at this boundary. Nothing may queue automatic work.
    pub stopped: bool,
}

/// The model text a turn ended with.
#[derive(Debug, Default)]
pub(super) struct GoalReply {
    text: Option<String>,
    /// The text cap cut the turn off, so the text is commentary.
    capped: bool,
    /// The model called at least one tool in the turn.
    used_tools: bool,
}

impl GoalReply {
    pub(super) fn new(final_response: Option<String>, capped_response: Option<String>, used_tools: bool) -> Self {
        let capped = final_response.is_none() && capped_response.is_some();
        Self {
            text: final_response.or(capped_response),
            capped,
            used_tools,
        }
    }

    /// What the turn left behind, for the guards that stop automatic turns
    /// making no progress. A turn without a tool call changed nothing however
    /// it words that, so all such turns count as the same.
    pub(super) fn residual(&self) -> Option<String> {
        /// Fingerprints hold letters and spaces only, so no reply matches this.
        const NO_TOOL_CALLS: &str = "[no tool calls]";
        if !self.used_tools {
            return Some(NO_TOOL_CALLS.to_string());
        }
        goal_residual_fingerprint(self.text()?)
    }

    /// The turn did nothing but wait for a delegated agent that still runs.
    pub(super) fn waits_for_agents(&self, session_stats: &SessionStats) -> bool {
        !self.used_tools && session_stats.turn_completion_held
    }

    /// Whether the stall guards judge this turn. One that only passes on
    /// background news, or waits for an agent, neither extends nor ends a
    /// streak.
    pub(super) fn counts_for_stall(&self, woken: bool, session_stats: &SessionStats) -> bool {
        self.used_tools || !(woken || session_stats.turn_completion_held)
    }

    pub(super) fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }
}

impl GoalTurn {
    /// Bind a turn about to run `input` to the goal `activation` it serves.
    pub(super) fn new(activation: Option<uuid::Uuid>, input: &str) -> Self {
        Self {
            activation,
            automatic: is_internal_harness_follow_up(input),
            woken: is_background_wake_up(input),
            tools_withheld: false,
        }
    }

    /// The binding at turn end. A goal prompt steered into the running turn
    /// rebinds it and makes it the user's turn.
    pub(super) fn finished(self, goal: TurnGoal) -> Self {
        Self {
            activation: goal.activation(),
            automatic: self.automatic && goal.activation() == self.activation,
            woken: self.woken,
            tools_withheld: goal.tools_withheld(),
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
    /// Reply of a completed, unrefused, non-planning, unstopped turn.
    pub reply: Option<&'a GoalReply>,
    /// The turn was stopped, cancelled, or exited.
    pub interrupted: bool,
    /// Consecutive same-residual automatic turns that pause the goal; `0` disables.
    pub stall_limit: u8,
    /// Automatic turns allowed per activation.
    pub continuation_limit: u8,
    /// Nothing outside the goal stops another automatic turn.
    pub retry_allowed: bool,
}

impl<'a> GoalTurnEnd<'a> {
    /// Limits come from `[agent.harness.continuation]`.
    pub(super) fn new(
        turn: GoalTurn,
        reply: Option<&'a GoalReply>,
        interrupted: bool,
        vt_cfg: Option<&VTCodeConfig>,
    ) -> Self {
        Self {
            turn,
            reply,
            interrupted,
            stall_limit: goal_stall_turns(vt_cfg),
            continuation_limit: goal_cross_turn_turns(vt_cfg),
            retry_allowed: false,
        }
    }
}

/// What settling a turn did to the goal.
#[derive(Debug, PartialEq, Eq)]
enum GoalSettlement {
    Continuing,
    /// A blocked claim written without tools: tried again in a fresh turn.
    Retrying,
    Stopped,
    Completed,
    Blocked,
    BudgetLimited,
    Stalled,
    AllowanceSpent,
}

/// Settle goal accounting and stop guards before any handoff or recovery can
/// schedule more work.
///
/// Usage is observed while the goal is still Active so tokens produced by the
/// finished turn are charged before any pause freezes the goal.
pub(super) async fn settle_goal_turn(
    goal_tracker: &SharedGoalTracker,
    session_stats: &SessionStats,
    renderer: &mut AnsiRenderer,
    emitter: Option<&HarnessEventEmitter>,
    end: GoalTurnEnd<'_>,
) -> GoalBoundary {
    let mut tracker = goal_tracker.lock().await;
    if !tracker.is_active() {
        // `update_goal` or the user stopped this turn's goal while it ran. A
        // goal that stopped earlier, or was cleared, holds nothing back.
        let stopped = end.turn.activation.is_some() && tracker.has_goal();
        return GoalBoundary { active: None, stopped };
    }
    tracker.account_elapsed();
    tracker.record_token_observation(session_stats.total_tokens_i64());
    let mut staged = tracker.clone();
    let blocked_claim_stands = !end.turn.tools_withheld
        || !end.retry_allowed
        || end
            .reply
            .and_then(GoalReply::text)
            .is_none_or(|text| waits_for_user(text, session_stats));
    let settlement = decide_goal_settlement(&mut staged, &end, blocked_claim_stands, session_stats);
    let stopped = !matches!(settlement, GoalSettlement::Continuing | GoalSettlement::Retrying);
    if let Err(err) = tracker.commit(staged) {
        tracing::warn!("goal snapshot persist failed: {err:#}");
        return GoalBoundary { active: None, stopped };
    }
    if let Some(line) = settlement_line(&tracker, &settlement) {
        let _ = renderer.line(MessageStyle::Info, &line);
    }
    emit_goal_update(emitter, &tracker);
    GoalBoundary {
        active: tracker.active_activation_id().filter(|id| Some(*id) == end.turn.activation),
        stopped,
    }
}

/// Whether the reply hands the next move to the user, or a safety block does.
fn waits_for_user(reply: &str, session_stats: &SessionStats) -> bool {
    use vtcode_core::core::agent::completion;
    completion::tracker_final_text_requires_user_input(reply)
        || completion::tracker_final_text_is_safety_handoff(reply)
        || session_stats.last_turn_ended_on_safety_block()
}

fn decide_goal_settlement(
    staged: &mut GoalTracker,
    end: &GoalTurnEnd<'_>,
    blocked_claim_stands: bool,
    session_stats: &SessionStats,
) -> GoalSettlement {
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
    let mut unanswered = GoalSettlement::Continuing;
    let claim = end
        .reply
        .filter(|reply| current && !reply.capped)
        .and_then(GoalReply::text)
        .and_then(GoalClaim::parse);
    match claim {
        Some(GoalClaim::Achieved) => {
            staged.complete();
            return GoalSettlement::Completed;
        }
        Some(GoalClaim::Blocked(need)) if blocked_claim_stands => {
            staged.pause_with_message(GoalPauseReason::ModelBlocked, need.to_string());
            return GoalSettlement::Blocked;
        }
        // Without tools the model cannot tell a real blocker from the pause
        // itself. The budget, stall, and allowance guards below bound retries.
        Some(GoalClaim::Blocked(_)) => unanswered = GoalSettlement::Retrying,
        None => {}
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
    } else if let Some(reply) = end.reply.filter(|reply| {
        (reply.text().is_some() || !reply.used_tools) && reply.counts_for_stall(end.turn.woken, session_stats)
    }) {
        let streak = staged.record_turn_residual(reply.residual());
        if end.stall_limit > 0 && streak >= u32::from(end.stall_limit) {
            staged.pause_with_message(
                GoalPauseReason::NoProgress,
                format!("No progress: the last {streak} automatic turns left the same work remaining."),
            );
            return GoalSettlement::Stalled;
        }
    }
    if staged.auto_continue_turns() >= end.continuation_limit {
        pause_for_spent_allowance(staged, end.continuation_limit);
        return GoalSettlement::AllowanceSpent;
    }
    unanswered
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
        GoalSettlement::Retrying => Some(
            "[i] Goal still active: that reply came while tools were paused, so work continues in a new turn.".into(),
        ),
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
    pub goal_reply: &'a GoalReply,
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
        goal_reply,
        vt_cfg,
        outcome_result,
        ctrl_c_state,
        turn_refused,
        incoming_exhausted,
    } = tail;
    let idle = CorrectiveFlow::Proceed {
        tracker_auto_continue_exhausted: incoming_exhausted,
    };
    let (Some(activation_id), Some(final_text)) = (goal_at_turn_end, goal_reply.text()) else {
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
        && !waits_for_user(final_text, session_stats)
        && !turn_refused
        // Already-queued input runs first; the gate re-runs after that
        // turn, so idling here only defers the follow-up by one turn.
        && !runtime.has_pending_follow_up_inputs();
    let waits_for_agents = goal_reply.waits_for_agents(session_stats);
    session_stats.goal_after_agents = (should_queue && waits_for_agents).then_some(activation_id);
    Ok(if should_queue && !waits_for_agents {
        CorrectiveFlow::GoalContinuation(activation_id)
    } else {
        idle
    })
}

/// Inputs for admitting one pending goal continuation at turn setup.
pub(super) struct PendingGoalAdmission<'a> {
    pub(super) pending: &'a mut Option<uuid::Uuid>,
    pub(super) session_stats: &'a mut SessionStats,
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

/// Take the goal that waited for agents once none is left.
async fn take_goal_after_agents(session_stats: &mut SessionStats, tool_registry: &ToolRegistry) -> Option<uuid::Uuid> {
    let _ = session_stats.goal_after_agents?;
    if let Some(controller) = tool_registry.subagent_controller()
        && controller.agents_awaited().await > 0
    {
        return None;
    }
    session_stats.goal_after_agents.take()
}

/// Admit a pending goal continuation when this turn setup owns the
/// boundary: resumable, no approved-plan handoff, no queued or buffered
/// user input, and no active planning session. The pending id is
/// single-shot — taken even when this turn cannot admit it — and the
/// prepared prompt plus its activation id are returned on success.
pub(super) async fn admit_pending_goal_continuation(ctx: PendingGoalAdmission<'_>) -> Option<(String, uuid::Uuid)> {
    let after_agents = take_goal_after_agents(ctx.session_stats, ctx.tool_registry).await;
    let id = ctx.pending.take().or(after_agents)?;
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
