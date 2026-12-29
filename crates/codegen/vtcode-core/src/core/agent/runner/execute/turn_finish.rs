//! Post-response stages of the `execute_task` loop: receive-side notices,
//! planning response, escalation gate, coordinator settle, completion
//! gates, tool batches, and the loop tail (prompt refresh, latency
//! events, idle-stretch handling, continuation decision).

use super::super::AgentRunner;
use super::RuntimePromptBundle;
use super::assessment::{CompletionGate, CompletionGateFlow};
use super::planning::{PlanningResponse, PlanningResponseFlow};
use crate::config::constants::tools;
use crate::config::models::Provider as ModelProvider;
use crate::core::agent::events::{ExecEventRecorder, SessionStoreSinkHandle};
use crate::core::agent::runner::continuation::ContinuationController;
use crate::core::agent::runtime::AgentRuntime;
use crate::core::agent::task::{Task, TaskOutcome};
use crate::exec::events::planning::PlanningRecoverySnapshot;
use crate::llm::provider::{LLMResponse, ToolCall};
use crate::utils::colors::style;
use anyhow::Result;

/// Parameters for [`AgentRunner::run_post_response_gates`].
pub(super) struct PostResponse<'a> {
    pub agent_prefix: &'a str,
    pub runtime: &'a mut AgentRuntime,
    pub event_recorder: &'a mut ExecEventRecorder,
    pub response: &'a LLMResponse,
    pub planning_recovery: &'a mut PlanningRecoverySnapshot,
    pub planning_failure_detail: &'a mut Option<String>,
    pub planning_synthesis_required: &'a mut bool,
    pub planning_synthesis_turn: bool,
    pub session_store_handle: &'a Option<SessionStoreSinkHandle>,
    pub task: &'a Task,
    pub provider_name: &'a str,
    pub turn_model: &'a str,
    pub turn: usize,
    pub provider_kind: ModelProvider,
    pub orchestration_enabled: bool,
    pub effective_task: &'a Task,
    pub continuation_controller: &'a mut ContinuationController,
    pub verification_recovery_used: &'a mut bool,
    pub corrective_continuations_used: &'a mut u8,
    pub revision_rounds_used: &'a mut usize,
    pub max_revision_rounds: usize,
    pub should_write_blocked_handoff: &'a mut bool,
}

/// Values produced by the post-response gates for the remaining stages.
pub(super) struct PostResponseGates {
    pub effective_tool_calls: Option<Vec<ToolCall>>,
    pub forced_continuation: bool,
    pub is_gemini: bool,
}

pub(super) enum PostResponseFlow {
    NextTurn,
    Break,
    Proceed(Box<PostResponseGates>),
}

