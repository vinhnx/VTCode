//! Configuration validation utilities
//!
//! Validates VTCodeConfig against actual provider models and API keys.

use anyhow::{Context, Result, bail};
use hashbrown::HashMap;
use serde_json::Value as JsonValue;
use std::path::Path;

use crate::config::api_keys::ApiKeySources;
use crate::config::api_keys::get_api_key_with_mode;
use crate::config::constants::models::openai::RESPONSES_API_MODELS;
use crate::config::loader::VTCodeConfig;
use crate::config::models::{Provider, model_catalog_entry, supported_models_for_provider};
use crate::config::validation::deprecated_model_replacement;
use crate::utils::file_utils::read_file_with_context_sync;
use vtcode_commons::provider::is_harness_route;
use vtcode_config::PromptCacheRetention;

/// Loaded models database from docs/models.json
#[derive(Debug, Clone)]
enum ModelsDatabase {
    Generated,
    File { providers: HashMap<String, ProviderModels> },
}

#[derive(Debug, Clone)]
struct ProviderModels {
    models: HashMap<String, ModelInfo>,
}

#[derive(Debug, Clone)]
struct ModelInfo {
    context_window: usize,
}

impl ModelsDatabase {
    pub fn generated() -> Self {
        Self::Generated
    }

    /// Load models database from docs/models.json
    #[must_use = "models database load failure is silently ignored"]
    pub fn from_file(path: &Path) -> Result<Self> {
        let content = read_file_with_context_sync(path, "models database")?;

        let json: JsonValue = serde_json::from_str(&content).context("Failed to parse models database JSON")?;

        let mut providers = HashMap::new();

        if let Some(obj) = json.as_object() {
            for (provider_id, provider_data) in obj {
                if let Some(provider_obj) = provider_data.as_object() {
                    let mut models = HashMap::new();

                    if let Some(models_obj) = provider_obj.get("models").and_then(|v| v.as_object()) {
                        for (model_id, model_data) in models_obj {
                            let context_window =
                                model_data.get("context").and_then(|v| v.as_u64()).unwrap_or(0) as usize;

                            models.insert(model_id.clone(), ModelInfo { context_window });
                        }
                    }

                    providers.insert(provider_id.clone(), ProviderModels { models });
                }
            }
        }

        Ok(Self::File { providers })
    }

    /// Check if model exists for provider
    pub fn model_exists(&self, provider: &str, model: &str) -> bool {
        match self {
            Self::Generated => supported_models_for_provider(provider)
                .map(|models| models.contains(&model))
                .unwrap_or(false),
            Self::File { providers } => providers.get(provider).map(|p| p.models.contains_key(model)).unwrap_or(false),
        }
    }

    /// Get context window size for model
    pub fn get_context_window(&self, provider: &str, model: &str) -> Option<usize> {
        match self {
            Self::Generated => model_catalog_entry(provider, model)
                .map(|entry| entry.context_window)
                .filter(|context_window| *context_window > 0),
            Self::File { providers } => providers
                .get(provider)
                .and_then(|p| p.models.get(model))
                .map(|m| m.context_window),
        }
    }
}

/// Configuration validator
pub struct ConfigValidator {
    models_db: ModelsDatabase,
}

impl ConfigValidator {
    /// Create a validator backed by the build-generated model catalog.
    pub fn generated() -> Self {
        Self { models_db: ModelsDatabase::generated() }
    }

    /// Create a new validator from models database file
    pub fn new(models_db_path: &Path) -> Result<Self> {
        Ok(Self {
            models_db: ModelsDatabase::from_file(models_db_path)?,
        })
    }

    /// Validate entire configuration
    #[must_use = "validation errors go unnoticed"]
    pub fn validate(&self, config: &VTCodeConfig) -> Result<ValidationResult> {
        let ConfigReport { mut result, missing_api_key } = self.report(config)?;
        result.errors.extend(missing_api_key);
        Ok(result)
    }

