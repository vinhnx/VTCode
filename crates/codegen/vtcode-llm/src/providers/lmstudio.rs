//! LM Studio provider implementation
//!
//! Architecture inspired by [openai/codex] `codex-rs/lmstudio` (Apache-2.0).
//! Copyright 2025 OpenAI. See the repository `THIRD-PARTY-NOTICES` file for
//! full attribution.
//!
//! [openai/codex]: https://github.com/openai/codex

use super::OpenAIProvider;
use super::common::resolve_model;
use super::local_readiness::resolve_local_model;
use super::local_server::LocalProvider;
use crate::client::LLMClient;
use crate::error_display;
use crate::provider::{LLMError, LLMProvider, LLMRequest, LLMResponse, LLMStream, Message};
use crate::providers::common::override_base_url;
use anyhow::Result;
use async_trait::async_trait;
use serde::Deserialize;
use vtcode_config::TimeoutsConfig;
use vtcode_config::constants::{env_vars, models, urls};
use vtcode_config::core::{AnthropicConfig, ModelConfig, PromptCachingConfig};

pub mod client;

#[derive(Debug, Clone)]
pub(crate) struct LmStudioModelInfo {
    pub(crate) id: String,
    pub(crate) loaded: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct LmStudioModelsResponse {
    data: Vec<LmStudioModel>,
}

#[derive(Debug, Deserialize)]
struct LmStudioModel {
    id: String,
}

#[derive(Debug, Deserialize)]
struct LmStudioNativeModelsResponse {
    models: Vec<LmStudioNativeModel>,
}

#[derive(Debug, Deserialize)]
struct LmStudioNativeModel {
    key: String,
    #[serde(default, rename = "type")]
    model_type: Option<String>,
    #[serde(default)]
    loaded_instances: Vec<serde_json::Value>,
}

pub(crate) use client::LMSTUDIO_CONNECTION_ERROR;

/// Derives the server root URL by stripping the `/v1` suffix from the API base.
fn server_root_from_api_base(api_base: &str) -> String {
    let trimmed = api_base.trim_end_matches('/');
    trimmed.strip_suffix("/v1").unwrap_or(trimmed).to_string()
}

/// Fetches available models from the configured LM Studio endpoint.
pub async fn fetch_lmstudio_models(base_url: Option<String>) -> Result<Vec<String>, anyhow::Error> {
    fetch_lmstudio_models_with_auth(base_url, std::env::var("LMSTUDIO_API_KEY").ok()).await
}

/// Fetches model IDs with explicit endpoint credentials.
pub async fn fetch_lmstudio_models_with_auth(
    base_url: Option<String>,
    api_key: Option<String>,
) -> Result<Vec<String>, anyhow::Error> {
    Ok(fetch_lmstudio_model_info(base_url, api_key)
        .await?
        .into_iter()
        .map(|model| model.id)
        .collect())
}

/// Fetches model metadata, preferring the current native REST API and falling
/// back to the OpenAI-compatible model list for older LM Studio releases.
pub(crate) async fn fetch_lmstudio_model_info(
    base_url: Option<String>,
    api_key: Option<String>,
) -> Result<Vec<LmStudioModelInfo>, anyhow::Error> {
    let config = super::local_server::LocalServerConfig::new(LocalProvider::LmStudio, base_url, api_key);
    let client = vtcode_commons::http::create_client_with_timeout(std::time::Duration::from_secs(5));
    let root = server_root_from_api_base(config.base_url());
    let native_url = format!("{root}/api/v1/models");

    match config
        .authorize(client.get(&native_url).header("Content-Type", "application/json"))
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => {
            match vtcode_commons::http_body::read_json_limited::<LmStudioNativeModelsResponse>(
                response,
                vtcode_commons::http_body::API_BODY_LIMIT_BYTES,
            )
            .await
            {
                Ok(parsed) => {
                    return Ok(parsed
                        .models
                        .into_iter()
                        .filter(|model| model.model_type.as_deref().is_none_or(|kind| kind == "llm"))
                        .map(|model| LmStudioModelInfo {
                            id: model.key,
                            loaded: Some(!model.loaded_instances.is_empty()),
                        })
                        .collect());
                }
                Err(error) => {
                    tracing::debug!("Failed to parse LM Studio native model list: {error}");
                }
            }
        }
        // 401/403 on the native probe fall through to the compat endpoint:
        // older servers without /api/v1 may reject the native path while
        // answering /v1/models with the same key.
        Ok(response)
            if !matches!(
                response.status(),
                reqwest::StatusCode::NOT_FOUND
                    | reqwest::StatusCode::METHOD_NOT_ALLOWED
                    | reqwest::StatusCode::UNAUTHORIZED
                    | reqwest::StatusCode::FORBIDDEN
            ) =>
        {
            return Err(anyhow::anyhow!("Failed to fetch LM Studio models: HTTP {}", response.status()));
        }
        Ok(_) => {}
        Err(error) => {
            tracing::debug!("Failed to connect to LM Studio server: {error:?}");
            return Err(anyhow::anyhow!(LMSTUDIO_CONNECTION_ERROR));
        }
    }

