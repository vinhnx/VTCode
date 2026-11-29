use crate::config::TimeoutsConfig;
use crate::config::core::PromptCachingConfig;
use crate::llm::provider::{LLMError, LLMProvider};
use std::marker::PhantomData;

/// Generic provider builder to eliminate duplicate provider creation patterns
pub struct ProviderBuilder<T> {
    api_key: Option<String>,
    model: Option<String>,
    base_url: Option<String>,
    prompt_cache: Option<PromptCachingConfig>,
    timeouts: Option<TimeoutsConfig>,
    _phantom: PhantomData<T>,
}

impl<T> Default for ProviderBuilder<T> {
    fn default() -> Self {
        Self {
            api_key: None,
            model: None,
            base_url: None,
            prompt_cache: None,
            timeouts: None,
            _phantom: PhantomData,
        }
    }
}

impl<T> ProviderBuilder<T>
where
    T: ProviderSpec,
{
    /// Create a new builder with all fields unset.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the API key for provider authentication.
    pub fn api_key(mut self, api_key: String) -> Self {
        self.api_key = Some(api_key);
        self
    }

    /// Set the model identifier to use.
    pub fn model(mut self, model: String) -> Self {
        self.model = Some(model);
        self
    }

    /// Build the provider, returning an error if creation fails.
    pub fn try_build(self) -> Result<Box<dyn LLMProvider>, LLMError> {
        crate::llm::provider_config::create_provider_unified(
            T::PROVIDER_KEY,
            self.api_key,
            self.model,
            self.base_url,
            self.prompt_cache,
            self.timeouts,
        )
    }

    /// Build the provider, panicking if creation fails.
    ///
    /// This method is intended for use in contexts where provider creation
    /// should never fail (e.g., after configuration validation). If failure
    /// is possible, use [`Self::try_build`] instead.
    ///
    /// # Panics
    ///
    /// Panics if the provider cannot be created. This indicates a bug in the
    /// configuration validation or provider creation logic.
    pub fn build(self) -> Box<dyn LLMProvider> {
        match self.try_build() {
            Ok(provider) => provider,
            Err(error) => panic!(
                "provider builder invariant violated for `{}`: {}. \
                 This indicates a bug in configuration validation. \
                 Use try_build() if failure is expected.",
                T::PROVIDER_KEY,
                error
            ),
        }
    }
}

/// Static provider specification: registry metadata plus construction.
///
/// Each provider config type implements this once so [`ProviderBuilder`] can
/// construct it through the canonical factory without per-provider glue.
pub trait ProviderSpec {
    /// Registry key used to look up this provider in the factory.
    const PROVIDER_KEY: &'static str;
    /// Human-readable display name for this provider.
    const DISPLAY_NAME: &'static str;
    /// Default model identifier when none is specified.
    const DEFAULT_MODEL: &'static str;
    /// Base URL for the provider's API endpoint.
    const API_BASE_URL: &'static str;
    /// Optional environment variable that overrides the base URL.
    const BASE_URL_ENV_VAR: Option<&'static str>;

    /// Construct a boxed [`LLMProvider`] from the given configuration.
    ///
    /// The concrete provider type is constrained to [`ProviderSpec`] here and
    /// construction is dispatched through `Self::PROVIDER_KEY`. Per-provider
    /// prompt-cache settings are consumed through the loaded
    /// [`PromptCachingConfig`], so this factory boundary does not carry a
    /// provider-specific settings type.
    fn create_provider(
        api_key: String,
        model: String,
        base_url: String,
        prompt_cache_enabled: bool,
        timeouts: TimeoutsConfig,
    ) -> Box<dyn LLMProvider> {
        let prompt_cache = prompt_cache_enabled.then(|| PromptCachingConfig { enabled: true, ..Default::default() });

        match crate::llm::provider_config::create_provider_unified(
            Self::PROVIDER_KEY,
            (!api_key.trim().is_empty()).then_some(api_key),
            (!model.trim().is_empty()).then_some(model),
            (!base_url.trim().is_empty()).then_some(base_url),
            prompt_cache,
            Some(timeouts),
        ) {
            Ok(provider) => provider,
            Err(error) => {
                panic!("provider spec invariant violated for `{}`: {}", Self::PROVIDER_KEY, error)
            }
        }
    }
}

/// Deprecated alias for [`ProviderSpec`].
#[deprecated(note = "renamed to `ProviderSpec`")]
pub use self::ProviderSpec as ProviderConfig;

/// HTTP client pool to avoid creating new clients for each provider
mod http_client_pool {
    use crate::config::TimeoutsConfig;
    use hashbrown::HashMap;
    use reqwest::Client as HttpClient;
    use std::sync::LazyLock;
    use std::sync::{Arc, RwLock};
    use std::time::Duration;

    type HttpClientPool = Arc<RwLock<HashMap<String, Arc<HttpClient>>>>;

    static CLIENT_POOL: LazyLock<HttpClientPool> = LazyLock::new(|| {
        // Pooled clients share the installed `[timeouts]` budgets: every entry
        // carries both a total and a connect timeout, so no pooled caller can
        // hang on a stalled server or handshake. The helpers log and fall back
        // internally if a build ever fails.
        let default = vtcode_commons::http::create_default_client();
        let timeout_30s = vtcode_commons::http::create_client_with_timeout(Duration::from_secs(30));
        let timeout_120s = vtcode_commons::http::create_client_with_timeout(Duration::from_secs(120));

        let mut pool = HashMap::new();
        pool.insert("default".to_string(), Arc::new(default));
        pool.insert("timeout_30s".to_string(), Arc::new(timeout_30s));
        pool.insert("timeout_120s".to_string(), Arc::new(timeout_120s));
        Arc::new(RwLock::new(pool))
    });

    /// Retrieve a pooled HTTP client by key, falling back to the default client.
    pub fn get_http_client(key: &str) -> Arc<HttpClient> {
        let pool_guard = CLIENT_POOL.read();
        let pool = match pool_guard {
            Ok(guard) => guard,
            Err(poisoned) => {
                tracing::warn!("HTTP client pool poisoned; continuing with recovered state");
                poisoned.into_inner()
            }
        };

        if let Some(client) = pool.get(key).cloned() {
            return client;
        }

        if let Some(default_client) = pool.get("default").cloned() {
            return default_client;
        }

        tracing::warn!("HTTP client pool missing default client; constructing transient client");
        Arc::new(vtcode_commons::http::create_default_client())
    }

    /// Select an appropriate pooled HTTP client based on the timeout ceiling.
    pub fn get_http_client_for_timeouts(timeouts: &TimeoutsConfig) -> Arc<HttpClient> {
        let key = if timeouts.default_ceiling_seconds >= 120 {
            "timeout_120s"
        } else if timeouts.default_ceiling_seconds >= 30 {
            "timeout_30s"
        } else {
            "default"
        };
        get_http_client(key)
    }
}

pub use http_client_pool::{get_http_client, get_http_client_for_timeouts};
