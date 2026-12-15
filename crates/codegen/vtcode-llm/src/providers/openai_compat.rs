//! Shared shell for OpenAI-compatible chat-completions providers.
//!
//! Most third-party providers in this crate speak the OpenAI chat-completions
//! dialect and differ only in a handful of quirk axes: authentication style,
//! system-prompt placement, the max-tokens key, sampling suppression under
//! reasoning, stream options, reasoning encoding, and validation strategy.
//!
//! [`OpenAiCompatSpec`] encodes those axes as associated consts and default
//! methods, [`OpenAiCompatCore`] implements the request/response shell once,
//! and [`impl_openai_compat_provider!`] generates the public provider newtype
//! (preserving its type name and the 7-argument `from_config` constructor the
//! registration layer depends on).

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

use reqwest::{Client as HttpClient, RequestBuilder};
use serde_json::{Map, Value};
use vtcode_config::core::{ModelConfig, PromptCachingConfig};

use crate::provider::{LLMError, LLMRequest, LLMResponse, LLMStream, ToolDefinition};

use super::common::{
    chat_completions_url, ensure_model, extract_prompt_cache_settings_default, float_to_json_number, override_base_url,
    parse_json_response, parse_response_openai_format, resolve_env_api_key, resolve_model, send_chat_completions,
    serialize_messages_openai_format, serialize_tools_openai_format, spawn_openai_compatible_stream,
    validate_request_common, validate_supported_models,
};
use super::error_handling::handle_openai_http_error;
use super::shared::OpenAiDeltaOrder;

/// Extractor pulling reasoning text out of a chat-completions response
/// (`message`, `choice`) pair.
pub(crate) type ReasoningExtractor = fn(&Value, &Value) -> Option<String>;

/// Where the request's system prompt lands in the wire payload.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SystemPromptPlacement {
    /// The system prompt is not sent (history serialization handles it).
    Omitted,
    /// Inserted as a `{"role": "system"}` message at index 0.
    FirstMessage,
    /// Sent as a top-level `"system"` string field.
    TopLevelField,
}