    let models_url = format!("{}/models", config.base_url().trim_end_matches('/'));
    let response = config
        .authorize(client.get(&models_url).header("Content-Type", "application/json"))
        .send()
        .await
        .map_err(|error| {
            tracing::debug!("Failed to connect to LM Studio server: {error:?}");
            anyhow::anyhow!(LMSTUDIO_CONNECTION_ERROR)
        })?;
    if !response.status().is_success() {
        return Err(anyhow::anyhow!("Failed to fetch LM Studio models: HTTP {}", response.status()));
    }
    let parsed: LmStudioModelsResponse =
        vtcode_commons::http_body::read_json_limited(response, vtcode_commons::http_body::API_BODY_LIMIT_BYTES)
            .await
            .map_err(|error| anyhow::anyhow!("Failed to parse LM Studio models response: {error}"))?;
    Ok(parsed
        .data
        .into_iter()
        .map(|model| LmStudioModelInfo { id: model.id, loaded: None })
        .collect())
}

pub struct LmStudioProvider {
    /// Concrete OpenAI-compatible inner provider (see `LlamaCppProvider` for
    /// why this is stored concretely: static dispatch for delegated calls,
    /// one `Box<dyn LLMProvider>` layer instead of two).
    inner: OpenAIProvider,
    model_id: String,
    base_url: String,
    api_key: Option<String>,
}

impl LmStudioProvider {
    fn resolve_base_url(base_url: Option<String>) -> String {
        override_base_url(urls::LMSTUDIO_API_BASE, base_url, Some(env_vars::LMSTUDIO_BASE_URL))
    }

    fn build_inner(
        api_key: Option<String>,
        model: Option<String>,
        base_url: Option<String>,
        prompt_cache: Option<PromptCachingConfig>,
        timeouts: Option<TimeoutsConfig>,
        anthropic: Option<AnthropicConfig>,
        model_behavior: Option<ModelConfig>,
    ) -> (OpenAIProvider, String) {
        let resolved_model = resolve_model(model, models::lmstudio::DEFAULT_MODEL);
        let resolved_base = Self::resolve_base_url(base_url);
        let inner = OpenAIProvider::from_config(
            api_key,
            Some(resolved_model.clone()),
            Some(resolved_base),
            prompt_cache,
            timeouts,
            anthropic,
            None,
            model_behavior,
        );
        (inner, resolved_model)
    }

    pub fn new(api_key: String) -> Self {
        Self::with_model(api_key, models::lmstudio::DEFAULT_MODEL.to_string())
    }

    fn with_model(api_key: String, model: String) -> Self {
        Self::with_model_internal(Some(api_key), Some(model), None, None, None)
    }

    pub fn new_with_client(
        model: String,
        http_client: reqwest::Client,
        base_url: String,
        timeouts: TimeoutsConfig,
    ) -> Self {
        let inner = OpenAIProvider::new_with_client(
            "lm-studio".to_string(), // Dummy API key
            model.clone(),
            http_client,
            base_url.clone(),
            timeouts,
        );
        Self {
            inner,
            model_id: model,
            base_url,
            api_key: Some("lm-studio".to_string()),
        }
    }

    pub fn from_config(
        api_key: Option<String>,
        model: Option<String>,
        base_url: Option<String>,
        prompt_cache: Option<PromptCachingConfig>,
        timeouts: Option<TimeoutsConfig>,
        anthropic: Option<AnthropicConfig>,
        model_behavior: Option<ModelConfig>,
    ) -> Self {
        let resolved_base = Self::resolve_base_url(base_url.clone());
        let normalized_key = Self::normalize_api_key(api_key.clone());
        let (inner, model_id) =
            Self::build_inner(api_key, model, base_url, prompt_cache, timeouts, anthropic, model_behavior);
        Self {
            inner,
            model_id,
            base_url: resolved_base,
            api_key: normalized_key,
        }
    }

    fn with_model_internal(
        api_key: Option<String>,
        model: Option<String>,
        base_url: Option<String>,
        prompt_cache: Option<PromptCachingConfig>,
        model_behavior: Option<ModelConfig>,
    ) -> Self {
        let resolved_base = Self::resolve_base_url(base_url.clone());
        let normalized_key = Self::normalize_api_key(api_key.clone());
        let (inner, model_id) = Self::build_inner(api_key, model, base_url, prompt_cache, None, None, model_behavior);
        Self {
            inner,
            model_id,
            base_url: resolved_base,
            api_key: normalized_key,
        }
    }

