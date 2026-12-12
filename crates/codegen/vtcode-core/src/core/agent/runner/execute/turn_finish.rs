//! Post-response stages of the `execute_task` loop: receive-side notices,
//! planning response, escalation gate, coordinator settle, completion
//! gates, tool batches, and the loop tail (prompt refresh, latency
//! events, idle-stretch handling, continuation decision).

use super::super::AgentRunner;
use super::assessment::{CompletionGate, CompletionGateFlow};
use super::planning::{PlanningResponse, PlanningResponseFlow};
use crate::config::models::Provider as ModelProvider;
use crate::core::agent::events::{ExecEventRecorder, SessionStoreSinkHandle};
use crate::core::agent::runner::continuation::ContinuationController;
use crate::core::agent::runtime::AgentRuntime;
use crate::core::agent::task::Task;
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
}
