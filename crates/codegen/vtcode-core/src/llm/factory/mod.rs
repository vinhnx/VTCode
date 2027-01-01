use super::model_resolver::ModelResolver;
use super::provider::{LLMError, LLMProvider};
use super::providers::{
    AnthropicProvider, CopilotProvider, DeepSeekProvider, GeminiProvider, HuggingFaceProvider, LlamaCppProvider,
    LmStudioProvider, MergeGatewayProvider, MetaProvider, MiMoProvider, MinimaxProvider, MistralProvider,
    MoonshotProvider, NvidiaProvider, OllamaProvider, OpenAIProvider, OpenResponsesProvider, OpenRouterProvider,
    QwenProvider, StepFunProvider, VercelProvider, XAIProvider, ZAIProvider,
};
use hashbrown::HashMap;
use vtcode_commons::ctx_err;
use vtcode_config::models::Provider;
use vtcode_llm::providers::CustomProviderBackendRouter;
use vtcode_llm::providers::openai::CustomProviderAuthHandle;

// ProviderConfig is the canonical factory config imported from vtcode-llm.
// The struct was consolidated here to eliminate the duplicate definition.
pub use vtcode_llm::provider_config_types::ProviderConfig;

/// Factory closure producing a boxed provider from config.
///
/// Two dynamic-dispatch layers are intentional here, not accidental: the outer
/// `Box<dyn Fn>` lets the registry hold heterogeneous constructors selected at
/// runtime, and the returned `Box<dyn LLMProvider>` is the single vtable layer
/// for the heterogeneous provider collection. Provider wrappers below this
/// point must NOT add further `Box<dyn LLMProvider>` layers — embed the
/// concrete inner provider instead (see `LlamaCppProvider`/`LmStudioProvider`)
/// so each call pays at most one vtable lookup.
type ProviderFactory = Box<dyn Fn(ProviderConfig) -> Box<dyn LLMProvider> + Send + Sync>;

fn resolve_custom_provider_api_key(
    api_key: Option<String>,
    command_auth_configured: bool,
    api_key_env: &str,
) -> Option<String> {
    api_key
        .filter(|value| !value.trim().is_empty())
        .or_else(|| (!command_auth_configured).then(|| std::env::var(api_key_env).ok()).flatten())
}

/// Build a provider whose `from_config` takes only the shared settings.
macro_rules! standard {
    ($provider:ty) => {
        |config| {
            Box::new(<$provider>::from_config(
                config.api_key,
                config.model,
                config.base_url,
                config.prompt_cache,
                config.timeouts,
                config.anthropic,
                config.model_behavior,
            ))
        }
    };
}

type ProviderConstructor = fn(ProviderConfig) -> Box<dyn LLMProvider>;

/// Every built-in provider: registry key and constructor. This is the only
/// place a built-in is registered.
const BUILTIN_PROVIDERS: &[(&str, ProviderConstructor)] = &[
    ("anthropic", standard!(AnthropicProvider)),
    ("copilot", |config| {
        Box::new(CopilotProvider::from_config(config.model, config.copilot_auth, config.workspace_root))
    }),
    ("deepseek", standard!(DeepSeekProvider)),
    ("gemini", standard!(GeminiProvider)),
    ("huggingface", standard!(HuggingFaceProvider)),
    ("llamacpp", standard!(LlamaCppProvider)),
    ("lmstudio", standard!(LmStudioProvider)),
    ("merge-gateway", standard!(MergeGatewayProvider)),
    ("meta", standard!(MetaProvider)),
    ("mimo", standard!(MiMoProvider)),
    ("minimax", standard!(MinimaxProvider)),
    ("mistral", standard!(MistralProvider)),
    ("moonshot", standard!(MoonshotProvider)),
    ("nvidia", standard!(NvidiaProvider)),
    ("ollama", standard!(OllamaProvider)),
    ("ollama-cloud", standard!(OllamaProvider)),
    ("openai", |config| {
        Box::new(OpenAIProvider::from_config(
            config.api_key,
            config.model,
            config.base_url,
            config.prompt_cache,
            config.timeouts,
            config.anthropic,
            config.openai,
            config.model_behavior,
        ))
    }),
    ("openresponses", standard!(OpenResponsesProvider)),
    ("openrouter", |config| {
        Box::new(OpenRouterProvider::from_config_with_attribution(
            config.api_key,
            config.model,
            config.base_url,
            config.prompt_cache,
            config.timeouts,
            config.model_behavior,
            config.openrouter,
        ))
    }),
    ("qwen", standard!(QwenProvider)),
    ("stepfun", standard!(StepFunProvider)),
    ("vercel", standard!(VercelProvider)),
    ("xai", standard!(XAIProvider)),
    ("zai", standard!(ZAIProvider)),
];

