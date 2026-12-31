//! Model call and response intake for the `execute_task` loop: the
//! `run_turn_once` call with its planning-provider-failure path, event
//! draining, stop-reason recording, refusal detection, stagnation
//! nudge, and response-chain bookkeeping.

use super::super::AgentRunner;
use super::super::execute_helpers::stop_reason_from_finish_reason;
use crate::core::agent::events::ExecEventRecorder;
use crate::core::agent::refusal;
use crate::core::agent::runtime::AgentRuntime;
use crate::core::agent::task::TaskOutcome;
use crate::exec::events::planning::{PlanningRecoverySnapshot, PlanningResponseClass};
use crate::llm::provider::{LLMRequest, LLMResponse, Message, supports_responses_chaining};
use anyhow::Result;
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;
use vtcode_commons::diagnostics::{Diagnostic, DiagnosticSeverity};

/// Parameters for [`AgentRunner::call_turn_model`].
pub(super) struct CallTurnModel<'a> {
    pub runtime: &'a mut AgentRuntime,
    pub event_recorder: &'a mut ExecEventRecorder,
    pub provider_name: &'a str,
    pub turn_model: &'a str,
    pub turn: usize,
    pub request: LLMRequest,
    pub streaming_timeout: Option<Duration>,
    pub sent_messages: Arc<Vec<Message>>,
    pub planning_recovery: &'a mut PlanningRecoverySnapshot,
    pub planning_failure_detail: &'a mut Option<String>,
}

/// The model response plus its refusal flag, before cost accounting.
pub(super) struct ModelResponse {
    pub response: LLMResponse,
    pub refused: bool,
}

pub(super) enum CallOutcome {
    Break,
    Proceed(Box<ModelResponse>),
}

impl AgentRunner {
    pub(super) async fn call_turn_model(&mut self, params: CallTurnModel<'_>) -> Result<CallOutcome> {
        let CallTurnModel {
            runtime,
            event_recorder,
            provider_name,
            turn_model,
            turn,
            request,
            streaming_timeout,
            sent_messages,
            planning_recovery,
            planning_failure_detail,
        } = params;

        let turn_output = match self
            .run_turn_with_retry(runtime, event_recorder, request, streaming_timeout)
            .await
        {
            Ok(Some(output)) => output,
            Ok(None) => return Ok(CallOutcome::Break),
            Err(error) if self.tool_registry.is_planning_active() => {
                if matches!(runtime.state.outcome, TaskOutcome::Cancelled) {
                    return Ok(CallOutcome::Break);
                }
                super::super::tool_dispatch_common::drain_and_record_runtime_events(runtime, event_recorder);
                planning_recovery.record_response_class(PlanningResponseClass::ProviderFailure);
                *planning_failure_detail = Some(format!("Planning provider request failed: {error:#}"));
                runtime.state.outcome = TaskOutcome::failed(
                    "Planning needs your input after a provider failure.".to_owned(),
                    vec![],
                    None,
                    None,
                );
                return Ok(CallOutcome::Break);
            }
            Err(error) => return Err(error),
        };
        super::super::tool_dispatch_common::drain_and_record_runtime_events(runtime, event_recorder);
        let response = turn_output.response;
        runtime.state.stop_reason = Some(stop_reason_from_finish_reason(&response.finish_reason));
        let refused = refusal::is_refusal(&response);

        // --- Progress stagnation detection ---
        // If the assistant produces near-identical responses across consecutive
        // turns (no tool calls, no progress), inject a nudge to break the loop.
        if !refused && !runtime.state.is_completed && runtime.state.record_progress_hash_and_check_stagnation() {
            let nudge = "It looks like you're repeating the same response. \
                         If you're stuck, try a different approach: break the \
                         problem into smaller steps, use different tools, or \
                         declare the task complete if you have enough information.";
            self.record_diagnostic(event_recorder, &Diagnostic {
                severity: DiagnosticSeverity::Warning, code: "agent.stagnation".into(),
                summary: "The agent is repeating a response. A recovery prompt was added.".into(),
                agent_details: serde_json::json!({"provider": provider_name, "model": turn_model, "turn": turn + 1, "recovery": nudge}).to_string(),
                correlation_id: format!("agent:{}:stagnation", self.session_id), actions: vec![],
            });
            runtime.state.add_synthetic_user_message(nudge.into());
        }
        if !refused
            && supports_responses_chaining(
                provider_name,
                self.provider_client.supports_responses_compaction(turn_model),
            )
        {
            runtime.state.set_previous_response_chain_shared(
                provider_name,
                turn_model,
                response.request_id.as_deref(),
                Arc::clone(&sent_messages),
            );
        }
        Ok(CallOutcome::Proceed(Box::new(ModelResponse { response, refused })))
    }