    /// Validate like [`Self::validate`], but keep a missing API key apart so a
    /// caller that resolves credentials itself reports it once.
    #[must_use = "validation errors go unnoticed"]
    pub fn report(&self, config: &VTCodeConfig) -> Result<ConfigReport> {
        let mut result = ValidationResult::default();
        let mut missing_api_key = None;
        let managed_auth_provider = configured_managed_auth_provider(config);
        let custom_provider = config.custom_provider(&config.agent.provider);
        let is_custom_provider = custom_provider.is_some();
        let harness_route = is_harness_route(&config.agent.provider);
        // Built-in OpenAI credentials are resolved at startup, which also
        // reports retired ChatGPT sessions with migration guidance. The static
        // API-key check below would duplicate that with a less specific error.
        let is_openai_provider = Provider::OpenAI.name_matches(&config.agent.provider);

        // Check if configured model exists
        if let Some(custom) = custom_provider {
            if !custom
                .effective_models()
                .iter()
                .any(|model| model == &config.agent.default_model)
            {
                result.errors.push(format!(
                    "Model '{}' not found for custom provider '{}'.",
                    config.agent.default_model, custom.display_name
                ));
            }
        } else if !harness_route
            && !is_managed_auth_model(managed_auth_provider, &config.agent.default_model)
            && !self.models_db.model_exists(&config.agent.provider, &config.agent.default_model)
        {
            if let Some((replacement, reason)) =
                deprecated_model_replacement(&config.agent.provider, &config.agent.default_model)
            {
                result.errors.push(format!(
                    "{reason}. Update your config to use '{replacement}' or run /model to pick a current model."
                ));
            } else {
                result.errors.push(format!(
                    "Model '{}' not found for provider '{}'. Check docs/models.json.",
                    config.agent.default_model, config.agent.provider
                ));
            }
        }

        // Check if API key is available. Built-in OpenAI is skipped: the
        // startup auth resolver validates it and explains how to migrate.
        if !is_custom_provider
            && !harness_route
            && !is_openai_provider
            && managed_auth_provider.is_none()
            && let Err(e) = get_api_key_with_mode(
                &config.agent.provider,
                &ApiKeySources::default(),
                config.agent.credential_storage_mode,
            )
        {
            missing_api_key = Some(format!("API key not found for provider '{}': {e}", config.agent.provider));
        }

        // Check context window configuration
        let model_context_window = if let Some(custom) = custom_provider {
            custom
                .effective_models()
                .iter()
                .any(|model| model == &config.agent.default_model)
                .then(|| custom.resolved_profile(&config.agent.default_model).context_window)
                .flatten()
        } else {
            self.models_db
                .get_context_window(&config.agent.provider, &config.agent.default_model)
        };
        if let Some(max_tokens) = model_context_window {
            let configured_context = config.context.max_context_tokens;
            if configured_context > 0 && configured_context > max_tokens {
                result.warnings.push(format!(
                    "Configured session context safety budget ({} tokens) exceeds provider limit ({} tokens) for {} on {}",
                    configured_context, max_tokens, config.agent.default_model, config.agent.provider
                ));
            }
        }

        if let Some(message) =
            check_openai_hosted_shell_compat(config, &config.agent.default_model, &config.agent.provider)
        {
            result.warnings.push(message);
        }

        if let Some(message) = config
            .provider
            .anthropic
            .fallbacks
            .validation_error("provider.anthropic.fallbacks")
        {
            result
                .warnings
                .push(format!("{message} VT Code will not request server-side fallbacks until this is corrected."));
        }

        // Check if workspace exists (if specified)
        if let Ok(cwd) = std::env::current_dir() {
            // Basic check only, actual workspace validation happens in StartupContext
            if !cwd.exists() {
                result.warnings.push("Current working directory does not exist".to_owned());
            }
        }

        Ok(ConfigReport { result, missing_api_key })
    }

