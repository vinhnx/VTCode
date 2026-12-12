use super::AgentRunner;
use super::execute_helpers::{discard_refused_assistant_message, stop_reason_from_finish_reason};
#[cfg(test)]
use super::execute_helpers::{prepare_responses_request_messages, record_terminal_turn_event};
use crate::config::constants::tools;
use crate::config::models::Provider as ModelProvider;
use crate::core::agent::refusal;
use crate::core::agent::task::{ContextItem, Task, TaskOutcome, TaskResults};
use crate::exec::events::planning::{PlanningRecoverySnapshot, PlanningResponseClass};
use crate::llm::provider::supports_responses_chaining;
use crate::utils::colors::style;
use anyhow::Result;
use serde_json::json;
use std::sync::Arc;
use tracing::warn;
use vtcode_commons::diagnostics::{Diagnostic, DiagnosticSeverity};

pub(super) use super::runtime_prompt::RuntimePromptBundle;

/// Per-request token-budget record, schema-identical to the interactive
/// loop's `token_budget_breakdown` trajectory rows.
#[derive(serde::Serialize)]
struct TokenBudgetBreakdownRecord<'a> {
    kind: &'static str,
    turn: usize,
    run_id: &'a str,
    turn_id: &'a str,
    provider: &'a str,
    model: &'a str,
    system_prompt_tokens: usize,
    tool_schema_tokens: usize,
    message_history_tokens: usize,
    on_wire_tools: usize,
    client_local_deferral: bool,
    tool_free_recovery: bool,
    first_call: bool,
    fixed_overhead_tokens: usize,
    ts: i64,
}

/// An aborted headless parent cannot leave scheduler-owned commands running.
struct MatrixExecutionCleanup(Option<Arc<crate::subagents::SubagentController>>);
impl Drop for MatrixExecutionCleanup {
    fn drop(&mut self) {
        if let Some(controller) = self.0.take().filter(|controller| controller.matrix_is_driving()) {
            controller.request_matrix_stop();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    if let Err(error) = controller.cancel_matrix().await {
                        tracing::warn!(%error, "failed to persist aborted matrix cancellation");
                    }
                });
            }
        }
    }
}

/// How the loop proceeds after one turn stage.
pub(super) enum TurnFlow {
    Continue,
    Break,
}

