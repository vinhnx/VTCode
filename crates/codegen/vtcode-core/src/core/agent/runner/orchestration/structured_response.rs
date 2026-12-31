//! Tool-free JSON requests of the harness planner, replanner, evaluator, and
//! skeptic panel: request shape, output limits, and recovery from a cut-off.

use super::super::AgentRunner;
use super::json_payload::parse_json_response;
use crate::config::models::model_catalog_entry;
use crate::config::types::ReasoningEffortLevel;
use crate::llm::provider::{FinishReason, LLMRequest, LLMResponse, Message, ToolDefinition};
use anyhow::{Context, Error, Result};
use serde::Deserialize;
use std::sync::Arc;

/// Output limit a model of unknown capacity is expected to accept. It holds
/// the JSON, but not long thinking before it.
const SMALL_OUTPUT_LIMIT: u32 = 4096;
/// Room for thinking plus the JSON. These requests do not stream, so a slow
/// model must still finish before the provider client's silence timeout.
const LARGE_OUTPUT_LIMIT: u32 = 8192;

const CUT_OFF_RETRY_PROMPT: &str = "The structured response exceeded its output budget. Return one concise, complete JSON object satisfying the original field types. Keep every required field and score; shorten summaries and details instead of repeating the contract. No tools, prose, or Markdown.";

/// The model answered, but its reply holds nothing the harness can use. A
/// failed request is a different error: it says nothing about the reply.
#[derive(Debug, thiserror::Error)]
pub(super) enum NoUsableReply {
    #[error("structured response cut off on every attempt (output limits {first_limit}, {retry_limit})")]
    CutOff { first_limit: u32, retry_limit: u32 },
    #[error("unreadable reply (finish reason {finish_reason:?}): {detail}")]
    Unreadable {
        finish_reason: FinishReason,
        detail: String,
    },
    /// Skeptic panel without a rejection: each model with no verdict, and why.
    #[error("{0}")]
    PanelIncomplete(String),
}

impl AgentRunner {
    /// Issue a tool-less, single-turn JSON-only request and decode the reply.
    ///
    /// Used by harness sub-roles that need structured output with no tool
    /// calls. A reply that cannot be used fails with [`NoUsableReply`].
    pub(super) async fn request_json_only<T>(
        &self,
        model: String,
        system_prompt: &str,
        user_prompt: String,
        temperature: f32,
        request_label: &str,
        parse_label: &str,
    ) -> Result<T>
    where
        T: for<'de> Deserialize<'de>,
    {
        let response = self
            .request_structured_response(model, system_prompt, user_prompt, temperature, request_label, parse_label)
            .await?;
        let finish_reason = response.finish_reason;
        parse_json_response(response.content.as_deref().unwrap_or_default()).map_err(|error| {
            let detail = format!("{error:#}");
            Error::new(NoUsableReply::Unreadable { finish_reason, detail }).context(parse_label.to_owned())
        })
    }

    /// Issue a tool-less, single-turn JSON-only request against the active
    /// provider, retrying a reply that hit its output limit once.
    ///
    /// Thinking counts against the output limit, and an effort level does not
    /// bound it: a low-effort reply can still think until the limit. So the
    /// first attempt gets the large limit unless the model might reject it,
    /// and the retry switches thinking off where the route can, or lowers it.
    async fn request_structured_response(
        &self,
        model: String,
        system_prompt: &str,
        user_prompt: String,
        temperature: f32,
        request_label: &str,
        parse_label: &str,
    ) -> Result<LLMResponse> {
        let provider = self.provider_client.as_ref();
        let overrides = provider.sampling_overrides(&model);
        // A custom route is not in the catalog, but its profile can pin a limit.
        let output_cap = overrides.max_tokens.or_else(|| {
            let cap = model_catalog_entry(provider.name(), &model)?.max_output_tokens()?;
            Some(u32::try_from(cap).unwrap_or(u32::MAX))
        });
        let (first_limit, retry_limit) = output_limits(output_cap, provider.supports_reasoning(&model));
        // Anthropic Messages (API 2026-10-21) rejects sampling on every
        // request, so drop it for routes that do rather than failing the call.
        let drops_sampling = overrides.drops_sampling_params(false, false);
        let mut request = LLMRequest {
            messages: Arc::new(vec![Message::user(user_prompt)]),
            system_prompt: Some(Arc::from(system_prompt)),
            tools: Some(Arc::new(Vec::<ToolDefinition>::new())),
            stream: false,
            temperature: (!drops_sampling).then_some(temperature),
            max_tokens: Some(first_limit),
            // `none` is the unset default and `persistent` is for long tasks:
            // both leave thinking to the provider.
            reasoning_effort: self.configured_reasoning_effort(&model).filter(|effort| {
                !matches!(
                    effort,
                    ReasoningEffortLevel::None | ReasoningEffortLevel::Unknown | ReasoningEffortLevel::Persistent
                )
            }),
            // The harness depends on machine-readable output. Prompt wording
            // alone does not enforce JSON mode at providers that support
            // structured responses.
            output_format: Some(serde_json::json!({ "type": "json_object" })),
            model,
            ..Default::default()
        };
        let response = self
            .generate_with_retry(request.clone())
            .await
            .with_context(|| request_label.to_owned())?;
        if response.finish_reason != FinishReason::Length {
            return Ok(response);
        }

        Arc::make_mut(&mut request.messages).push(Message::user(CUT_OFF_RETRY_PROMPT.into()));
        request.max_tokens = Some(retry_limit);
        if provider.can_disable_reasoning(&request.model) {
            request.reasoning_effort = Some(ReasoningEffortLevel::None);
        } else if provider.supports_reasoning_effort(&request.model) {
            request.reasoning_effort = Some(ReasoningEffortLevel::Low);
        }
        let response = self
            .generate_with_retry(request)
            .await
            .with_context(|| request_label.to_owned())?;
        if response.finish_reason != FinishReason::Length {
            return Ok(response);
        }
        Err(Error::new(NoUsableReply::CutOff { first_limit, retry_limit }).context(parse_label.to_owned()))
    }
}

/// Output limits of the first attempt and the retry. Neither passes the model's
/// known output cap, because a provider rejects an over-cap `max_tokens`
/// outright, and neither goes below the small limit.
pub(super) fn output_limits(output_cap: Option<u32>, reasons: bool) -> (u32, u32) {
    let large = output_cap.map_or(LARGE_OUTPUT_LIMIT, |cap| cap.clamp(SMALL_OUTPUT_LIMIT, LARGE_OUTPUT_LIMIT));
    let first = if reasons || output_cap.is_some() {
        large
    } else {
        SMALL_OUTPUT_LIMIT
    };
    (first, large)
}