    fn normalize_api_key(api_key: Option<String>) -> Option<String> {
        api_key.and_then(|value| {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
    }

    /// Verify the LM Studio server is up and the requested model is loaded
    /// before generating. Returns the (possibly substituted) model id or a
    /// structured error with a recovery command (`lms load <model>` /
    /// `/local start lmstudio`).
    async fn ensure_ready(&self, requested: &str) -> Result<String, LLMError> {
        let config = super::local_server::LocalServerConfig::new(
            LocalProvider::LmStudio,
            Some(self.base_url.clone()),
            self.api_key.clone(),
        );
        match resolve_local_model(&config, requested).await {
            Ok(model) => Ok(model),
            Err(err) => Err(err.to_llm_error("LM Studio")),
        }
    }
}

#[async_trait]
impl LLMProvider for LmStudioProvider {
    fn name(&self) -> &str {
        "lmstudio"
    }

    fn supports_streaming(&self) -> bool {
        self.inner.supports_streaming()
    }

    fn supports_non_streaming(&self, model: &str) -> bool {
        // Delegated (fail-safe): the stream-timeout fallback keys on this.
        self.inner.supports_non_streaming(model)
    }

    fn supports_reasoning(&self, model: &str) -> bool {
        let requested = if model.trim().is_empty() { &self.model_id } else { model };
        models::lmstudio::REASONING_MODELS.contains(&requested) || self.inner.supports_reasoning(requested)
    }

    fn supports_reasoning_effort(&self, model: &str) -> bool {
        self.inner.supports_reasoning_effort(model)
    }

    fn supports_tools(&self, model: &str) -> bool {
        self.inner.supports_tools(model)
    }

    fn supports_parallel_tool_config(&self, model: &str) -> bool {
        self.inner.supports_parallel_tool_config(model)
    }

    async fn generate(&self, mut request: LLMRequest) -> Result<LLMResponse, LLMError> {
        let resolved = self.ensure_ready(&request.model).await?;
        if !resolved.is_empty() {
            request.model = resolved;
        }
        self.inner.generate(request).await
    }

    async fn stream(&self, mut request: LLMRequest) -> Result<LLMStream, LLMError> {
        let resolved = self.ensure_ready(&request.model).await?;
        if !resolved.is_empty() {
            request.model = resolved;
        }
        self.inner.stream(request).await
    }

    fn supported_models(&self) -> Vec<String> {
        // Hardcoded models prevent expensive network calls. Future enhancements:
        // 1. Lazy initialization to fetch models at startup
        // 2. Dynamic fetching with proper caching to avoid repeated network calls
        models::lmstudio::SUPPORTED_MODELS
            .iter()
            .map(|model| model.to_string())
            .collect()
    }

    fn validate_request(&self, request: &LLMRequest) -> Result<(), LLMError> {
        if request.messages.is_empty() {
            let formatted_error = error_display::format_llm_error("LM Studio", "Messages cannot be empty");
            return Err(LLMError::InvalidRequest { message: formatted_error, metadata: None });
        }

        // Validate messages against provider's requirements
        for message in request.messages.iter() {
            if let Err(err) = message.validate_for_provider("openai") {
                let formatted = error_display::format_llm_error("LM Studio", &err);
                return Err(LLMError::InvalidRequest { message: formatted, metadata: None });
            }
        }

        Ok(())
    }
}

#[async_trait]
impl LLMClient for LmStudioProvider {
    async fn generate(&mut self, prompt: &str) -> Result<LLMResponse, LLMError> {
        LLMProvider::generate(
            self,
            LLMRequest {
                messages: std::sync::Arc::new(vec![Message::user(prompt.to_string())]),
                model: self.model_id.clone(),
                ..Default::default()
            },
        )
        .await
    }

    fn model_id(&self) -> &str {
        &self.model_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, ResponseTemplate};

    #[tokio::test]
    async fn native_model_list_uses_v1_shape_and_auth() {
        let Some(server) = crate::providers::test_support::start_mock_server_or_skip().await else {
            return;
        };
        Mock::given(method("GET"))
            .and(path("/api/v1/models"))
            .and(header("Authorization", "Bearer lm-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "models": [
                    {"key": "qwen4", "type": "llm", "loaded_instances": [{"id": "qwen4"}]},
                    {"key": "embedding-model", "type": "embedding", "loaded_instances": []}
                ]
            })))
            .expect(1)
            .mount(&server)
            .await;

        let models = fetch_lmstudio_model_info(Some(format!("{}/v1", server.uri())), Some("lm-token".to_string()))
            .await
            .expect("native models");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "qwen4");
        assert_eq!(models[0].loaded, Some(true));
    }

    #[tokio::test]
    async fn model_list_falls_back_to_openai_compatible_endpoint() {
        let Some(server) = crate::providers::test_support::start_mock_server_or_skip().await else {
            return;
        };
        Mock::given(method("GET"))
            .and(path("/api/v1/models"))
            .respond_with(ResponseTemplate::new(404))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .and(header("Authorization", "Bearer lm-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [{"id": "legacy-model"}]
            })))
            .expect(1)
            .mount(&server)
            .await;

        let models = fetch_lmstudio_model_info(Some(format!("{}/v1", server.uri())), Some("lm-token".to_string()))
            .await
            .expect("fallback models");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "legacy-model");
        assert_eq!(models[0].loaded, None);
    }
}