    /// Quick validation - only critical checks
    pub fn quick_validate(&self, config: &VTCodeConfig) -> Result<()> {
        let managed_auth_provider = configured_managed_auth_provider(config);
        let custom_provider = config.custom_provider(&config.agent.provider);
        let is_custom_provider = custom_provider.is_some();
        let harness_route = is_harness_route(&config.agent.provider);
        let is_openai_provider = Provider::OpenAI.name_matches(&config.agent.provider);

        // Check model exists
        let model_is_valid = custom_provider.is_some_and(|custom| {
            custom
                .effective_models()
                .iter()
                .any(|model| model == &config.agent.default_model)
        }) || (!is_custom_provider
            && (harness_route
                || is_managed_auth_model(managed_auth_provider, &config.agent.default_model)
                || self.models_db.model_exists(&config.agent.provider, &config.agent.default_model)));
        if !model_is_valid {
            bail!(
                "Model '{}' not found for provider '{}'. Check docs/models.json.",
                config.agent.default_model,
                config.agent.provider
            );
        }

        // Check API key. Built-in OpenAI is validated by the startup resolver.
        if !is_custom_provider && !harness_route && !is_openai_provider && managed_auth_provider.is_none() {
            get_api_key_with_mode(
                &config.agent.provider,
                &ApiKeySources::default(),
                config.agent.credential_storage_mode,
            )
            .with_context(|| format!("API key not found for provider '{}'", config.agent.provider))?;
        }

        Ok(())
    }
}

fn configured_managed_auth_provider(config: &VTCodeConfig) -> Option<Provider> {
    config
        .agent
        .provider
        .parse::<Provider>()
        .ok()
        .filter(|provider| provider.uses_managed_auth())
}

fn is_managed_auth_model(provider: Option<Provider>, model: &str) -> bool {
    matches!(provider, Some(Provider::Copilot)) && !model.trim().is_empty()
}

/// Validation results with the missing-credential message kept apart.
#[derive(Debug, Default, Clone)]
#[non_exhaustive]
pub struct ConfigReport {
    /// Everything except a missing API key.
    pub result: ValidationResult,
    /// Set when the configured provider has no usable API key.
    pub missing_api_key: Option<String>,
}

/// Results from configuration validation
#[derive(Debug, Default, Clone)]
pub struct ValidationResult {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn check_prompt_cache_retention_compat(config: &VTCodeConfig, model: &str, provider: &str) -> Option<String> {
    if !Provider::OpenAI.name_matches(provider) {
        return None;
    }

    if let Some(retention) = config.prompt_cache.providers.openai.prompt_cache_retention {
        if retention == PromptCacheRetention::Unknown {
            return Some("prompt_cache_retention must be one of: in_memory, 24h".to_string());
        }
        if !RESPONSES_API_MODELS.contains(&model) {
            return Some(format!(
                "`prompt_cache_retention` is set but the selected model '{model}' does not use the OpenAI Responses API. The setting will be ignored for this model. Run `vtcode models list --provider openai` to see supported Responses API models."
            ));
        }
    }

    None
}

pub fn check_openai_hosted_shell_compat(config: &VTCodeConfig, model: &str, provider: &str) -> Option<String> {
    if !Provider::OpenAI.name_matches(provider) {
        return None;
    }

    let hosted_shell = &config.provider.openai.hosted_shell;
    if !hosted_shell.enabled {
        return None;
    }

    if !RESPONSES_API_MODELS.contains(&model) {
        return Some(format!(
            "`provider.openai.hosted_shell.enabled` is set but the selected model '{model}' does not use the OpenAI Responses API. VT Code will ignore hosted shell and keep the local shell tool for this model."
        ));
    }

    if !hosted_shell.has_valid_reference_target() {
        return Some(
            "`provider.openai.hosted_shell.environment = \"container_reference\"` requires a non-empty `provider.openai.hosted_shell.container_id`. VT Code will ignore hosted shell until a container ID is configured."
                .to_string(),
        );
    }

    if hosted_shell.uses_container_reference()
        && (!hosted_shell.file_ids.is_empty()
            || !hosted_shell.skills.is_empty()
            || hosted_shell.network_policy.is_allowlist())
    {
        return Some(
            "`provider.openai.hosted_shell.file_ids`, `provider.openai.hosted_shell.skills`, and allowlist `provider.openai.hosted_shell.network_policy` settings are only used with `container_auto`. VT Code will ignore those fields while `container_reference` is selected."
                .to_string(),
        );
    }

    if let Some(message) = hosted_shell.first_invalid_skill_message() {
        return Some(format!("{message} VT Code will ignore hosted shell until the mounted skills are corrected."));
    }

    if let Some(message) = hosted_shell.first_invalid_network_policy_message() {
        return Some(format!(
            "{message} VT Code will ignore hosted shell until the hosted shell network policy is corrected."
        ));
    }

    None
}

#[cfg(test)]
mod tests;
