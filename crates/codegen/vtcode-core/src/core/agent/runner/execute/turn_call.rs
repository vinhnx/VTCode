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

        let turn_output = match runtime
            .run_turn_once(&mut self.provider_client, request, streaming_timeout)
            .await
        {
            Ok(output) => output,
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
}