/// LLM provider factory and registry
pub struct LLMFactory {
    providers: HashMap<String, ProviderFactory>,
}

impl LLMFactory {
    /// Create a new factory pre-populated with all built-in provider registrations.
    pub fn new() -> Self {
        let mut factory = Self { providers: HashMap::new() };

        for (key, build) in BUILTIN_PROVIDERS {
            factory.register_provider(key, build);
        }

        factory
    }

    /// Register a new provider
    pub(crate) fn register_provider<F>(&mut self, name: &str, factory_fn: F)
    where
        F: Fn(ProviderConfig) -> Box<dyn LLMProvider> + Send + Sync + 'static,
    {
        self.providers.insert(name.to_string(), Box::new(factory_fn));
    }

    /// Create provider instance
    pub fn create_provider(
        &self,
        provider_name: &str,
        config: ProviderConfig,
        whitelist: &[String],
    ) -> Result<Box<dyn LLMProvider>, LLMError> {
        if !whitelist.is_empty() && !whitelist.iter().any(|w| w.eq_ignore_ascii_case(provider_name)) {
            return Err(LLMError::InvalidRequest {
                message: format!("Provider '{}' is not in providers_whitelist", provider_name),
                metadata: None,
            });
        }

        let factory_fn = self
            .providers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(provider_name))
            .map(|(_, factory_fn)| factory_fn)
            .ok_or_else(|| {
                let mut available: Vec<&str> = self.providers.keys().map(String::as_str).collect();
                available.sort_unstable();
                LLMError::InvalidRequest {
                    message: format!(
                        "Unknown provider: {provider_name}. Available providers: {}",
                        available.join(", ")
                    ),
                    metadata: None,
                }
            })?;

        Ok(factory_fn(config))
    }

    /// List available providers
    pub fn list_providers(&self) -> Vec<String> {
        self.providers.keys().cloned().collect()
    }

    /// Remove a provider registration by name.
    pub(crate) fn remove_provider(&mut self, name: &str) {
        self.providers.remove(name);
    }
}

/// Infer a [`Provider`] from an optional override and model string.
///
/// Attempts, in order:
/// 1. Parse the override if provided.
/// 2. Parse the model into a [`vtcode_config::models::ModelId`] and return its provider.
/// 3. Fall back to heuristic detection via [`LLMFactory::provider_from_model`].
pub fn infer_provider(override_provider: Option<&str>, model: &str) -> Option<Provider> {
    ModelResolver::resolve_provider(override_provider, model, &[])
}

impl Default for LLMFactory {
    fn default() -> Self {
        Self::new()
    }
}

use std::sync::{LazyLock, Mutex};

static FACTORY: LazyLock<Mutex<LLMFactory>> = LazyLock::new(|| Mutex::new(LLMFactory::new()));

/// Get global factory instance
pub fn get_factory() -> &'static Mutex<LLMFactory> {
    &FACTORY
}

/// Infer provider from model slug.
///
/// Canonical implementation lives in `vtcode-llm::factory_types` (it needs no
/// vtcode-core state); this re-export keeps the historical
/// `crate::llm::factory::infer_provider_from_model` path stable.
pub use vtcode_llm::factory_types::infer_provider_from_model;

