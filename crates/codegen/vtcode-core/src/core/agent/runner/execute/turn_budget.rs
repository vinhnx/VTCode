//! Per-turn context budgeting for the `execute_task` loop: context-window
//! denominator, history projection, auto-compaction, the advisory
//! pre-flight token check, and parallel-tool config selection.

use super::super::AgentRunner;
use super::RuntimePromptBundle;
use crate::core::agent::events::ExecEventRecorder;
use crate::core::agent::runtime::AgentRuntime;
use crate::llm::provider::{Message, ParallelToolConfig};
use anyhow::Result;
use std::sync::Arc;

/// Parameters for [`AgentRunner::budget_turn_context`].
pub(super) struct BudgetTurn<'a> {
    pub runtime: &'a mut AgentRuntime,
    pub prompt_bundle: &'a mut RuntimePromptBundle,
    pub event_recorder: &'a mut ExecEventRecorder,
    pub turn_model: &'a str,
    pub turn: usize,
    pub max_tokens: Option<u32>,
    pub preserve_recent_turns: usize,
}

/// Budgeted request history and the token arithmetic around it.
pub(super) struct BudgetedContext {
    pub normalized_messages: Arc<Vec<Message>>,
    pub estimated: usize,
    pub prompt_overhead_tokens: usize,
    pub parallel_tool_config: Option<Box<ParallelToolConfig>>,
}

impl AgentRunner {
    pub(super) async fn budget_turn_context(&mut self, params: BudgetTurn<'_>) -> Result<BudgetedContext> {
        let BudgetTurn {
            runtime,
            prompt_bundle,
            event_recorder,
            turn_model,
            turn,
            max_tokens,
            preserve_recent_turns,
        } = params;

        let context_budget =
            crate::compaction::effective_context_budget(Some(self.config()), self.provider_client.as_ref(), turn_model);
        runtime.state.constraints.max_context_tokens = context_budget;
        let reserved_output_tokens = max_tokens
            .map_or(crate::compaction::memory_envelope::DEFAULT_OUTPUT_RESERVE_TOKENS, |value| value as usize);
        let prompt_overhead_tokens = (prompt_bundle.system_prompt_report.token_estimate as usize)
            .saturating_add(prompt_bundle.tool_def_tokens as usize);
        tracing::info!(
            turn, model = %turn_model, context_budget,
            reserved_output_tokens, prompt_overhead_tokens,
            "Resolved per-turn context budget denominator"
        );
        let mut normalized_messages =
            self.project_request_history(&runtime.state, turn_model, prompt_overhead_tokens, reserved_output_tokens);
        let projected_token_usage = normalized_messages
            .iter()
            .map(Message::estimate_tokens)
            .fold(0usize, usize::saturating_add)
            .saturating_add(prompt_overhead_tokens);
        let compacted = self
            .maybe_auto_compact(
                &mut runtime.state,
                event_recorder,
                turn_model,
                preserve_recent_turns,
                projected_token_usage,
                reserved_output_tokens,
                &mut prompt_bundle.request_envelope,
            )
            .await;
        let estimated = if compacted {
            normalized_messages = self.project_request_history(
                &runtime.state,
                turn_model,
                prompt_overhead_tokens,
                reserved_output_tokens,
            );
            normalized_messages
                .iter()
                .map(Message::estimate_tokens)
                .fold(0usize, usize::saturating_add)
                .saturating_add(prompt_overhead_tokens)
        } else {
            projected_token_usage
        };
        let budget = context_budget.saturating_sub(reserved_output_tokens);
        let fits = context_budget == 0 || estimated <= budget;
        if !fits {
            // Advisory only: the estimate can overshoot (un-droppable
            // messages, suppressed compaction), and the provider owns
            // the authoritative context limit. Aborting here turned a
            // recoverable situation into a dead `exec`/auto run.
            tracing::warn!(
                estimated,
                budget,
                "Pre-flight token check failed: prompt exceeds context budget after compaction"
            );
            #[allow(
                clippy::cast_sign_loss,
                reason = "Intentional compatibility, platform, or test-only suppression."
            )]
            let pct = (estimated as f64 / budget.max(1) as f64 * 100.0) as u32;
            runtime
                .state
                .warnings
                .push(format!("Pre-flight check: {pct}% of context budget used before LLM call"));
        }

        let parallel_tool_config = if self.provider_client.supports_parallel_tool_config(turn_model) {
            Some(Box::new(ParallelToolConfig::anthropic_optimized()))
        } else {
            None
        };

        Ok(BudgetedContext {
            normalized_messages,
            estimated,
            prompt_overhead_tokens,
            parallel_tool_config,
        })
    }
}