/// Static per-provider description of an OpenAI-compatible wire dialect.
pub(crate) trait OpenAiCompatSpec: Sized + Send + Sync + 'static {
    /// Human-readable provider name used in error messages.
    const NAME: &'static str;
    /// Provider key used for message/tool-choice serialization and validation.
    const KEY: &'static str;
    /// Environment variable named in authentication error hints.
    const API_KEY_ENV: &'static str;
    /// Model used when none is configured.
    const DEFAULT_MODEL: &'static str;
    /// Default API base URL.
    const DEFAULT_BASE_URL: &'static str;
    /// Environment variable that may override the base URL.
    const BASE_URL_ENV: Option<&'static str>;
    /// Models advertised through `supported_models()`.
    const LISTED_MODELS: &'static [&'static str];
    /// When `Some`, requests are validated against this allowlist; when
    /// `None`, only request shape is validated.
    const VALIDATION_ALLOWLIST: Option<&'static [&'static str]>;

    /// JSON key carrying the max-tokens budget.
    const MAX_TOKENS_KEY: &'static str = "max_tokens";
    /// System prompt placement in the payload.
    const SYSTEM_PROMPT: SystemPromptPlacement = SystemPromptPlacement::FirstMessage;
    /// Whether `top_p` is forwarded when present.
    const INCLUDE_TOP_P: bool = true;
    /// Whether `temperature`/`top_p` are dropped while reasoning is enabled.
    const SUPPRESS_SAMPLING_WHEN_REASONING: bool = true;
    /// Whether streaming requests include `stream_options.include_usage`.
    const STREAM_OPTIONS_INCLUDE_USAGE: bool = false;
    /// Whether a `user_id` metadata entry is forwarded.
    const INCLUDE_USER_ID: bool = false;
    /// Whether `generate` validates the request before dispatch (`stream`
    /// always validates).
    const VALIDATE_ON_GENERATE: bool = false;
    /// Delta fields scanned for streamed reasoning text.
    const STREAM_REASONING_FIELDS: &'static [&'static str] = &["reasoning_content"];
    /// Ordering of reasoning vs. content deltas in the stream.
    const DELTA_ORDER: OpenAiDeltaOrder = OpenAiDeltaOrder::ReasoningFirst;
    /// Extractor for reasoning text on non-streaming responses.
    const RESPONSE_REASONING_EXTRACTOR: Option<ReasoningExtractor> = None;

    /// Resolves the API key from configuration, falling back to the provider's
    /// declared [`API_KEY_ENV`](Self::API_KEY_ENV) when no key was configured.
    ///
    /// Providers that also accept an alternate variable (Meta's `MODEL_API_KEY`,
    /// Qwen's `DASHSCOPE_API_KEY`) override this with `resolve_env_api_key` and
    /// list both variables.
    fn resolve_api_key(api_key: Option<String>) -> String {
        resolve_env_api_key(api_key, &[Self::API_KEY_ENV])
    }

    /// Resolves the effective base URL from configuration. Receives the
    /// resolved API key for providers whose endpoint depends on it.
    fn resolve_base_url(_api_key: &str, base_url: Option<String>) -> String {
        override_base_url(Self::DEFAULT_BASE_URL, base_url, Self::BASE_URL_ENV)
    }

    /// Normalizes a model identifier before it is stored or sent.
    fn normalize_model(model: String) -> String {
        model
    }

    /// Whether prompt-cache metrics should be surfaced for this provider.
    fn prompt_cache_enabled(prompt_cache: Option<&PromptCachingConfig>) -> bool {
        extract_prompt_cache_settings_default(prompt_cache.cloned(), Self::KEY).0
    }

    /// Whether non-streaming responses report cache metrics.
    fn response_cache_metrics(_core: &OpenAiCompatCore<Self>) -> bool {
        false
    }

    /// Whether streamed responses report cache metrics.
    fn stream_cache_metrics(_core: &OpenAiCompatCore<Self>) -> bool {
        false
    }

    /// Whether the request has reasoning enabled (drives sampling
    /// suppression when [`OpenAiCompatSpec::SUPPRESS_SAMPLING_WHEN_REASONING`] is set).
    fn reasoning_enabled(_core: &OpenAiCompatCore<Self>, request: &LLMRequest) -> bool {
        request
            .reasoning_effort
            .is_some_and(|effort| effort != vtcode_config::types::ReasoningEffortLevel::None)
    }

    /// Encodes a float payload parameter, allowing providers to keep their
    /// historical error messages.
    fn float_number(value: f32) -> Result<serde_json::Number, LLMError> {
        float_to_json_number(value)
    }

    /// Inserts the provider's `tool_choice` encoding.
    fn insert_tool_choice(_core: &OpenAiCompatCore<Self>, request: &LLMRequest, payload: &mut Map<String, Value>) {
        if let Some(choice) = &request.tool_choice {
            payload.insert("tool_choice".to_owned(), choice.to_provider_format(Self::KEY));
        }
    }

    /// Inserts the provider's reasoning/thinking encoding. No-op by default.
    fn insert_reasoning(
        _core: &OpenAiCompatCore<Self>,
        _request: &LLMRequest,
        _payload: &mut Map<String, Value>,
    ) -> Result<(), LLMError> {
        Ok(())
    }

    /// Final hook for provider-specific payload fields.
    fn finish_payload(
        _core: &OpenAiCompatCore<Self>,
        _request: &LLMRequest,
        _payload: &mut Map<String, Value>,
    ) -> Result<(), LLMError> {
        Ok(())
    }

    /// Applies authentication to the outgoing request.
    fn apply_auth(core: &OpenAiCompatCore<Self>, builder: RequestBuilder) -> RequestBuilder {
        builder.bearer_auth(&core.api_key)
    }

    /// Optional HTTP header name for session/cache affinity (e.g. xAI `x-grok-conv-id`).
    /// When set, dispatch attaches the header with the lineage from `prompt_cache_key`.
    fn session_affinity_header() -> Option<&'static str> {
        None
    }

    /// Environment variable named in HTTP auth error hints.
    fn api_key_env(_core: &OpenAiCompatCore<Self>) -> &'static str {
        Self::API_KEY_ENV
    }

    /// Models advertised through `supported_models()`; instance-dependent
    /// providers override this instead of [`LISTED_MODELS`](Self::LISTED_MODELS).
    fn listed_models(_core: &OpenAiCompatCore<Self>) -> &'static [&'static str] {
        Self::LISTED_MODELS
    }

    /// Validates a request before dispatch.
    fn validate(_core: &OpenAiCompatCore<Self>, request: &LLMRequest) -> Result<(), LLMError> {
        match Self::VALIDATION_ALLOWLIST {
            Some(models) => validate_supported_models(request, Self::NAME, Self::KEY, models),
            None => validate_request_common(request, Self::NAME, Self::KEY, None),
        }
    }
}

