//! Request assembly for the `execute_task` loop: inspection-mode sync,
//! response-chain message preparation, harness request-plan building,
//! pre-flight validation, the token-budget trajectory row, and the
//! cache-gap advisory.

use super::super::AgentRunner;
use super::super::execute_helpers::prepare_responses_request_messages;
use super::RuntimePromptBundle;
use super::TokenBudgetBreakdownRecord;
use super::pre_request::TurnRequestInputs;
use crate::config::types::ReasoningEffortLevel;
use crate::core::agent::harness_kernel::{HarnessRequestPlanInput, build_harness_request_plan};
use crate::core::agent::runtime::AgentRuntime;
use crate::llm::provider::{LLMRequest, Message, ParallelToolConfig, ToolChoice};
use anyhow::Result;
use std::sync::Arc;
use std::time::Duration;

/// Parameters for [`AgentRunner::assemble_turn_request`].
pub(super) struct AssembleRequest<'a> {
    pub runtime: &'a mut AgentRuntime,
    pub prompt_bundle: &'a RuntimePromptBundle,
    pub turn_model: &'a str,
    pub provider_name: &'a str,
    pub turn_inputs: &'a TurnRequestInputs,
    pub normalized_messages: &'a Arc<Vec<Message>>,
    pub estimated: usize,
    pub prompt_overhead_tokens: usize,
    pub turn: usize,
    pub reasoning_effort: Option<ReasoningEffortLevel>,
    pub capability_prefix_hash: u64,
    pub temperature: Option<f32>,
    pub top_p_override: Option<f32>,
    pub top_k_override: Option<i32>,
    pub drop_sampling_params: bool,
    pub parallel_tool_config: Option<Box<ParallelToolConfig>>,
}

/// The validated request plus call bookkeeping for intake.
pub(super) struct AssembledRequest {
    pub request: LLMRequest,
    pub previous_response_chain_present: bool,
    pub sent_messages: Arc<Vec<Message>>,
    pub streaming_timeout: Option<Duration>,
}