impl AgentRunner {
    /// Execute a task with this agent
    pub async fn execute_task(&mut self, task: &Task, contexts: &[ContextItem]) -> Result<TaskResults> {
        let _matrix_cleanup = MatrixExecutionCleanup(self.tool_registry.subagent_controller());
        self.tool_registry.begin_tracker_request(false);
        self.tool_registry.begin_patch_recovery_turn();
        // Phase 1: Setup — harness alignment, conversation building, session init,
        // orchestration planning. Extracted to `prepare_task_execution` for testability.
        let setup = self.prepare_task_execution(task, contexts).await?;

        let agent_prefix = setup.agent_prefix;
        let session_store_handle = setup.session_store_handle;
        let mut event_recorder = setup.event_recorder;
        let run_started_at = setup.run_started_at;
        let is_simple_task = setup.is_simple_task;
        let mut prompt_bundle = setup.prompt_bundle;
        let preserve_recent_turns = setup.preserve_recent_turns;
        let max_context_tokens = setup.max_context_tokens;
        let mut runtime = setup.runtime;
        self.tool_registry
            .restore_completion_verification_from_history(&runtime.state.messages);
        // Normalize usage from the provider actually serving this session;
        // configuration may contain an alias (or be inferred from the model).
        runtime.state.stats.provider_name = self.provider_client.name().to_string();
        let mut continuation_controller = setup.continuation_controller;
        let effective_task = setup.effective_task;
        let orchestration_enabled = setup.orchestration_enabled;
        let mut budget_warning_emitted = false;
        let mut session_costs = crate::llm::usage_cost::SessionCostAccumulator::default();
        let max_budget_usd = setup.max_budget_usd;
        let max_revision_rounds = setup.max_revision_rounds;
        let mut revision_rounds_used = 0usize;
        let mut verification_recovery_used = false;
        let mut should_write_blocked_handoff = false;
        let mut planning_synthesis_required = false;
        let mut planning_recovery = PlanningRecoverySnapshot::default();
        let mut planning_failure_detail = None;
        let planning_handoff_text = None;

        // Keep fallible execution inside its own return boundary so every error
        // reaches terminal event recording and canonical persistence cleanup.
        let result: Result<_> = async {
            self.restore_planning_recovery(
                &mut runtime,
                &mut planning_recovery,
                &mut planning_synthesis_required,
                &session_store_handle,
                task,
            )
            .await?;
            for turn in 0..self.max_turns {
                match self
                    .admit_turn(&agent_prefix, &mut runtime, &mut planning_recovery, &mut planning_failure_detail)
                    .await?
                {
                    TurnFlow::Break => break,
                    TurnFlow::Continue => {}
                }

                let prepared = match self
                    .prepare_turn(turn_prepare::PrepareTurn {
                        agent_prefix: &agent_prefix,
                        runtime: &mut runtime,
                        prompt_bundle: &mut prompt_bundle,
                        event_recorder: &mut event_recorder,
                        turn,
                        is_simple_task,
                        max_budget_usd,
                        planning_synthesis_required,
                        planning_recovery: &mut planning_recovery,
                        planning_failure_detail: &mut planning_failure_detail,
                        should_write_blocked_handoff: &mut should_write_blocked_handoff,
                        session_store_handle: &session_store_handle,
                        task,
                    })
                    .await?
                {
                    turn_prepare::PrepareOutcome::Break => break,
                    turn_prepare::PrepareOutcome::Proceed(prepared) => prepared,
                };
                let turn_model = prepared.turn_model;
                let provider_name = prepared.provider_name;
                let turn_inputs = prepared.turn_inputs;
                let turn_reasoning = turn_inputs.turn_reasoning;
                let provider_kind = turn_inputs.provider_kind;
                let planning_synthesis_turn = turn_inputs.planning_synthesis_turn;

                let budgeted = self
                    .budget_turn_context(turn_budget::BudgetTurn {
                        runtime: &mut runtime,
                        prompt_bundle: &mut prompt_bundle,
                        event_recorder: &mut event_recorder,
                        turn_model: &turn_model,
                        turn,
                        max_tokens: turn_inputs.max_tokens,
                        preserve_recent_turns,
                    })
                    .await?;
                let normalized_messages = budgeted.normalized_messages;
                let estimated = budgeted.estimated;
                let prompt_overhead_tokens = budgeted.prompt_overhead_tokens;
                let parallel_tool_config = budgeted.parallel_tool_config;

                let reasoning = match self
                    .resolve_turn_reasoning(turn_reasoning::ResolveReasoning {
                        runtime: &mut runtime,
                        prompt_bundle: &prompt_bundle,
                        event_recorder: &mut event_recorder,
                        turn_model: &turn_model,
                        turn_reasoning,
                        sampling_overrides: &turn_inputs.sampling_overrides,
                        provider_kind,
                        should_write_blocked_handoff: &mut should_write_blocked_handoff,
                    })
                    .await?
                {
                    turn_reasoning::ReasoningOutcome::Break => break,
                    turn_reasoning::ReasoningOutcome::Proceed(selection) => selection,
                };
                let reasoning_effort = reasoning.reasoning_effort;
                let capability_prefix_hash = reasoning.capability_prefix_hash;
                let temperature = reasoning.temperature;
                let top_p_override = reasoning.top_p_override;
                let top_k_override = reasoning.top_k_override;
                let drop_sampling_params = reasoning.drop_sampling_params;

                let assembled = self
                    .assemble_turn_request(turn_request::AssembleRequest {
                        runtime: &mut runtime,
                        prompt_bundle: &prompt_bundle,
                        turn_model: &turn_model,
                        provider_name: &provider_name,
                        turn_inputs: &turn_inputs,
                        normalized_messages: &normalized_messages,
                        estimated,
                        prompt_overhead_tokens,
                        turn,
                        reasoning_effort,
                        capability_prefix_hash,
                        temperature,
                        top_p_override,
                        top_k_override,
                        drop_sampling_params,
                        parallel_tool_config,
                    })
                    .await?;
                let request = assembled.request;
                let previous_response_chain_present = assembled.previous_response_chain_present;
                let sent_messages = assembled.sent_messages;
                let streaming_timeout = assembled.streaming_timeout;

                let turn_output = match runtime
                    .run_turn_once(&mut self.provider_client, request, streaming_timeout).await {
                    Ok(output) => output,
                    Err(error) if self.tool_registry.is_planning_active() => {
                        if matches!(runtime.state.outcome, TaskOutcome::Cancelled) {
                            break;
                        }
                        super::tool_dispatch_common::drain_and_record_runtime_events(&mut runtime, &mut event_recorder);
                        planning_recovery.record_response_class(PlanningResponseClass::ProviderFailure);
                        planning_failure_detail = Some(format!("Planning provider request failed: {error:#}"));
                        runtime.state.outcome = TaskOutcome::failed(
                            "Planning needs your input after a provider failure.".to_owned(), vec![], None, None);
                        break;
                    }
                    Err(error) => return Err(error),
                };
                super::tool_dispatch_common::drain_and_record_runtime_events(&mut runtime, &mut event_recorder);
                let response = turn_output.response;
                runtime.state.stop_reason = Some(stop_reason_from_finish_reason(&response.finish_reason));
                let refused = refusal::is_refusal(&response);

                // --- Progress stagnation detection ---
                // If the assistant produces near-identical responses across consecutive
                // turns (no tool calls, no progress), inject a nudge to break the loop.
                if !refused && !runtime.state.is_completed && runtime.state.record_progress_hash_and_check_stagnation()
                {
                    let nudge = "It looks like you're repeating the same response. \
                                 If you're stuck, try a different approach: break the \
                                 problem into smaller steps, use different tools, or \
                                 declare the task complete if you have enough information.";
                    self.record_diagnostic(&mut event_recorder, &Diagnostic {
                        severity: DiagnosticSeverity::Warning, code: "agent.stagnation".into(),
                        summary: "The agent is repeating a response. A recovery prompt was added.".into(),
                        agent_details: json!({"provider": provider_name, "model": turn_model, "turn": turn + 1, "recovery": nudge}).to_string(),
                        correlation_id: format!("agent:{}:stagnation", self.session_id), actions: vec![],
                    });
                    runtime.state.add_synthetic_user_message(nudge.into());
                }
                if !refused
                    && supports_responses_chaining(
                        &provider_name,
                        self.provider_client.supports_responses_compaction(&turn_model),
                    )
                {
                    runtime.state.set_previous_response_chain_shared(
                        &provider_name,
                        &turn_model,
                        response.request_id.as_deref(),
                        Arc::clone(&sent_messages),
                    );
                }
                let turn_cost = response.usage.as_ref().and_then(|usage| {
                    let normalized = crate::llm::usage_cost::normalized_turn_usage(&provider_name, usage);
                    crate::llm::usage_cost::estimate_session_costs(&provider_name, &turn_model, &normalized)
                });
                match session_costs.record(turn_cost) {
                    Some(estimate) => {
                        runtime.state.total_cost_usd = Some(estimate.effective_usd);
                        let threshold = self.config().agent.harness.budget_warning_threshold;
                        match crate::llm::usage_cost::BudgetStatus::classify(
                            estimate.raw_usd,
                            max_budget_usd,
                            threshold,
                        ) {
                            crate::llm::usage_cost::BudgetStatus::Exceeded { max, .. } => {
                                runtime.state.outcome = TaskOutcome::budget_limit_reached(max, estimate.raw_usd);
                                break;
                            }
                            crate::llm::usage_cost::BudgetStatus::Warning { max, .. } if !budget_warning_emitted => {
                                budget_warning_emitted = true;
                                warn!(
                                    provider = %self.config().agent.provider,
                                    model = %turn_model,
                                    cost_usd = estimate.raw_usd,
                                    max_budget_usd = max,
                                    "Session cost approaching budget limit"
                                );
                                runtime.state.push_warning(format!(
                                    "Session cost ${:.4} has reached {:.0}% of the ${max:.2} budget. {}",
                                    estimate.raw_usd,
                                    threshold * 100.0,
                                    runtime.state.stats.total_usage.cache_summary()
                                ));
                            }
                            _ => {}
                        }
                    }
                    None => {
                        runtime.state.total_cost_usd = None;
                        if max_budget_usd.is_some() {
                            runtime.state.outcome = TaskOutcome::failed(
                                format!(
                                    "Pricing or usage became unavailable for `{provider_name}/{turn_model}`; budget enforcement stopped execution"
                                ),
                                Vec::new(),
                                Some("Select a model route with complete pricing".to_string()),
                                None,
                            );
                            should_write_blocked_handoff = true;
                            break;
                        }
                    }
                }
                // A refusal is terminal for this prompt: idle recovery would
                // resend it and be refused again, and any partial output or
                // tool calls were cut off by the provider, so neither is
                // committed as an answer nor executed.
                if refused {
                    let reason = refusal::refusal_reason(&response);
                    discard_refused_assistant_message(&mut runtime.state);
                    // The refused response is not part of the kept history, so
                    // a stored continuation id would point past it.
                    runtime.state.clear_previous_response_chain_for(&provider_name, &turn_model);
                    self.record_diagnostic(&mut event_recorder, &Diagnostic {
                        severity: DiagnosticSeverity::Warning, code: "provider.refused".into(),
                        summary: "The provider declined this request.".into(),
                        agent_details: json!({"provider": provider_name, "model": turn_model, "turn": turn + 1, "reason": reason}).to_string(),
                        correlation_id: format!("agent:{}:refusal:{}", self.session_id, turn + 1), actions: vec![],
                    });
                    runtime.state.outcome = TaskOutcome::refused(reason);
                    break;
                }

                self.runner_println(format_args!(
                    "{} {} {} received response, processing...",
                    agent_prefix,
                    self.agent_type,
                    style("(RECV)").green().bold()
                ));

                self.warn_on_empty_response(
                    &agent_prefix,
                    response.content.as_deref().unwrap_or(""),
                    response.tool_calls.as_ref().is_some_and(|tool_calls| !tool_calls.is_empty()),
                    &mut event_recorder,
                );

                let response_text = response.content_string();
                if !response_text.trim().is_empty() {
                    self.emit_final_assistant_message(&self.agent_type, &response_text);
                }

                let mut effective_tool_calls = response.tool_calls.clone();
                let mut forced_continuation = false;

                match self
                    .handle_planning_response(PlanningResponse {
                        runtime: &mut runtime,
                        response: &response,
                        effective_tool_calls: &mut effective_tool_calls,
                        planning_recovery: &mut planning_recovery,
                        planning_failure_detail: &mut planning_failure_detail,
                        planning_synthesis_required: &mut planning_synthesis_required,
                        planning_synthesis_turn,
                        session_store_handle: &session_store_handle,
                        task,
                        provider_name: &provider_name,
                        turn_model: &turn_model,
                        turn,
                    })
                    .await?
                {
                    PlanningResponseFlow::FallThrough => {}
                    PlanningResponseFlow::ContinueLoop => continue,
                    PlanningResponseFlow::BreakLoop => break,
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
                        &mut runtime,
                        &mut effective_tool_calls,
                        &mut event_recorder,
                        orchestration_enabled,
                        &provider_name,
                        &turn_model,
                        turn,
                        &mut should_write_blocked_handoff,
                        &mut forced_continuation,
                    )?
                    .is_break()
                {
                    break;
                }

                if self
                    .settle_coordinator_matrix(
                        &mut runtime,
                        &effective_tool_calls,
                        &mut forced_continuation,
                        &mut should_write_blocked_handoff,
                    )
                    .await?
                    .is_break()
                {
                    break;
                }

                match self
                    .assess_completion_gate(CompletionGate {
                        runtime: &mut runtime,
                        event_recorder: &mut event_recorder,
                        response: &response,
                        effective_tool_calls: &effective_tool_calls,
                        planning_recovery: &planning_recovery,
                        provider_name: &provider_name,
                        turn_model: &turn_model,
                        turn,
                        effective_task: &effective_task,
                        continuation_controller: &mut continuation_controller,
                        verification_recovery_used: &mut verification_recovery_used,
                        orchestration_enabled,
                        revision_rounds_used: &mut revision_rounds_used,
                        max_revision_rounds,
                        should_write_blocked_handoff: &mut should_write_blocked_handoff,
                        forced_continuation: &mut forced_continuation,
                        final_post: false,
                    })
                    .await?
                {
                    CompletionGateFlow::FallThrough => {}
                    CompletionGateFlow::Break => break,
                    CompletionGateFlow::ReturnErr(err) => return Err(err),
                }

                if let Some(tool_calls) = effective_tool_calls
                    .as_ref()
                    .filter(|tool_calls| !tool_calls.is_empty())
                    .cloned()
                {
                    self.execute_tool_call_batches(
                        tool_calls,
                        &mut runtime,
                        &mut event_recorder,
                        &agent_prefix,
                        is_gemini,
                        previous_response_chain_present,
                    )
                    .await?;
                    super::tool_dispatch_common::drain_and_record_runtime_events(&mut runtime, &mut event_recorder);

                    if let Some(outcome) = self.tool_registry.matrix_worker_outcome() {
                        runtime.state.outcome = if outcome == crate::exec::events::matrix::MatrixOutcome::Success {
                            TaskOutcome::Success
                        } else {
                            TaskOutcome::failed(format!("Matrix worker reported {outcome:?}"), vec![], None, None)
                        };
                        runtime.state.is_completed = true;
                        break;
                    }

                    if self.await_coordinator_matrix(&mut runtime).await? {
                        break;
                    }

                    // A final `message_user` post is the model's answer: assess
                    // completion on it now, exactly as for a tool-free reply.
                    if let Some(post) = event_recorder.take_final_post_text() {
                        let response = crate::llm::provider::LLMResponse {
                            content: Some(post),
                            finish_reason: crate::llm::provider::FinishReason::Stop,
                            ..Default::default()
                        };
                        match self
                            .assess_completion_gate(CompletionGate {
                                runtime: &mut runtime,
                                event_recorder: &mut event_recorder,
                                response: &response,
                                effective_tool_calls: &None,
                                planning_recovery: &planning_recovery,
                                provider_name: &provider_name,
                                turn_model: &turn_model,
                                turn,
                                effective_task: &effective_task,
                                continuation_controller: &mut continuation_controller,
                                verification_recovery_used: &mut verification_recovery_used,
                                orchestration_enabled,
                                revision_rounds_used: &mut revision_rounds_used,
                                max_revision_rounds,
                                should_write_blocked_handoff: &mut should_write_blocked_handoff,
                                forced_continuation: &mut forced_continuation,
                                final_post: true,
                            })
                            .await?
                        {
                            CompletionGateFlow::FallThrough => {}
                            CompletionGateFlow::Break => break,
                            CompletionGateFlow::ReturnErr(err) => return Err(err),
                        }
                    }
                }

                // Refresh tool definitions if the catalog was mutated during tool
                // execution (e.g. tools.load / tools.unload / skill activation).
                if self
                    .refresh_runtime_prompt_bundle_if_catalog_changed(&mut prompt_bundle, is_simple_task)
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
                    calls.iter().any(|call| {
                        call.function.as_ref().map(|function| function.name.as_str()) == Some(tools::UNIFIED_EXEC)
                    })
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
                            self.record_warning(
                                &agent_prefix,
                                &mut runtime.state,
                                &mut event_recorder,
                                warning_message.clone(),
                            );
                            runtime.state.add_synthetic_user_message(warning_message);
                            runtime.state.outcome = TaskOutcome::StoppedNoAction;
                            break;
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
                    break;
                }
            }

            self.finalize_task_execution(TaskFinalization {
                runtime: &mut runtime,
                event_recorder: &mut event_recorder,
                planning_recovery: &mut planning_recovery,
                planning_failure_detail: &mut planning_failure_detail,
                planning_handoff_text,
                should_write_blocked_handoff: &mut should_write_blocked_handoff,
                session_store_handle: &session_store_handle,
                task,
                run_started_at,
                agent_prefix: &agent_prefix,
                effective_task: &effective_task,
                max_context_tokens,
                session_costs: &session_costs,
            })
            .await
        }
        .await;

        let result = match result {
            Ok((task_results, steering_receiver)) => {
                *self.steering_receiver.lock() = steering_receiver;
                Ok(task_results)
            }
            Err(err) => {
                event_recorder.thread_failed(
                    &self.session_id,
                    &format!("{err:#}"),
                    runtime.state.stats.turns_executed.max(1),
                );
                *self.undelivered_follow_ups.lock() = runtime.take_unapplied_follow_up_texts();
                *self.steering_receiver.lock() = runtime.take_steering_receiver();
                Err(err)
            }
        };

        let result = finalize::close_session_store(session_store_handle, result).await;
        self.tool_registry.set_harness_task(None);
        result
    }
}

mod assessment;
mod coordinator_wait;
mod dispatch_gates;
mod planning;
use planning::{PlanningResponse, PlanningResponseFlow};
mod finalize;
use assessment::{CompletionGate, CompletionGateFlow};
mod pre_request;
mod turn_admission;
mod turn_budget;
mod turn_prepare;
mod turn_reasoning;
mod turn_request;
use finalize::TaskFinalization;

#[cfg(test)]
mod tests;