/// Shared state and behavior for an OpenAI-compatible provider instance.
pub(crate) struct OpenAiCompatCore<S: OpenAiCompatSpec> {
    pub(crate) api_key: String,
    pub(crate) http_client: HttpClient,
    pub(crate) base_url: String,
    pub(crate) model: String,
    pub(crate) prompt_cache_enabled: bool,
    pub(crate) model_behavior: Option<ModelConfig>,
    spec: PhantomData<S>,
    /// Memoizes the serialized `tools` wire payload per stable tool catalog.
    ///
    /// The `tools` array in `convert_request` depends only on the tool
    /// definitions and the provider spec `S` (both fixed for the lifetime of
    /// this core). Re-serializing a large catalog every turn is wasted work,
    /// so we key the cached `Value` array by the `Arc` identity of the catalog.
    /// The `Arc` itself is retained in the entry, guaranteeing the pointer key
    /// stays valid while cached.
    tools_cache: Mutex<ToolsCache>,
}

/// A serialized tool catalog together with the `Arc` it was serialized from.
///
/// Retaining the `Arc` keeps the allocation alive, so the raw-address key
/// cannot be recycled for an unrelated catalog while the entry is live.
struct ToolsCacheEntry {
    key: usize,
    catalog: Arc<Vec<ToolDefinition>>,
    serialized: Arc<Vec<Value>>,
}

/// Maps a stable tool catalog (by `Arc` identity) to its serialized wire
/// payload.
///
/// A tool catalog is fixed for the lifetime of a core, so consecutive requests
/// almost always ask for the same catalog. A single-entry fast path answers
/// that common case with a pointer compare instead of hashing and probing the
/// map (the same trick rustc uses for its repeated parent-span lookups). The
/// map stays as the fallback for the uncommon case of multiple catalogs on one
/// core.
/// A cached catalog paired with its serialized wire payload.
type CachedTools = (Arc<Vec<ToolDefinition>>, Arc<Vec<Value>>);

#[derive(Default)]
struct ToolsCache {
    last: Option<ToolsCacheEntry>,
    map: HashMap<usize, CachedTools>,
}

impl ToolsCache {
    /// Look up the serialized payload for `tools`, if this catalog was seen.
    fn get(&self, tools: &Arc<Vec<ToolDefinition>>) -> Option<Arc<Vec<Value>>> {
        // Strict provenance: `.addr()` inspects the address without exposing
        // provenance. The key is never cast back to a pointer; identity is
        // re-validated with `Arc::ptr_eq`.
        let key = Arc::as_ptr(tools).addr();

        if let Some(entry) = &self.last
            && entry.key == key
            && Arc::ptr_eq(&entry.catalog, tools)
        {
            return Some(Arc::clone(&entry.serialized));
        }

        let (catalog, serialized) = self.map.get(&key)?;
        if Arc::ptr_eq(catalog, tools) {
            Some(Arc::clone(serialized))
        } else {
            None
        }
    }