impl AgentRunner {
    pub(super) async fn run_post_response_gates(&mut self, params: PostResponse<'_>) -> Result<PostResponseFlow> {
        let PostResponse {
            agent_prefix,
            runtime,
            event_recorder,
            response,
            planning_recovery,
            planning_failure_detail,
            planning_synthesis_required,
            planning_synthesis_turn,
            session_store_handle,
            task,
            provider_name,
            turn_model,
            turn,
            provider_kind,
            orchestration_enabled,
            effective_task,
            continuation_controller,
            verification_recovery_used,
            corrective_continuations_used,
            revision_rounds_used,
            max_revision_rounds,
            should_write_blocked_handoff,
        } = params;

        self.runner_println(format_args!(
            "{} {} {} received response, processing...",
            agent_prefix,
            self.agent_type,
            style("(RECV)").green().bold()
        ));

        self.warn_on_empty_response(
            agent_prefix,
            response.content.as_deref().unwrap_or(""),
            response.tool_calls.as_ref().is_some_and(|tool_calls| !tool_calls.is_empty()),
            event_recorder,
        );

        let response_text = response.content_string();
        if !response_text.trim().is_empty() {
            self.emit_final_assistant_message(&self.agent_type, &response_text);
        }

        let mut effective_tool_calls = response.tool_calls.clone();
        let mut forced_continuation = false;

        match self
            .handle_planning_response(PlanningResponse {
                runtime: &mut *runtime,
                response,
                effective_tool_calls: &mut effective_tool_calls,
                planning_recovery: &mut *planning_recovery,
                planning_failure_detail: &mut *planning_failure_detail,
                planning_synthesis_required: &mut *planning_synthesis_required,
                planning_synthesis_turn,
                session_store_handle,
                task,
                provider_name,
                turn_model,
                turn,
            })
            .await?
        {
            PlanningResponseFlow::FallThrough => {}
            PlanningResponseFlow::ContinueLoop => return Ok(PostResponseFlow::NextTurn),
            PlanningResponseFlow::BreakLoop => return Ok(PostResponseFlow::Break),
        }

        let is_gemini = matches!(provider_kind, ModelProvider::Gemini);

        // --- Confidence-based escalation gate + chain ---
        // Evaluate tool calls before dispatching them.  Implements the
        // escalation chain: re-plan → prompt user → abort with partial
        // results.  (Steps 1–2 already exist at the tool-exec level:
        // auto-retry and alternative-tool fallback are handled in
        // tool_exec.rs and execution_facade.rs.)
        if self
            .run_escalation_gate(
                &mut *runtime,
                &mut effective_tool_calls,
                event_recorder,
                orchestration_enabled,
                provider_name,
                turn_model,
                turn,
                should_write_blocked_handoff,
                &mut forced_continuation,
            )?
            .is_break()
        {
            return Ok(PostResponseFlow::Break);
        }

        if self
            .settle_coordinator_matrix(
                &mut *runtime,
                &effective_tool_calls,
                &mut forced_continuation,
                should_write_blocked_handoff,
            )
            .await?
            .is_break()
        {
            return Ok(PostResponseFlow::Break);
        }

        if effective_tool_calls.as_ref().is_none_or(Vec::is_empty)
            && self
                .settle_delegated_agents(
                    &mut *runtime,
                    &mut *event_recorder,
                    agent_prefix,
                    turn,
                    &mut forced_continuation,
                )
                .await
                .is_break()
        {
            return Ok(PostResponseFlow::Break);
        }

        match self
            .assess_completion_gate(CompletionGate {
                runtime: &mut *runtime,
                event_recorder: &mut *event_recorder,
                response,
                effective_tool_calls: &effective_tool_calls,
                planning_recovery: &*planning_recovery,
                provider_name,
                turn_model,
                turn,
                effective_task,
                continuation_controller,
                verification_recovery_used,
                corrective_continuations_used,
                orchestration_enabled,
                revision_rounds_used,
                max_revision_rounds,
                should_write_blocked_handoff: &mut *should_write_blocked_handoff,
                forced_continuation: &mut forced_continuation,
                final_post: false,
            })
            .await?
        {
            CompletionGateFlow::FallThrough => {}
            CompletionGateFlow::Break => return Ok(PostResponseFlow::Break),
            CompletionGateFlow::ReturnErr(err) => return Err(err),
        }

        Ok(PostResponseFlow::Proceed(Box::new(PostResponseGates {
            effective_tool_calls,
            forced_continuation,
            is_gemini,
        })))
    }