    /// Record the turn cost, enforce the USD budget, and apply the
    /// terminal refusal path. Outcome is set before every Break.
    pub(super) async fn account_turn_cost(&self, params: AccountTurnCost<'_>) -> super::TurnFlow {
        let AccountTurnCost {
            runtime,
            event_recorder,
            session_costs,
            provider_name,
            turn_model,
            turn,
            response,
            refused,
            max_budget_usd,
            budget_warning_emitted,
            should_write_blocked_handoff,
        } = params;

        let turn_cost = response.usage.as_ref().and_then(|usage| {
            let normalized = crate::llm::usage_cost::normalized_turn_usage(provider_name, usage);
            crate::llm::usage_cost::estimate_session_costs(provider_name, turn_model, &normalized)
        });
        match session_costs.record(turn_cost) {
            Some(estimate) => {
                runtime.state.total_cost_usd = Some(estimate.effective_usd);
                let threshold = self.config().agent.harness.budget_warning_threshold;
                match crate::llm::usage_cost::BudgetStatus::classify(estimate.raw_usd, max_budget_usd, threshold) {
                    crate::llm::usage_cost::BudgetStatus::Exceeded { max, .. } => {
                        runtime.state.outcome = TaskOutcome::budget_limit_reached(max, estimate.raw_usd);
                        return super::TurnFlow::Break;
                    }
                    crate::llm::usage_cost::BudgetStatus::Warning { max, .. } if !*budget_warning_emitted => {
                        *budget_warning_emitted = true;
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
                    *should_write_blocked_handoff = true;
                    return super::TurnFlow::Break;
                }
            }
        }
        // A refusal is terminal for this prompt: idle recovery would
        // resend it and be refused again, and any partial output or
        // tool calls were cut off by the provider, so neither is
        // committed as an answer nor executed.
        if refused {
            let reason = refusal::refusal_reason(response);
            super::super::execute_helpers::discard_refused_assistant_message(&mut runtime.state);
            // The refused response is not part of the kept history, so
            // a stored continuation id would point past it.
            runtime.state.clear_previous_response_chain_for(provider_name, turn_model);
            self.record_diagnostic(event_recorder, &Diagnostic {
                severity: DiagnosticSeverity::Warning, code: "provider.refused".into(),
                summary: "The provider declined this request.".into(),
                agent_details: serde_json::json!({"provider": provider_name, "model": turn_model, "turn": turn + 1, "reason": reason}).to_string(),
                correlation_id: format!("agent:{}:refusal:{}", self.session_id, turn + 1), actions: vec![],
            });
            runtime.state.outcome = TaskOutcome::refused(reason);
            return super::TurnFlow::Break;
        }
        super::TurnFlow::Continue
    }
}

/// Parameters for [`AgentRunner::account_turn_cost`].
pub(super) struct AccountTurnCost<'a> {
    pub runtime: &'a mut AgentRuntime,
    pub event_recorder: &'a mut ExecEventRecorder,
    pub session_costs: &'a mut crate::llm::usage_cost::SessionCostAccumulator,
    pub provider_name: &'a str,
    pub turn_model: &'a str,
    pub turn: usize,
    pub response: &'a LLMResponse,
    pub refused: bool,
    pub max_budget_usd: Option<f64>,
    pub budget_warning_emitted: &'a mut bool,
    pub should_write_blocked_handoff: &'a mut bool,
}
