//! Reasoning-effort and sampling resolution for the `execute_task` loop:
//! explicit-effort mapping (with the degrade-to-blocked path), capability
//! prefix hash, mid-task change advisories, and sampling-param dropping
//! for shaped providers.

use super::super::AgentRunner;
use super::RuntimePromptBundle;
use crate::config::models::Provider as ModelProvider;
use crate::config::types::ReasoningEffortLevel;
use crate::core::agent::events::ExecEventRecorder;
use crate::core::agent::runtime::AgentRuntime;
use crate::core::agent::task::TaskOutcome;
use crate::llm::provider::SamplingOverrides;
use anyhow::Result;

/// Parameters for [`AgentRunner::resolve_turn_reasoning`].
pub(super) struct ResolveReasoning<'a> {
    pub runtime: &'a mut AgentRuntime,
    pub prompt_bundle: &'a RuntimePromptBundle,
    pub event_recorder: &'a mut ExecEventRecorder,
    pub turn_model: &'a str,
    pub turn_reasoning: Option<ReasoningEffortLevel>,
    pub sampling_overrides: &'a SamplingOverrides,
    pub provider_kind: ModelProvider,
    pub should_write_blocked_handoff: &'a mut bool,
}

/// Resolved reasoning and sampling values for request assembly.
pub(super) struct ReasoningSelection {
    pub reasoning_effort: Option<ReasoningEffortLevel>,
    pub capability_prefix_hash: u64,
    pub temperature: Option<f32>,
    pub top_p_override: Option<f32>,
    pub top_k_override: Option<i32>,
    pub drop_sampling_params: bool,
}

pub(super) enum ReasoningOutcome {
    Break,
    Proceed(ReasoningSelection),
}

impl AgentRunner {
    pub(super) async fn resolve_turn_reasoning(&self, params: ResolveReasoning<'_>) -> Result<ReasoningOutcome> {
        let ResolveReasoning {
            runtime,
            prompt_bundle,
            event_recorder,
            turn_model,
            turn_reasoning,
            sampling_overrides,
            provider_kind,
            should_write_blocked_handoff,
        } = params;

        let reasoning_mapping = turn_reasoning
            .map(|requested| {
                crate::llm::reasoning_effort::ReasoningEffortMapper::resolve_explicit(
                    self.provider_client.as_ref(),
                    turn_model,
                    requested,
                    self.config().agent.allow_reasoning_effort_downgrade,
                )
            })
            .transpose()
            .map(Option::flatten);
        let reasoning_effort = match reasoning_mapping {
            Ok(mapping) => mapping,
            Err(error) => {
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
                    Some("Choose a supported reasoning effort or explicitly enable downgrade".to_string()),
                    None,
                );
                return Ok(ReasoningOutcome::Break);
            }
        }
        .map(|mapping| {
            if mapping.degraded() {
                tracing::warn!(requested = %mapping.requested, effective = %mapping.effective,
                    model = %turn_model, "Harness reasoning effort explicitly downgraded");
            }
            mapping.effective
        })
        .filter(|effort| *effort != ReasoningEffortLevel::None);
        let reasoning_active = reasoning_effort
            .is_some_and(|effort| !matches!(effort, ReasoningEffortLevel::None | ReasoningEffortLevel::Unknown));
        let capability_prefix_hash = crate::core::agent::hash_utils::PromptCapabilityIdentity::resolve(
            self.provider_client.as_ref(),
            turn_model,
            reasoning_effort,
            prompt_bundle.tool_snapshot.epoch,
        )
        .prefix_hash(prompt_bundle.request_envelope.prefix_hash());

        // Reasoning-effort-change advisory (Phase E4): a mid-task
        // change to the reasoning effort alters the request prefix,
        // which invalidates the provider prompt cache for the next
        // request.
        if runtime.state.note_reasoning_effort_change(reasoning_effort) {
            let message = "Reasoning effort changed mid-task; provider prompt cache \
                            will be invalidated and the next request re-pays full \
                            input cost."
                .to_string();
            tracing::warn!("{message}");
            runtime.state.push_warning(message);
        }

        // Model-change advisory: prompt caches are unique per model,
        // so a mid-task switch rebuilds the cache at full input cost
        // even when the rest of the prefix is unchanged. Prefer
        // resolving the model up front; when a switch is unavoidable,
        // expect one full-price request before hits resume.
        if runtime.state.note_model_change(turn_model) {
            let message = "Model changed mid-task; provider prompt cache \
                            will be invalidated and the next request re-pays full \
                            input cost."
                .to_string();
            tracing::warn!("{message}");
            runtime.state.push_warning(message);
        }

        let anthropic_shaped = matches!(provider_kind, ModelProvider::Anthropic | ModelProvider::Minimax);
        // Anthropic Messages (API 2026-10-21) rejects sampling even
        // when reasoning is off, so the drop is unconditional.
        let drop_sampling_params = sampling_overrides.drops_sampling_params(anthropic_shaped, reasoning_active);
        let temperature = if drop_sampling_params {
            None
        } else {
            Some(sampling_overrides.temperature.unwrap_or(self.config().agent.temperature))
        };
        let mut top_p_override = sampling_overrides.top_p;
        let mut top_k_override = sampling_overrides.top_k;
        if drop_sampling_params {
            // Keep the payload inside what our Anthropic reasoning
            // validator accepts: `validate_reasoning_constraints`
            // rejects any top_k and requires top_p in [0.95, 1.0]
            // while extended thinking is active.
            top_k_override = None;
            top_p_override = top_p_override.filter(|value| *value >= 0.95);
        }

        Ok(ReasoningOutcome::Proceed(ReasoningSelection {
            reasoning_effort,
            capability_prefix_hash,
            temperature,
            top_p_override,
            top_k_override,
            drop_sampling_params,
        }))
    }
}