    /// Cache the serialized payload for `tools` as the newest entry.
    fn insert(&mut self, tools: &Arc<Vec<ToolDefinition>>, serialized: Arc<Vec<Value>>) {
        let key = Arc::as_ptr(tools).addr();
        self.last = Some(ToolsCacheEntry {
            key,
            catalog: Arc::clone(tools),
            serialized: Arc::clone(&serialized),
        });
        self.map.insert(key, (Arc::clone(tools), serialized));
    }
}

impl<S: OpenAiCompatSpec> OpenAiCompatCore<S> {
    /// Constructor backing the provider's `with_model`/`new` shorthands.
    pub(crate) fn direct(api_key: String, model: String) -> Self {
        Self::assemble(api_key, model, None, None, None)
    }

    /// Constructor backing the provider's 7-argument `from_config`.
    pub(crate) fn from_config(
        api_key: Option<String>,
        model: Option<String>,
        base_url: Option<String>,
        prompt_cache: Option<PromptCachingConfig>,
        timeouts: Option<vtcode_config::TimeoutsConfig>,
        model_behavior: Option<ModelConfig>,
    ) -> Self {
        let api_key = S::resolve_api_key(api_key);
        let model = resolve_model(model, S::DEFAULT_MODEL);
        let mut core = Self::assemble(api_key, model, base_url, timeouts, model_behavior);
        core.prompt_cache_enabled = S::prompt_cache_enabled(prompt_cache.as_ref());
        core
    }

    fn assemble(
        api_key: String,
        model: String,
        base_url: Option<String>,
        timeouts: Option<vtcode_config::TimeoutsConfig>,
        model_behavior: Option<ModelConfig>,
    ) -> Self {
        use crate::http_client::HttpClientFactory;

        let timeouts = timeouts.unwrap_or_default();
        let base_url = S::resolve_base_url(&api_key, base_url);
        Self {
            api_key,
            http_client: HttpClientFactory::for_llm(&timeouts),
            base_url,
            model: S::normalize_model(model),
            prompt_cache_enabled: false,
            model_behavior,
            spec: PhantomData,
            tools_cache: Mutex::new(ToolsCache::default()),
        }
    }

    /// Constructor backing the provider's `new_with_client`.
    pub(crate) fn from_parts(api_key: String, model: String, http_client: HttpClient, base_url: String) -> Self {
        Self {
            api_key,
            http_client,
            base_url,
            model: S::normalize_model(model),
            prompt_cache_enabled: false,
            model_behavior: None,
            spec: PhantomData,
            tools_cache: Mutex::new(ToolsCache::default()),
        }
    }

    /// Fills in the default model and normalizes the request's model id.
    pub(crate) fn prepare(&self, request: &mut LLMRequest) {
        ensure_model(request, &self.model);
        request.model = S::normalize_model(std::mem::take(&mut request.model));
    }