/// Create provider from model name and API key
pub fn create_provider_for_model(model: &str, api_key: String) -> Result<Box<dyn LLMProvider>, LLMError> {
    let provider_name = infer_provider_from_model(model)
        .map(|provider| provider.to_string())
        .ok_or_else(|| LLMError::InvalidRequest {
            message: format!("Cannot determine provider for model: {model}"),
            metadata: None,
        })?;
    let factory = get_factory().lock().map_err(|_e| LLMError::Provider {
        message: ctx_err!("llm factory", "lock poisoned"),
        metadata: None,
    })?;

    factory.create_provider(
        &provider_name,
        ProviderConfig {
            api_key: Some(api_key),
            copilot_auth: None,
            base_url: None,
            model: Some(model.to_string()),
            prompt_cache: None,
            timeouts: None,
            openai: None,
            anthropic: None,
            openrouter: None,
            model_behavior: None,
            workspace_root: None,
        },
        &[],
    )
}

/// Create provider with full configuration
pub fn create_provider_with_config(
    provider_name: &str,
    config: ProviderConfig,
) -> Result<Box<dyn LLMProvider>, LLMError> {
    let factory = get_factory().lock().map_err(|_e| LLMError::Provider {
        message: ctx_err!("llm factory", "lock poisoned"),
        metadata: None,
    })?;
    factory.create_provider(provider_name, config, &[])
}

/// Register custom OpenAI-compatible providers from config into the global factory.
///
/// This performs a sync/replace: previously registered custom providers are
/// removed first, then the new set is registered. Built-in providers are
/// never touched.
pub fn register_custom_providers(custom_providers: &[vtcode_config::core::CustomProviderConfig]) {
    let Ok(mut factory) = get_factory().lock() else {
        tracing::error!("Failed to lock LLM factory for custom provider registration");
        return;
    };

    // Remove previously registered custom providers (anything not built-in)
    let registered: Vec<String> = factory.list_providers();
    for key in &registered {
        if !BUILTIN_PROVIDERS.iter().any(|(builtin, _)| builtin == key) {
            factory.remove_provider(key);
        }
    }

    // Register each custom provider
    for cp in custom_providers {
        if let Err(msg) = cp.validate() {
            tracing::warn!("Skipping invalid custom provider: {msg}");
            continue;
        }

        let key = cp.name.to_lowercase();
        let custom_config = cp.clone();
        let display_name = cp.display_name.clone();
        let default_model = cp.model.clone();
        let auth_config = cp.auth.clone();
        let api_key_env = cp.resolved_api_key_env();
        let reg_key = key.clone();

        factory.register_provider(&reg_key, move |config: ProviderConfig| {
            let ProviderConfig {
                api_key,
                base_url,
                model,
                prompt_cache,
                timeouts,
                openai,
                anthropic,
                model_behavior,
                workspace_root,
                ..
            } = config;

            let api_key = resolve_custom_provider_api_key(api_key, auth_config.is_some(), &api_key_env);

            let model = model.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| default_model.clone());
            let base_url = base_url
                .clone()
                .filter(|u| !u.trim().is_empty())
                .unwrap_or_else(|| custom_config.base_url.clone());
            let custom_provider_auth = auth_config
                .clone()
                .filter(|_| api_key.is_none())
                .map(|auth| CustomProviderAuthHandle::new(auth, workspace_root.clone()));

            Box::new(CustomProviderBackendRouter::from_config(
                custom_config.clone(),
                api_key,
                Some(model),
                base_url,
                prompt_cache,
                timeouts,
                openai,
                anthropic,
                model_behavior,
                custom_provider_auth,
            ))
        });

        tracing::trace!(provider = key, display_name = display_name, "Registered custom provider");
    }
}

#[cfg(test)]
mod tests;