    /// Execute the effective tool-call batches, then apply the matrix
    /// outcome, coordinator wait, and final-post completion gate.
    pub(super) async fn execute_turn_batches(&mut self, params: ExecuteBatches<'_>) -> Result<super::TurnFlow> {
        let ExecuteBatches {
            runtime,
            event_recorder,
            agent_prefix,
            effective_tool_calls,
            is_gemini,
            previous_response_chain_present,
            planning_recovery,
            provider_name,
            turn_model,
            turn,
            effective_task,
            continuation_controller,
            verification_recovery_used,
            corrective_continuations_used,
            revision_rounds_used,
            max_revision_rounds,
            orchestration_enabled,
            should_write_blocked_handoff,
            forced_continuation,
        } = params;

        if let Some(tool_calls) = effective_tool_calls
            .as_ref()
            .filter(|tool_calls| !tool_calls.is_empty())
            .cloned()
        {
            self.execute_tool_call_batches(
                tool_calls,
                runtime,
                event_recorder,
                agent_prefix,
                is_gemini,
                previous_response_chain_present,
            )
            .await?;
            super::super::tool_dispatch_common::drain_and_record_runtime_events(&mut *runtime, &mut *event_recorder);

            if let Some(outcome) = self.tool_registry.matrix_worker_outcome() {
                runtime.state.outcome = if outcome == crate::exec::events::matrix::MatrixOutcome::Success {
                    TaskOutcome::Success
                } else {
                    TaskOutcome::failed(format!("Matrix worker reported {outcome:?}"), vec![], None, None)
                };
                runtime.state.is_completed = true;
                return Ok(super::TurnFlow::Break);
            }

            if self.await_coordinator_matrix(runtime).await? {
                return Ok(super::TurnFlow::Break);
            }

            // A final `message_user` post is the model's answer: assess
            // completion on it now, exactly as for a tool-free reply.
            if let Some(post) = event_recorder.take_final_post_text() {
                if self
                    .settle_delegated_agents(
                        &mut *runtime,
                        &mut *event_recorder,
                        agent_prefix,
                        turn,
                        forced_continuation,
                    )
                    .await
                    .is_break()
                {
                    return Ok(super::TurnFlow::Break);
                }
                let response = LLMResponse {
                    content: Some(post),
                    finish_reason: crate::llm::provider::FinishReason::Stop,
                    ..Default::default()
                };
                match self
                    .assess_completion_gate(CompletionGate {
                        runtime: &mut *runtime,
                        event_recorder: &mut *event_recorder,
                        response: &response,
                        effective_tool_calls: &None,
                        planning_recovery,
                        provider_name,
                        turn_model,
                        turn,
                        effective_task,
                        continuation_controller,
                        verification_recovery_used,
                        corrective_continuations_used,
                        orchestration_enabled,
                        revision_rounds_used,
                        max_revision_rounds,
                        should_write_blocked_handoff: &mut *should_write_blocked_handoff,
                        forced_continuation,
                        final_post: true,
                    })
                    .await?
                {
                    CompletionGateFlow::FallThrough => {}
                    CompletionGateFlow::Break => return Ok(super::TurnFlow::Break),
                    CompletionGateFlow::ReturnErr(err) => return Err(err),
                }
            }
        }
        Ok(super::TurnFlow::Continue)
    }