    /// Builds the chat-completions payload for the request.
    pub(crate) fn convert_request(&self, request: &LLMRequest) -> Result<Value, LLMError> {
        let mut payload = Map::new();

        payload.insert("model".to_owned(), Value::String(request.model.clone()));

        let mut messages = serialize_messages_openai_format(request, S::KEY)?;
        if S::SYSTEM_PROMPT == SystemPromptPlacement::FirstMessage
            && let Some(system) = &request.system_prompt
        {
            let trimmed = system.trim();
            if !trimmed.is_empty() {
                messages.insert(0, serde_json::json!({"role": "system", "content": trimmed}));
            }
        }
        payload.insert("messages".to_owned(), Value::Array(messages));

        if S::SYSTEM_PROMPT == SystemPromptPlacement::TopLevelField
            && let Some(system) = &request.system_prompt
        {
            let trimmed = system.trim();
            if !trimmed.is_empty() {
                payload.insert("system".to_owned(), Value::String(trimmed.to_owned()));
            }
        }

        if let Some(max_tokens) = request.max_tokens {
            payload
                .insert(S::MAX_TOKENS_KEY.to_owned(), Value::Number(serde_json::Number::from(u64::from(max_tokens))));
        }

        let suppress_sampling = S::SUPPRESS_SAMPLING_WHEN_REASONING && S::reasoning_enabled(self, request);
        if !suppress_sampling {
            if let Some(temperature) = request.temperature {
                payload.insert("temperature".to_owned(), Value::Number(S::float_number(temperature)?));
            }
            if S::INCLUDE_TOP_P
                && let Some(top_p) = request.top_p
            {
                payload.insert("top_p".to_owned(), Value::Number(S::float_number(top_p)?));
            }
        }

        if request.stream {
            payload.insert("stream".to_owned(), Value::Bool(true));
            if S::STREAM_OPTIONS_INCLUDE_USAGE {
                payload.insert("stream_options".to_owned(), serde_json::json!({"include_usage": true}));
            }
        }

        if let Some(tools) = &request.tools {
            let serialized_tools = {
                let mut cache = self.tools_cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                match cache.get(tools) {
                    Some(serialized) => serialized,
                    None => {
                        let serialized = serialize_tools_openai_format(tools)
                            .map(Arc::new)
                            .unwrap_or_else(|| Arc::new(Vec::new()));
                        cache.insert(tools, Arc::clone(&serialized));
                        serialized
                    }
                }
            };
            if !serialized_tools.is_empty() {
                payload.insert("tools".to_owned(), Value::Array(serialized_tools.as_ref().clone()));
            }
        }

        S::insert_tool_choice(self, request, &mut payload);
        S::insert_reasoning(self, request, &mut payload)?;

        if let Some(tier) = request.service_tier.as_deref().map(str::trim).filter(|v| !v.is_empty())
            && <vtcode_config::models::Provider as std::str::FromStr>::from_str(S::KEY)
                .map(|provider| {
                    use vtcode_config::models::ProviderModelSupport;
                    provider.supports_service_tier(&request.model)
                })
                .unwrap_or(false)
        {
            payload.insert("service_tier".to_owned(), Value::String(tier.to_owned()));
        }

        if S::INCLUDE_USER_ID
            && let Some(user_id) = request
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("user_id"))
                .and_then(Value::as_str)
        {
            payload.insert("user_id".to_owned(), Value::String(user_id.to_owned()));
        }

        S::finish_payload(self, request, &mut payload)?;

        Ok(Value::Object(payload))
    }

    pub(crate) async fn dispatch(&self, request: &LLMRequest) -> Result<reqwest::Response, LLMError> {
        let payload = self.convert_request(request)?;
        let url = chat_completions_url(&self.base_url);
        let mut builder = S::apply_auth(self, self.http_client.post(&url));
        if let Some(header_name) = S::session_affinity_header() {
            if let Some(lineage) =
                crate::providers::shared::session_lineage_from_prompt_cache_key(request.prompt_cache_key.as_deref())
            {
                builder = builder.header(header_name, lineage);
            }
        }
        let response = send_chat_completions(builder, &payload, S::NAME).await?;
        handle_openai_http_error(response, S::NAME, S::api_key_env(self)).await
    }

    /// Executes a prepared (model-resolved, validated as needed) generate call.
    pub(crate) async fn generate_prepared(&self, request: LLMRequest) -> Result<LLMResponse, LLMError> {
        let model = request.model.clone();
        let response = self.dispatch(&request).await?;
        let response_json = parse_json_response(response, S::NAME).await?;
        parse_response_openai_format::<ReasoningExtractor>(
            response_json,
            S::NAME,
            model,
            S::response_cache_metrics(self),
            S::RESPONSE_REASONING_EXTRACTOR,
        )
    }

    /// Executes a prepared streaming call (`request.stream` must be set).
    pub(crate) async fn stream_prepared(&self, request: LLMRequest) -> Result<LLMStream, LLMError> {
        let model = request.model.clone();
        let response = self.dispatch(&request).await?;
        Ok(spawn_openai_compatible_stream(
            response,
            S::NAME,
            model,
            S::STREAM_REASONING_FIELDS,
            S::DELTA_ORDER,
            S::stream_cache_metrics(self),
        ))
    }

    pub(crate) fn supported_models(&self) -> Vec<String> {
        S::listed_models(self).iter().map(|model| model.to_string()).collect()
    }

    pub(crate) fn validate(&self, request: &LLMRequest) -> Result<(), LLMError> {
        S::validate(self, request)
    }
}

