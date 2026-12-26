//! Turn preparation for the `execute_task` loop: per-turn model and
//! prompt-bundle refresh, the budget-pricing gate, request-input
//! derivation, and planning-synthesis admission.

use super::super::AgentRunner;
use super::RuntimePromptBundle;
use crate::core::agent::events::{ExecEventRecorder, SessionStoreSinkHandle};
use crate::core::agent::runtime::AgentRuntime;
use crate::core::agent::task::{Task, TaskOutcome};
use crate::exec::events::planning::PlanningRecoverySnapshot;
use crate::llm::provider::{Message, MessageRole};
use crate::utils::colors::style;
use anyhow::Result;

use super::super::headless_planning;
use super::pre_request::TurnRequestInputs;

/// Asks an idle model to act or settle when nothing else follows its reply.
const IDLE_FOLLOW_UP_PROMPT: &str =
    "If work remains, continue with a tool call. If the request is complete, restate your final answer.";

/// Turns left, counting the next request, when the model is told to finish.
const LOW_TURNS_LEFT: usize = 5;

/// Tells the model once that the turn limit is near, so finished work ends on
/// an answer instead of another check. Runs too short to gain from it get none.
fn low_turns_note(turn: usize, max_turns: usize) -> Option<String> {
    let due = max_turns >= 2 * LOW_TURNS_LEFT && max_turns - LOW_TURNS_LEFT == turn;
    due.then(|| {
        format!(
            "{LOW_TURNS_LEFT} of {max_turns} turns are left in this run. Finish the remaining work now. \
             Check changed code once if it has no passing check yet, and do not repeat a check that already passed. \
             When the work is complete, give your final answer."
        )
    })
}

/// Whether the next request would end on the model's own reply. Several
/// providers reject that as assistant prefill, and none gains new input from
/// it. An assistant message with tool calls is an in-flight call, not a reply.
fn ends_on_assistant_reply(messages: &[Message]) -> bool {
    messages.last().is_some_and(|message| {
        message.role == MessageRole::Assistant && message.tool_calls.as_ref().is_none_or(|calls| calls.is_empty())
    })
}

/// Parameters for [`AgentRunner::prepare_turn`], following the
/// `CompletionGate` / `TaskFinalization` param-struct precedent.
pub(super) struct PrepareTurn<'a> {
    pub agent_prefix: &'a str,
    pub runtime: &'a mut AgentRuntime,
    pub prompt_bundle: &'a mut RuntimePromptBundle,
    pub event_recorder: &'a mut ExecEventRecorder,
    pub turn: usize,
    pub is_simple_task: bool,
    pub max_budget_usd: Option<f64>,
    pub planning_synthesis_required: bool,
    pub planning_recovery: &'a mut PlanningRecoverySnapshot,
    pub planning_failure_detail: &'a mut Option<String>,
    pub should_write_blocked_handoff: &'a mut bool,
    pub session_store_handle: &'a Option<SessionStoreSinkHandle>,
    pub task: &'a Task,
}

/// Per-turn values carried into budgeting and request assembly.
pub(super) struct PreparedTurn {
    pub turn_model: String,
    pub provider_name: String,
    pub turn_inputs: TurnRequestInputs,
}

pub(super) enum PrepareOutcome {
    Break,
    Proceed(PreparedTurn),
}

impl AgentRunner {
    pub(super) async fn prepare_turn(&self, params: PrepareTurn<'_>) -> Result<PrepareOutcome> {
        let PrepareTurn {
            agent_prefix,
            runtime,
            prompt_bundle,
            event_recorder,
            turn,
            is_simple_task,
            max_budget_usd,
            planning_synthesis_required,
            planning_recovery,
            planning_failure_detail,
            should_write_blocked_handoff,
            session_store_handle,
            task,
        } = params;

        self.runner_println(format_args!(
            "{} {} is processing turn {}...",
            agent_prefix,
            style("(PROC)").cyan().bold(),
            turn + 1
        ));

        let turn_model = self.get_selected_model();
        self.refresh_runtime_prompt_bundle_if_catalog_changed(prompt_bundle, is_simple_task)
            .await?;
        let provider_name = self.provider_client.name().to_string();
        if let Err(error) = crate::llm::usage_cost::require_budget_pricing(&provider_name, &turn_model, max_budget_usd)
        {
            let message = error.to_string();
            event_recorder.turn_blocked(vtcode_exec_events::TurnBlockedEvent {
                completed_at: None,
                message: message.clone(),
                last_tool: None,
                blocked_streak: 0,
                blocked_total: 0,
                consecutive_cap: 0,
                total_cap: 0,
                recovery_active: false,
                usage: Some(runtime.state.stats.total_usage.clone()),
            });
            *should_write_blocked_handoff = true;
            runtime.state.outcome = TaskOutcome::failed(
                message,
                Vec::new(),
                Some("Choose a model route with complete pricing or remove the USD budget explicitly".to_string()),
                None,
            );
            return Ok(PrepareOutcome::Break);
        }

        let turn_inputs =
            self.derive_turn_request_inputs(runtime, &turn_model, turn, is_simple_task, planning_synthesis_required);
        if turn_inputs.planning_synthesis_turn {
            if !planning_recovery.admit_request() {
                *planning_failure_detail = Some("The saved planning recovery allowance is exhausted.".to_owned());
                runtime.state.outcome = TaskOutcome::failed(
                    "Saved planning recovery allowance exhausted.".to_owned(),
                    vec![],
                    Some("Choose an explicit recovery action.".to_owned()),
                    None,
                );
                return Ok(PrepareOutcome::Break);
            }
            headless_planning::retain_progress(
                planning_recovery,
                &runtime.state.messages,
                &task.description,
                &provider_name,
                &turn_model,
            );
            headless_planning::persist_checkpoint(
                session_store_handle.as_ref(),
                planning_recovery,
                &self.session_id,
                turn + 1,
            )
            .await?;
            runtime.state.add_synthetic_user_message(
                "This is a tool-free planning synthesis within the configured budget. Return a concise, complete plan now using only evidence already collected. Fit the entire plan within the response token limit; shorten detail rather than repeating a truncated draft. Make no tool calls. State missing evidence explicitly; do not claim implementation or verification.".to_string(),
            );
        } else if ends_on_assistant_reply(&runtime.state.messages) {
            runtime.state.add_synthetic_user_message(IDLE_FOLLOW_UP_PROMPT.to_string());
        }
        if !turn_inputs.tool_free_turn
            && !self.tool_registry.is_planning_active()
            && let Some(note) = low_turns_note(turn, self.max_turns)
        {
            runtime.state.add_synthetic_user_message(note);
        }
        Ok(PrepareOutcome::Proceed(PreparedTurn { turn_model, provider_name, turn_inputs }))
    }
}