impl AgentRunner {
    pub(super) async fn assemble_turn_request(&self, params: AssembleRequest<'_>) -> Result<AssembledRequest> {
        let AssembleRequest {
            runtime,
            prompt_bundle,
            turn_model,
            provider_name,
            turn_inputs,
            normalized_messages,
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
        } = params;

        self.tool_registry
            .set_inspection_mode(self.config().agent.harness.inspection.mode);
        self.tool_registry.reconcile_source_inspection(normalized_messages);
        let (request_messages, previous_response_id) = prepare_responses_request_messages(
            &mut runtime.state.previous_response_chains,
            provider_name,
            self.provider_client.supports_responses_compaction(turn_model),
            turn_model,
            normalized_messages,
        );
        let request_messages = match request_messages {
            std::borrow::Cow::Borrowed(_) => Arc::clone(normalized_messages),
            std::borrow::Cow::Owned(messages) => Arc::new(messages),
        };
        let request = build_harness_request_plan(HarnessRequestPlanInput {
            messages: request_messages,
            system_prompt: prompt_bundle.request_envelope.system_prompt(),
            tools: (!turn_inputs.tool_free_turn && !prompt_bundle.request_envelope.ordered_tools().is_empty())
                .then(|| prompt_bundle.request_envelope.ordered_tools()),
            model: turn_model.to_string(),
            max_tokens: turn_inputs.max_tokens,
            temperature,
            top_p: top_p_override,
            top_k: top_k_override,
            presence_penalty: if drop_sampling_params {
                None
            } else {
                turn_inputs.sampling_overrides.presence_penalty
            },
            frequency_penalty: if drop_sampling_params {
                None
            } else {
                turn_inputs.sampling_overrides.frequency_penalty
            },
            stream: self.provider_client.supports_streaming(),
            tool_choice: if turn_inputs.tool_free_turn {
                Some(ToolChoice::None)
            } else if provider_name.eq_ignore_ascii_case("openai")
                && !prompt_bundle.tool_snapshot.active_tool_names.is_empty()
            {
                Some(ToolChoice::allowed_tools_auto(prompt_bundle.tool_snapshot.active_tool_names.as_ref().clone()))
            } else {
                None
            },
            parallel_tool_config,
            reasoning_effort,
            persistent_deadline_unix_secs: (reasoning_effort == Some(ReasoningEffortLevel::Persistent))
                .then(|| {
                    self.provider_client
                        .persistent_deadline()
                        .map(|deadline| deadline.cutoff_unix_secs)
                })
                .flatten(),
            verbosity: turn_inputs.turn_verbosity,
            metadata: None,
            context_management: None,
            previous_response_id,
            // Keep the wire key stable per session. OpenAI routes by
            // (prefix hash + key); the key must stay consistent across
            // requests sharing a prefix ("Use prompt_cache_key
            // consistently"). Per-turn suffixes (capability/catalog
            // hashes) fragment routing buckets without benefit: distinct
            // prefixes already route distinctly via their prefix hash,
            // and a suffix that changes on tool-catalog churn busts an
            // otherwise reusable routing affinity every few turns.
            // Prefix identity stays tracked per request via
            // `tool_catalog_hash` / `system_prompt_prefix_hash` below.
            // Sticky-routing providers receive namespaced session lineage
            // for documented sticky routing even when the OpenAI cache
            // block is off.
            prompt_cache_key: crate::config::build_session_affinity_prompt_cache_key(
                provider_name,
                crate::config::session_affinity_key_enabled(
                    provider_name,
                    self.config().prompt_cache.enabled,
                    self.config().prompt_cache.providers.openai.enabled,
                ),
                &self.config().prompt_cache.providers.openai.prompt_cache_key_mode,
                Some(&self.session_id),
            ),
            prompt_cache_profile: None,
            tool_catalog_hash: prompt_bundle.request_envelope.catalog_hash(),
            system_prompt_prefix_hash: Some(capability_prefix_hash),
        })
        .request;
        // Cheap pre-flight: catch malformed requests (empty system
        // prompt, no messages, duplicate tool names, missing required
        // properties) before paying for an API round-trip.
        self.validate_llm_request(&request)?;
        self.traj.log(&TokenBudgetBreakdownRecord {
            kind: "token_budget_breakdown",
            turn,
            run_id: &self.session_id,
            turn_id: &self.session_id,
            provider: provider_name,
            model: turn_model,
            system_prompt_tokens: prompt_bundle.system_prompt_report.token_estimate as usize,
            tool_schema_tokens: prompt_bundle.tool_def_tokens as usize,
            message_history_tokens: estimated.saturating_sub(prompt_overhead_tokens),
            on_wire_tools: if turn_inputs.tool_free_turn {
                0
            } else {
                prompt_bundle.request_envelope.ordered_tools().len()
            },
            client_local_deferral: false,
            tool_free_recovery: turn_inputs.tool_free_turn,
            first_call: turn == 0,
            fixed_overhead_tokens: prompt_overhead_tokens,
            ts: chrono::Utc::now().timestamp(),
        });
        let previous_response_chain_present = request.previous_response_id.is_some();
        // O(1) Arc bump: keeps the sent history available for
        // set_previous_response_chain while the request still holds it
        // for providers that validate messages (e.g. MiMo) during
        // stream().
        let sent_messages = Arc::clone(&request.messages);
        // Compute timeout before the call to avoid simultaneous mutable/immutable
        // borrows of `self` (provider_client vs config).
        let streaming_timeout = self
            .config()
            .timeouts
            .ceiling_duration(self.config().timeouts.streaming_ceiling_seconds);

        // Cache-gap advisory (Phase E1): warn once per gap when the
        // provider prompt cache has likely expired since the last
        // request, so this request may unexpectedly re-pay full
        // input cost.
        if let Some(threshold) = self.config().prompt_cache.gap_threshold_secs_for_route(
            provider_name,
            turn_model,
            self.provider_client.requested_prompt_cache_ttl(turn_model),
        ) {
            let threshold = Duration::from_secs(threshold);
            if runtime.state.stats.total_usage.cached_input_tokens > 0
                && let Some(elapsed) = runtime.state.cache_gap_exceeds(threshold)
            {
                let gap = crate::llm::request_gap::format_gap(elapsed);
                let message = format!(
                    "~{gap} since the last request; the provider prompt cache may have expired, so this request may rebuild cached input."
                );
                tracing::warn!("{message}");
                runtime.state.push_warning(message);
            }
        }
        runtime.state.note_request_sent();

        Ok(AssembledRequest {
            request,
            previous_response_chain_present,
            sent_messages,
            streaming_timeout,
        })
    }
}