/// Generates the public provider newtype over [`OpenAiCompatCore`]: the
/// constructor quartet (`new`, `with_model`, `new_with_client`, `from_config`),
/// the delegating [`LLMProvider`](crate::provider::LLMProvider) impl, and the
/// [`LLMClient`](crate::client::LLMClient) impl. Extra `LLMProvider` methods
/// (capabilities, `get_balance`, ...) go in the optional trailing block.
macro_rules! impl_openai_compat_provider {
    ($provider:ident, $spec:ty $(, { $($extra:item)* })?) => {
        pub struct $provider {
            core: crate::providers::openai_compat::OpenAiCompatCore<$spec>,
        }

        impl $provider {
            pub fn new(api_key: String) -> Self {
                Self::with_model(
                    api_key,
                    <$spec as crate::providers::openai_compat::OpenAiCompatSpec>::DEFAULT_MODEL
                        .to_string(),
                )
            }

            pub fn with_model(api_key: String, model: String) -> Self {
                Self {
                    core: crate::providers::openai_compat::OpenAiCompatCore::direct(
                        api_key, model,
                    ),
                }
            }

            pub fn new_with_client(
                api_key: String,
                model: String,
                http_client: reqwest::Client,
                base_url: String,
                _timeouts: vtcode_config::TimeoutsConfig,
            ) -> Self {
                Self {
                    core: crate::providers::openai_compat::OpenAiCompatCore::from_parts(
                        api_key,
                        model,
                        http_client,
                        base_url,
                    ),
                }
            }

            pub fn from_config(
                api_key: Option<String>,
                model: Option<String>,
                base_url: Option<String>,
                prompt_cache: Option<vtcode_config::core::PromptCachingConfig>,
                timeouts: Option<vtcode_config::TimeoutsConfig>,
                _anthropic: Option<vtcode_config::core::AnthropicConfig>,
                model_behavior: Option<vtcode_config::core::ModelConfig>,
            ) -> Self {
                Self {
                    core: crate::providers::openai_compat::OpenAiCompatCore::from_config(
                        api_key,
                        model,
                        base_url,
                        prompt_cache,
                        timeouts,
                        model_behavior,
                    ),
                }
            }
        }

        #[async_trait::async_trait]
        impl crate::provider::LLMProvider for $provider {
            fn name(&self) -> &str {
                <$spec as crate::providers::openai_compat::OpenAiCompatSpec>::KEY
            }

            async fn generate(
                &self,
                mut request: crate::provider::LLMRequest,
            ) -> Result<crate::provider::LLMResponse, crate::provider::LLMError> {
                self.core.prepare(&mut request);
                if <$spec as crate::providers::openai_compat::OpenAiCompatSpec>::VALIDATE_ON_GENERATE
                {
                    crate::provider::LLMProvider::validate_request(self, &request)?;
                }
                self.core.generate_prepared(request).await
            }

            async fn stream(
                &self,
                mut request: crate::provider::LLMRequest,
            ) -> Result<crate::provider::LLMStream, crate::provider::LLMError> {
                self.core.prepare(&mut request);
                crate::provider::LLMProvider::validate_request(self, &request)?;
                request.stream = true;
                self.core.stream_prepared(request).await
            }

            fn supports_non_streaming(&self, _model: &str) -> bool {
                // `generate` services plain non-streaming Chat Completions.
                // Pinned so the runloop's stream-timeout fallback to
                // non-streaming cannot silently regress via a trait-default
                // change; every compat provider inherits this emission.
                true
            }

            fn supported_models(&self) -> Vec<String> {
                self.core.supported_models()
            }

            fn validate_request(
                &self,
                request: &crate::provider::LLMRequest,
            ) -> Result<(), crate::provider::LLMError> {
                self.core.validate(request)
            }

            $($($extra)*)?
        }

        #[async_trait::async_trait]
        impl crate::client::LLMClient for $provider {
            async fn generate(
                &mut self,
                prompt: &str,
            ) -> Result<crate::provider::LLMResponse, crate::provider::LLMError> {
                let request =
                    crate::providers::common::make_default_request(prompt, &self.core.model);
                Ok(<$provider as crate::provider::LLMProvider>::generate(self, request).await?)
            }

            fn model_id(&self) -> &str {
                &self.core.model
            }
        }
    };
}