    /// Loop tail: refresh the prompt bundle after catalog mutation, emit
    /// tool-latency events, run idle-stretch handling, and decide whether
    /// the loop continues. Outcomes are set before every Break.
    pub(super) async fn finish_turn_tail(&mut self, params: FinishTurn<'_>) -> Result<super::TurnFlow> {
        let FinishTurn {
            agent_prefix,
            runtime,
            event_recorder,
            prompt_bundle,
            is_simple_task,
            response,
            effective_tool_calls,
            forced_continuation,
            turn,
        } = params;

        // Refresh tool definitions if the catalog was mutated during tool
        // execution (e.g. tools.load / tools.unload / skill activation).
        if self
            .refresh_runtime_prompt_bundle_if_catalog_changed(prompt_bundle, is_simple_task)
            .await?
        {
            tracing::debug!("runtime prompt bundle refreshed after tool catalog mutation");
        }

        // --- Emit tool latency events ---
        if !runtime.state.turn_tool_observations.is_empty() {
            let observations = std::mem::take(&mut runtime.state.turn_tool_observations);
            for observation in &observations {
                event_recorder.record_tool_outcome(
                    &observation.tool_name,
                    observation.attempts,
                    observation.duration_ms,
                    observation.error_category.as_ref().map(vtcode_commons::ErrorCategory::as_str),
                );
            }
        }

        let had_effective_shell_tool_call = effective_tool_calls.as_ref().is_some_and(|calls| {
            calls
                .iter()
                .any(|call| call.function.as_ref().map(|function| function.name.as_str()) == Some(tools::UNIFIED_EXEC))
        });
        let had_tool_call = response.tool_calls.as_ref().is_some_and(|tool_calls| !tool_calls.is_empty())
            || had_effective_shell_tool_call;

        if had_tool_call {
            runtime.state.begin_idle_stretch();
        } else {
            if forced_continuation {
                runtime.state.consecutive_idle_turns = 0;
            } else if !runtime.state.is_completed {
                runtime.state.consecutive_idle_turns = runtime.state.consecutive_idle_turns.saturating_add(1);
                let idle_turn_limit = self.config().agent.idle_turn_limit;
                if runtime.state.consecutive_idle_turns >= idle_turn_limit {
                    let warning_message = format!(
                        "No tool calls or completion for {} consecutive turns. \
                         The agent appears to be idle — it is responding without \
                         taking actions or declaring the task complete.\n\n\
                         To proceed:\n\
                         1. Take concrete action using the available tools.\n\
                         2. If you have enough information, present your solution.\n\
                         3. If you are waiting for something, explain the situation.",
                        runtime.state.consecutive_idle_turns
                    );
                    self.record_warning(agent_prefix, &mut runtime.state, event_recorder, warning_message.clone());
                    runtime.state.add_synthetic_user_message(warning_message);
                    runtime.state.outcome = TaskOutcome::StoppedNoAction;
                    return Ok(super::TurnFlow::Break);
                }
            }
        }

        let should_continue = forced_continuation
            || had_tool_call
            || runtime.has_pending_follow_up_inputs()
            || (!runtime.state.is_completed && (turn + 1) < self.max_turns);

        if !should_continue {
            if runtime.state.is_completed {
                runtime.state.outcome = TaskOutcome::Success;
            } else if (turn + 1) >= self.max_turns {
                runtime.state.outcome = TaskOutcome::turn_limit_reached(self.max_turns, turn + 1);
            } else {
                runtime.state.outcome = TaskOutcome::StoppedNoAction;
            }
            return Ok(super::TurnFlow::Break);
        }
        Ok(super::TurnFlow::Continue)
    }
}

/// Parameters for [`AgentRunner::execute_turn_batches`].
pub(super) struct ExecuteBatches<'a> {
    pub runtime: &'a mut AgentRuntime,
    pub event_recorder: &'a mut ExecEventRecorder,
    pub agent_prefix: &'a str,
    pub effective_tool_calls: &'a Option<Vec<ToolCall>>,
    pub is_gemini: bool,
    pub previous_response_chain_present: bool,
    pub planning_recovery: &'a PlanningRecoverySnapshot,
    pub provider_name: &'a str,
    pub turn_model: &'a str,
    pub turn: usize,
    pub effective_task: &'a Task,
    pub continuation_controller: &'a mut ContinuationController,
    pub verification_recovery_used: &'a mut bool,
    pub corrective_continuations_used: &'a mut u8,
    pub revision_rounds_used: &'a mut usize,
    pub max_revision_rounds: usize,
    pub orchestration_enabled: bool,
    pub should_write_blocked_handoff: &'a mut bool,
    pub forced_continuation: &'a mut bool,
}

/// Parameters for [`AgentRunner::finish_turn_tail`].
pub(super) struct FinishTurn<'a> {
    pub agent_prefix: &'a str,
    pub runtime: &'a mut AgentRuntime,
    pub event_recorder: &'a mut ExecEventRecorder,
    pub prompt_bundle: &'a mut RuntimePromptBundle,
    pub is_simple_task: bool,
    pub response: &'a LLMResponse,
    pub effective_tool_calls: &'a Option<Vec<ToolCall>>,
    pub forced_continuation: bool,
    pub turn: usize,
}
