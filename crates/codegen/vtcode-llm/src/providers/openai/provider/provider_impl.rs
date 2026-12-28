use super::super::errors::format_openai_error;
use super::super::headers;
use super::OpenAIProvider;
use crate::client::LLMClient;
use crate::error_display;
use crate::provider::{self, LLMNormalizedStream};
use crate::providers::error_handling::{is_rate_limit_error, parse_api_error};
use crate::types as llm_types;
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::Value;
use vtcode_commons::provider::Provider;
use vtcode_config::constants::models;

#[async_trait]
impl provider::LLMProvider for OpenAIProvider {
    fn supports_decisions(&self) -> bool {
        self.decisions_eligible()
    }

    async fn decide_choice(
        &self,
        request: provider::ChoiceDecisionRequest,
    ) -> Result<provider::ChoiceDecisionResponse, provider::LLMError> {
        self.decide_choice_request(request).await
    }
    fn name(&self) -> &str {
        self.provider_key_override.as_deref().unwrap_or("openai")
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn supports_non_streaming(&self, model: &str) -> bool {
        let requested = if model.trim().is_empty() {
            self.model.as_ref()
        } else {
            model
        };

        !Self::requires_streaming_responses(requested)
    }

    fn supports_structured_output(&self, model: &str) -> bool {
        let requested = if model.trim().is_empty() {
            self.model.as_ref()
        } else {
            model
        };

        // OpenAI routes accept strict json_schema on Responses-backed models,
        // including compatible endpoints reached through a base-URL override.
        models::openai::RESPONSES_API_MODELS.contains(&requested)
    }

    fn effective_context_size(&self, model: &str) -> usize {
        if let Some(context_window) = self.context_window_override {
            return context_window;
        }

        let requested = if model.trim().is_empty() {
            self.model.as_ref()
        } else {
            model
        };

        vtcode_config::models::model_catalog_entry(self.name(), requested)
            .map(|entry| entry.context_window)
            .filter(|context_window| *context_window > 0)
            .unwrap_or(128_000)
    }

    fn supports_reasoning(&self, model: &str) -> bool {
        let requested = if model.trim().is_empty() {
            self.model.as_ref()
        } else {
            model
        };

        // Codex-inspired robustness: Setting model_supports_reasoning to false
        // does NOT disable it for known reasoning models.
        models::openai::REASONING_MODELS.contains(&requested)
            || self
                .model_behavior
                .as_ref()
                .and_then(|b| b.model_supports_reasoning)
                .unwrap_or(false)
    }

    fn supports_reasoning_effort(&self, model: &str) -> bool {
        let requested = if model.trim().is_empty() {
            self.model.as_ref()
        } else {
            model
        };

        // Same robustness logic for reasoning effort
        models::openai::REASONING_MODELS.iter().any(|candidate| *candidate == requested)
            || self
                .model_behavior
                .as_ref()
                .and_then(|b| b.model_supports_reasoning_effort)
                .unwrap_or(false)
    }

    fn supports_tools(&self, model: &str) -> bool {
        let requested = if model.trim().is_empty() {
            self.model.as_ref()
        } else {
            model
        };

        !models::openai::TOOL_UNAVAILABLE_MODELS.contains(&requested)
    }

    fn supports_parallel_tool_config(&self, _model: &str) -> bool {
        // `parallel_tool_calls` is API-native on Chat Completions and
        // Responses (builders forward it when set and disable it for
        // custom tools). `parallel_tool_config` is Anthropic-only and never
        // sent, so this changes guidance only. Without it the prompt
        // strips the batch-independent-calls line and models default to
        // serial rounds, re-paying full history each time.
        true
    }

    fn requested_prompt_cache_ttl(&self, model: &str) -> Option<vtcode_config::core::prompt_cache::PromptCacheTtl> {
        (self.prompt_cache_hints_enabled
            && !matches!(self.responses_api_state(model), super::super::types::ResponsesApiState::Disabled)
            && ((self.is_native_openai_api() && super::super::request_builder::supports_prompt_cache_options(model))
                || self.prompt_cache_options_models.iter().any(|configured| configured == model)))
        .then(|| {
            vtcode_config::core::prompt_cache::resolved_openai_prompt_cache_ttl(
                self.prompt_cache_settings.prompt_cache_ttl,
                model,
            )
        })
    }

    fn supports_responses_compaction(&self, model: &str) -> bool {
        let requested = if model.trim().is_empty() {
            self.model.as_ref()
        } else {
            model
        };
        !matches!(self.responses_api_state(requested), super::super::types::ResponsesApiState::Disabled)
    }

    fn supports_native_allowed_tools(&self, model: &str) -> bool {
        self.supports_responses_allowed_tools(model)
    }

    fn supports_manual_openai_compaction(&self, model: &str) -> bool {
        let requested = if model.trim().is_empty() {
            self.model.as_ref()
        } else {
            model
        };
        self.supports_manual_openai_compaction_for_model(requested)
    }

    fn manual_openai_compaction_unavailable_message(&self, model: &str) -> String {
        self.manual_openai_compaction_unavailable_message_for_model(model)
    }

    fn persistent_deadline(&self) -> Option<provider::PersistentDeadline> {
        self.persistent_deadline
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    async fn stream(&self, request: provider::LLMRequest) -> Result<provider::LLMStream, provider::LLMError> {
        let tracker = self.cache_comparison_tracker(&request);
        let deadline_slot = self.persistent_deadline.clone();
        let stream = self.stream_request(request).await?;
        // Pass-through tap: recording must not alter the stream's item or
        // error sequence for callers.
        Ok(Box::pin(stream.inspect(move |item| {
            if let Ok(provider::LLMStreamEvent::Completed { response }) = item {
                if let Some(deadline) = response
                    .reasoning_details
                    .as_deref()
                    .and_then(provider::PersistentDeadline::from_reasoning_details)
                {
                    *deadline_slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(deadline);
                }
                if let Some(tracker) = &tracker {
                    tracker.record_completion(response);
                }
            }
        })))
    }

    async fn stream_normalized(
        &self,
        request: provider::LLMRequest,
    ) -> Result<LLMNormalizedStream, provider::LLMError> {
        let tracker = self.cache_comparison_tracker(&request);
        let deadline_slot = self.persistent_deadline.clone();
        let stream = self.stream_normalized_request(request).await?;
        Ok(Box::pin(stream.inspect(move |item| {
            if let Ok(provider::NormalizedStreamEvent::Done { response }) = item {
                if let Some(deadline) = response
                    .reasoning_details
                    .as_deref()
                    .and_then(provider::PersistentDeadline::from_reasoning_details)
                {
                    *deadline_slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(deadline);
                }
                if let Some(tracker) = &tracker {
                    tracker.record_completion(response);
                }
            }
        })))
    }

    async fn generate(&self, request: provider::LLMRequest) -> Result<provider::LLMResponse, provider::LLMError> {
        let tracker = self.cache_comparison_tracker(&request);
        let response = self.generate_request(request).await?;
        if let Some(tracker) = tracker {
            tracker.record_completion(&response);
        }
        Ok(response)
    }

    fn supports_computer_use(&self) -> bool {
        vtcode_computer_use::gate::native_route_supported(Provider::OpenAI, super::super::computer_use::PROTOCOL)
    }

    async fn generate_native(
        &self,
        request: provider::LLMRequest,
        history: &[provider::NativeExchange],
    ) -> Result<provider::NativeResponse, provider::LLMError> {
        // No WebSocket, harmony, chat fallback, flex retry, or model fallback:
        // native turns run Responses HTTP on any model that declares this route, and any
        // failure surfaces for the run loop to decide on. Rate limits keep
        // their retryable error shape.
        let mut request = request;
        crate::providers::common::ensure_model(&mut request, &self.model);
        let model = request.model.clone();
        if !vtcode_computer_use::gate::native_route_supported(Provider::OpenAI, super::super::computer_use::PROTOCOL) {
            return Err(provider::LLMError::Provider {
                message: "Computer use is unavailable on this provider route".to_string(),
                metadata: None,
            });
        }
        let mut openai_request = self.convert_to_openai_responses_format(&request)?;
        super::super::native::declare(&mut openai_request);
        super::super::native::replay(&mut openai_request, history)?;
        let url = &self.responses_url[..];
        let client_request_id = Self::new_client_request_id();
        let response = self
            .send_authorized(|auth| {
                headers::apply_turn_metadata(
                    headers::apply_client_request_id(
                        headers::apply_responses_beta(self.authorize_with_api_key(self.http_client.post(url), auth)),
                        &client_request_id,
                    ),
                    request.metadata.as_ref(),
                )
                .json(&openai_request)
            })
            .await?;
        if !response.status().is_success() {
            let status = response.status();
            let headers = response.headers().clone();
            let error_text = crate::providers::common::read_provider_error_body(response).await;
            if is_rate_limit_error(status.as_u16(), &error_text) {
                return Err(parse_api_error("OpenAI", status, &headers, &error_text));
            }
            let formatted_error = error_display::format_llm_error(
                "OpenAI",
                &format_openai_error(status, &error_text, &headers, "Responses API error", Some(&client_request_id)),
            );
            return Err(provider::LLMError::Provider { message: formatted_error, metadata: None });
        }
        let openai_response: Value = crate::providers::common::parse_json_response_typed(response, "OpenAI").await?;
        super::super::native::parse_response_native(openai_response, model)
    }

    async fn stream_native(&self, request: provider::LLMRequest) -> Result<provider::NativeStream, provider::LLMError> {
        // Same discipline as `generate_native`: no WebSocket, harmony, chat
        // fallback, flex retry, or model fallback. Native turns run
        // Responses SSE on any model that declares this route, and any failure surfaces
        // for the run loop to decide on.
        let mut request = request;
        crate::providers::common::ensure_model(&mut request, &self.model);
        let model = request.model.clone();
        if !vtcode_computer_use::gate::native_route_supported(Provider::OpenAI, super::super::computer_use::PROTOCOL) {
            return Err(provider::LLMError::Provider {
                message: "Computer use is unavailable on this provider route".to_string(),
                metadata: None,
            });
        }
        let mut openai_request = self.convert_to_openai_responses_format(&request)?;
        super::super::native::declare(&mut openai_request);
        openai_request["stream"] = Value::Bool(true);
        let url = &self.responses_url[..];
        let client_request_id = Self::new_client_request_id();
        let response = self
            .send_authorized(|auth| {
                headers::apply_turn_metadata(
                    headers::apply_client_request_id(
                        headers::apply_responses_beta(self.authorize_with_api_key(self.http_client.post(url), auth)),
                        &client_request_id,
                    ),
                    request.metadata.as_ref(),
                )
                .json(&openai_request)
            })
            .await?;
        if !response.status().is_success() {
            let status = response.status();
            let headers = response.headers().clone();
            let error_text = crate::providers::common::read_provider_error_body(response).await;
            if is_rate_limit_error(status.as_u16(), &error_text) {
                return Err(parse_api_error("OpenAI", status, &headers, &error_text));
            }
            let formatted_error = error_display::format_llm_error(
                "OpenAI",
                &format_openai_error(status, &error_text, &headers, "Responses API error", Some(&client_request_id)),
            );
            return Err(provider::LLMError::Provider { message: formatted_error, metadata: None });
        }
        Ok(super::super::native_stream::create_native_stream(response, model))
    }

    async fn generate_auxiliary(
        &self,
        mut request: provider::LLMRequest,
    ) -> Result<provider::LLMResponse, provider::LLMError> {
        // Auxiliary output is not replayed into this request's conversation.
        // Avoid writing its disposable suffix while retaining stable instructions.
        if self.prompt_cache_settings.auxiliary_explicit_cache {
            request
                .prompt_cache_profile
                .get_or_insert(provider::PromptCacheProfile::StablePrefix);
        }
        let started = std::time::Instant::now();
        let requested_cache_profile = request.prompt_cache_profile;
        let response = self.generate_request_with_websocket(request, false).await?;
        if self.is_native_openai_api()
            && let Some(usage) = response.usage.as_ref()
        {
            tracing::debug!(
                target: "vtcode::llm::prompt_cache",
                kind = "prompt_cache_metrics",
                scope = "auxiliary",
                provider = "openai",
                model = %response.model,
                requested_cache_profile = ?requested_cache_profile,
                input_tokens = usage.prompt_tokens,
                cache_read_tokens_reported = usage.cache_read_tokens.or(usage.cached_prompt_tokens),
                cache_write_tokens_reported = usage.cache_creation_tokens,
                output_tokens_reported = usage.reported_output_tokens(),
                elapsed_ms = started.elapsed().as_millis(),
                "OpenAI auxiliary cache usage"
            );
        }
        Ok(response)
    }

    async fn compact_history(
        &self,
        model: &str,
        history: &[provider::Message],
    ) -> Result<Vec<provider::Message>, provider::LLMError> {
        if !self.supports_manual_openai_compaction(model) {
            return Err(provider::LLMError::Provider {
                message: "OpenAI Responses compaction is not supported for this endpoint/model".to_string(),
                metadata: None,
            });
        }

        self.compact_history_request(model, history).await
    }

    async fn compact_history_with_options(
        &self,
        model: &str,
        history: &[provider::Message],
        options: &provider::ResponsesCompactionOptions,
    ) -> Result<Vec<provider::Message>, provider::LLMError> {
        let requested = if model.trim().is_empty() {
            self.model.as_ref()
        } else {
            model
        };
        if !self.supports_manual_openai_compaction_for_model(requested) {
            return Err(provider::LLMError::Provider {
                message: self.manual_openai_compaction_unavailable_message_for_model(requested),
                metadata: None,
            });
        }

        self.compact_history_request_with_options(requested, history, options).await
    }

    fn supported_models(&self) -> Vec<String> {
        if let Some(models) = &self.supported_models_override {
            return models.clone();
        }
        if self.provider_key_override.is_some() {
            return vec![self.model.to_string()];
        }
        models::openai::SUPPORTED_MODELS.iter().map(|s| s.to_string()).collect()
    }

    fn validate_request(&self, request: &provider::LLMRequest) -> Result<(), provider::LLMError> {
        let supported_models = (!self.is_native_openai_api()).then(|| self.supported_models());

        let display_name = self.provider_display_override.as_deref().unwrap_or("OpenAI");
        let key = self.provider_key_override.as_deref().unwrap_or("openai");
        super::super::super::common::validate_request_common(request, display_name, key, supported_models.as_deref())
    }
}

#[async_trait]
impl LLMClient for OpenAIProvider {
    async fn generate(&mut self, prompt: &str) -> Result<llm_types::LLMResponse, provider::LLMError> {
        let request = super::super::super::common::make_default_request(prompt, &self.model);
        let request_model = request.model.to_string();
        let response = provider::LLMProvider::generate(self, request).await?;

        Ok(llm_types::LLMResponse {
            content: Some(response.content.unwrap_or_default()),
            model: request_model,
            usage: response.usage.map(super::super::super::common::convert_usage_to_llm_types),
            reasoning: response.reasoning,
            reasoning_details: response.reasoning_details,
            request_id: response.request_id,
            organization_id: response.organization_id,
            finish_reason: response.finish_reason,
            tool_calls: response.tool_calls,
            tool_references: response.tool_references,
            compaction: None,
        })
    }

    fn model_id(&self) -> &str {
        &self.model
    }
}