pub(crate) use impl_openai_compat_provider;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog(name: &str) -> Arc<Vec<ToolDefinition>> {
        Arc::new(vec![ToolDefinition::function(
            name.to_owned(),
            "description".to_owned(),
            json!({"type": "object"}),
        )])
    }

    #[test]
    fn tools_cache_fast_path_reuses_serialized_arc() {
        let mut cache = ToolsCache::default();
        let tools = catalog("alpha");
        let serialized = Arc::new(vec![json!({"type": "function"})]);
        cache.insert(&tools, Arc::clone(&serialized));

        // With the map emptied, a hit can only come from the single-entry fast
        // path — this distinguishes it from the HashMap fallback.
        cache.map.clear();
        for _ in 0..3 {
            let hit = cache.get(&tools).expect("fast-path hit with map cleared");
            assert!(Arc::ptr_eq(&hit, &serialized));
        }
        assert!(cache.last.is_some(), "fast path stays warm across lookups");
    }

    #[test]
    fn tools_cache_falls_back_to_map_for_older_catalog() {
        let mut cache = ToolsCache::default();
        let first = catalog("first");
        let second = catalog("second");
        let first_serialized = Arc::new(vec![json!("first")]);
        let second_serialized = Arc::new(vec![json!("second")]);
        cache.insert(&first, Arc::clone(&first_serialized));
        cache.insert(&second, Arc::clone(&second_serialized));

        // `second` is the newest fast-path entry.
        let second_hit = cache.get(&second).expect("newest catalog cached");
        assert!(Arc::ptr_eq(&second_hit, &second_serialized));

        // `first` is no longer `last` but must still resolve via the map.
        let first_hit = cache.get(&first).expect("older catalog still cached in map");
        assert!(Arc::ptr_eq(&first_hit, &first_serialized));
    }

    #[test]
    fn tools_cache_misses_unseen_catalog() {
        let cache = ToolsCache::default();
        assert!(cache.get(&catalog("unseen")).is_none());
    }

    #[test]
    fn default_spec_resolution_falls_back_to_declared_env() {
        // The trait default is the single implementation of the documented
        // "env fallbacks live here" contract, so a spec without an override
        // must still resolve its declared variable.
        use crate::providers::deepseek::DeepSeekSpec;

        let env = vtcode_commons::env_lock::lock();
        let previous = std::env::var_os(DeepSeekSpec::API_KEY_ENV);
        env.set_var(DeepSeekSpec::API_KEY_ENV, "deepseek-env");

        assert_eq!(DeepSeekSpec::resolve_api_key(None), "deepseek-env");
        assert_eq!(DeepSeekSpec::resolve_api_key(Some("explicit".into())), "explicit");

        env.remove_var(DeepSeekSpec::API_KEY_ENV);
        assert_eq!(DeepSeekSpec::resolve_api_key(None), "");
        env.restore_var(DeepSeekSpec::API_KEY_ENV, previous);
    }

    #[test]
    fn alternate_env_overrides_are_chained_after_the_primary_variable() {
        use crate::providers::meta::MetaSpec;
        use crate::providers::qwen::QwenSpec;

        let env = vtcode_commons::env_lock::lock();
        let previous_meta = std::env::var_os(MetaSpec::API_KEY_ENV);
        let previous_model = std::env::var_os("MODEL_API_KEY");
        let previous_qwen = std::env::var_os(QwenSpec::API_KEY_ENV);
        let previous_dashscope = std::env::var_os("DASHSCOPE_API_KEY");

        // The documented alternate variable resolves when the primary is unset.
        env.remove_var(MetaSpec::API_KEY_ENV);
        env.remove_var(QwenSpec::API_KEY_ENV);
        env.set_var("MODEL_API_KEY", "meta-doc-key");
        env.set_var("DASHSCOPE_API_KEY", "dashscope-key");
        assert_eq!(MetaSpec::resolve_api_key(None), "meta-doc-key");
        assert_eq!(QwenSpec::resolve_api_key(None), "dashscope-key");

        // The declared variable keeps precedence over the alternate.
        env.set_var(MetaSpec::API_KEY_ENV, "meta-primary");
        env.set_var(QwenSpec::API_KEY_ENV, "qwen-primary");
        assert_eq!(MetaSpec::resolve_api_key(None), "meta-primary");
        assert_eq!(QwenSpec::resolve_api_key(None), "qwen-primary");

        for (name, previous) in [
            (MetaSpec::API_KEY_ENV, previous_meta),
            ("MODEL_API_KEY", previous_model),
            (QwenSpec::API_KEY_ENV, previous_qwen),
            ("DASHSCOPE_API_KEY", previous_dashscope),
        ] {
            env.restore_var(name, previous);
        }
    }

    #[test]
    fn spec_api_key_env_matches_the_central_provider_default() {
        // Two resolution paths read the same env vars: the central config path
        // keys off `Provider::default_api_key_env`, while each compat spec
        // declares its own `API_KEY_ENV` fallback. Pin them together so a
        // rename on either side fails loudly instead of silently disabling
        // one path. Merge Gateway\'s spec is unreachable from here (its module
        // is private to the merge_gateway subtree), but it declares its var
        // through the shared config const asserted below.
        use std::str::FromStr;

        use vtcode_commons::provider::Provider;

        use crate::providers::deepseek::DeepSeekSpec;
        use crate::providers::evolink::EvolinkSpec;
        use crate::providers::meta::MetaSpec;
        use crate::providers::mimo::MimoSpec;
        use crate::providers::mistral::MistralSpec;
        use crate::providers::moonshot::MoonshotSpec;
        use crate::providers::nvidia::NvidiaSpec;
        use crate::providers::opencode_shared::{OpenCodeGoInnerSpec, OpenCodeZenInnerSpec};
        use crate::providers::poolside::PoolsideSpec;
        use crate::providers::qwen::QwenSpec;
        use crate::providers::vercel::VercelSpec;
        use crate::providers::xai::XaiSpec;
        use crate::providers::zai::ZaiSpec;

        let specs: &[(&str, &str)] = &[
            (DeepSeekSpec::KEY, DeepSeekSpec::API_KEY_ENV),
            (EvolinkSpec::KEY, EvolinkSpec::API_KEY_ENV),
            (MetaSpec::KEY, MetaSpec::API_KEY_ENV),
            (MimoSpec::KEY, MimoSpec::API_KEY_ENV),
            (MistralSpec::KEY, MistralSpec::API_KEY_ENV),
            (MoonshotSpec::KEY, MoonshotSpec::API_KEY_ENV),
            (NvidiaSpec::KEY, NvidiaSpec::API_KEY_ENV),
            (OpenCodeGoInnerSpec::KEY, OpenCodeGoInnerSpec::API_KEY_ENV),
            (OpenCodeZenInnerSpec::KEY, OpenCodeZenInnerSpec::API_KEY_ENV),
            (PoolsideSpec::KEY, PoolsideSpec::API_KEY_ENV),
            (QwenSpec::KEY, QwenSpec::API_KEY_ENV),
            (VercelSpec::KEY, VercelSpec::API_KEY_ENV),
            (XaiSpec::KEY, XaiSpec::API_KEY_ENV),
            (ZaiSpec::KEY, ZaiSpec::API_KEY_ENV),
        ];
        for (key, env) in specs {
            let provider = Provider::from_str(key).expect("spec KEY must parse as a central Provider");
            assert_eq!(provider.default_api_key_env(), *env, "{key}");
        }

        assert_eq!(
            Provider::MergeGateway.default_api_key_env(),
            vtcode_config::constants::env_vars::MERGE_GATEWAY_API_KEY
        );
    }
}
