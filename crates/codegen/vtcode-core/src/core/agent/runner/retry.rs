//! Retries for the runner's model requests.
//!
//! A transient provider failure resends the one request that failed. The task
//! is never restarted: its conversation would be lost while its edits stay in
//! the workspace.

use super::AgentRunner;
use crate::core::agent::events::ExecEventRecorder;
use crate::core::agent::runtime::{AgentRuntime, RuntimeControl, TurnExecution};
use crate::core::agent::task::{ContextItem, Task, TaskOutcome, TaskResults};
use crate::error::{Result as VtCodeResult, VtCodeError};
use crate::llm::provider::{LLMRequest, LLMResponse};
use crate::retry::{RetryPolicyCoreExt, task_retry_policy};
use anyhow::Result;
use std::time::Duration;
use tracing::{info, warn};
use vtcode_commons::ErrorCategory;
use vtcode_commons::diagnostics::{Diagnostic, DiagnosticSeverity, redact_diagnostic};
use vtcode_commons::sanitizer::sanitize_provider_diagnostic;

#[derive(Clone, Copy)]
enum RetryDiagnosticStatus {
    Retrying,
    Recovered,
    Stopped,
}

impl AgentRunner {
    fn retry_diagnostic(&self, status: RetryDiagnosticStatus, evidence: serde_json::Value) -> Diagnostic {
        let (severity, code, summary) = match status {
            RetryDiagnosticStatus::Retrying => (
                DiagnosticSeverity::Warning,
                "agent.retrying",
                "The model request failed. Sending it again within the retry budget; cancel to stop.",
            ),
            RetryDiagnosticStatus::Recovered => {
                (DiagnosticSeverity::Info, "agent.retry_recovered", "The model request succeeded after retrying.")
            }
            RetryDiagnosticStatus::Stopped => (
                DiagnosticSeverity::Error,
                "agent.retry_stopped",
                "The task could not recover. Review Details before retrying.",
            ),
        };
        redact_diagnostic(&Diagnostic {
            severity,
            code: code.into(),
            summary: summary.into(),
            correlation_id: format!("agent-retry:{}", self.session_id),
            agent_details: serde_json::json!({
                "provider": self.provider_client.name(),
                "model": self.model,
                "max_retries": self.request_retries,
                "allowance_scope": "model_request",
                "evidence": evidence,
            })
            .to_string(),
            actions: Vec::new(),
        })
    }

    /// Wait before resending a request that failed on 0-indexed `attempt`, or
    /// `None` when the failure is permanent or the retries are used up.
    fn request_retry_delay(&self, error: &anyhow::Error, attempt: u32) -> Option<Duration> {
        let policy = task_retry_policy(self.request_retries);
        let decision = policy.decision_for_anyhow(error, attempt, None);
        let metrics = self.tool_registry.metrics_collector();
        let Some(delay) = decision.delay.filter(|_| decision.retryable) else {
            if decision.category.is_retryable() && attempt > 0 {
                metrics.record_retry_exhausted();
            }
            return None;
        };
        metrics.record_retry_attempt();
        warn!(attempt = attempt + 1, category = ?decision.category, delay_ms = delay.as_millis() as u64, error = %error, "model request failed; retrying");
        self.emit_diagnostic(&self.retry_diagnostic(
            RetryDiagnosticStatus::Retrying,
            serde_json::json!({
                "attempt": attempt + 1,
                "category": format!("{:?}", decision.category),
                "error": sanitize_provider_diagnostic(format!("{error:#}")),
                "delay_ms": delay.as_millis(),
            }),
        ));
        Some(delay)
    }

    fn note_request_success(&self, attempt: u32) {
        if attempt == 0 {
            return;
        }
        self.tool_registry.metrics_collector().record_retry_success();
        info!(attempt = attempt + 1, "model request succeeded after retry");
        self.emit_diagnostic(
            &self.retry_diagnostic(RetryDiagnosticStatus::Recovered, serde_json::json!({ "attempt": attempt + 1 })),
        );
    }

    /// Run one turn, resending its request after transient failures. No tool
    /// has run when a request fails, and a failed attempt leaves nothing in the
    /// history, so resending is safe. A stop during the wait cancels the run and
    /// returns `Ok(None)`. Planning has its own request allowance and recovery,
    /// so its failures are returned at once.
    pub(super) async fn run_turn_with_retry(
        &mut self,
        runtime: &mut AgentRuntime,
        event_recorder: &mut ExecEventRecorder,
        request: LLMRequest,
        streaming_timeout: Option<Duration>,
    ) -> Result<Option<TurnExecution>> {
        let mut attempt = 0;
        loop {
            let error = match runtime
                .run_turn_once(&mut self.provider_client, request.clone(), streaming_timeout)
                .await
            {
                Ok(output) => {
                    self.note_request_success(attempt);
                    return Ok(Some(output));
                }
                Err(error) => error,
            };
            if self.tool_registry.is_planning_active() {
                return Err(error);
            }
            let Some(delay) = self.request_retry_delay(&error, attempt) else {
                return Err(error);
            };
            super::tool_dispatch_common::drain_and_record_runtime_events(runtime, event_recorder);
            if matches!(runtime.wait_for_retry(delay).await, RuntimeControl::StopRequested) {
                runtime.state.outcome = TaskOutcome::Cancelled;
                return Ok(None);
            }
            attempt += 1;
        }
    }

    /// Send a request outside the turn loop (planner, evaluator), resending it
    /// after transient failures.
    pub(super) async fn generate_with_retry(&self, request: LLMRequest) -> Result<LLMResponse> {
        let mut attempt = 0;
        loop {
            let error = match self.provider_client.generate(request.clone()).await {
                Ok(response) => {
                    self.note_request_success(attempt);
                    return Ok(response);
                }
                Err(error) => anyhow::Error::new(error),
            };
            let Some(delay) = self.request_retry_delay(&error, attempt) else {
                return Err(error);
            };
            tokio::time::sleep(delay).await;
            attempt += 1;
        }
    }

    /// Execute a task, resending each model request up to `max_retries` times
    /// instead of the configured `agent.max_task_retries`. Transient failures are
    /// timeouts, network errors, rate limits, and 5xx; permanent errors, such as
    /// failed authentication, end the task at once.
    pub async fn execute_task_with_retry(
        &mut self,
        task: &Task,
        contexts: &[ContextItem],
        max_retries: u32,
    ) -> VtCodeResult<TaskResults> {
        let configured = std::mem::replace(&mut self.request_retries, max_retries);
        let result = Box::pin(self.execute_task(task, contexts)).await;
        self.request_retries = configured;
        result.map_err(|error| {
            let error = VtCodeError::from(error);
            let category: ErrorCategory = error.category;
            warn!(task_id = %task.id, ?category, error = %error, "agent task failed");
            self.emit_diagnostic(&self.retry_diagnostic(
                RetryDiagnosticStatus::Stopped,
                serde_json::json!({
                    "task_id": task.id,
                    "category": format!("{category:?}"),
                    "error": sanitize_provider_diagnostic(error.to_string()),
                }),
            ));
            error
        })
    }
}
