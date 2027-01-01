//! Configuration validation utilities
//!
//! Validates VTCodeConfig against actual provider models and API keys.

use crate::config::api_keys::get_api_key_with_mode;
use crate::config::constants::models::openai::RESPONSES_API_MODELS;
use crate::config::loader::VTCodeConfig;
use crate::config::models::{Provider, supported_models_for_provider};
use crate::config::validation::deprecated_model_replacement;
use vtcode_commons::provider::is_harness_route;
use vtcode_config::PromptCacheRetention;

/// Problems with the configured provider and model.
#[derive(Debug, Default)]
pub struct ConfigReport {
    /// Everything except a missing API key.
    pub errors: Vec<String>,
    /// Set when the configured provider has no usable API key. Kept apart so a
    /// caller that resolves credentials itself reports it once.
    pub missing_api_key: Option<String>,
}

/// Check the configured provider and model against the generated model catalog.
#[must_use = "validation errors go unnoticed"]
pub fn config_report(config: &VTCodeConfig) -> ConfigReport {
    let mut report = ConfigReport::default();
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
            report.errors.push(format!(
                "Model '{}' not found for custom provider '{}'.",
                config.agent.default_model, custom.display_name
            ));
        }
    } else if !harness_route
        && !is_managed_auth_model(managed_auth_provider, &config.agent.default_model)
        && !supported_models_for_provider(&config.agent.provider)
            .is_some_and(|models| models.contains(&config.agent.default_model.as_str()))
    {
        if let Some((replacement, reason)) =
            deprecated_model_replacement(&config.agent.provider, &config.agent.default_model)
        {
            report.errors.push(format!(
                "{reason}. Update your config to use '{replacement}' or run /model to pick a current model."
            ));
        } else {
            report.errors.push(format!(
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
        && let Err(e) = get_api_key_with_mode(&config.agent.provider, config.agent.credential_storage_mode)
    {
        report.missing_api_key = Some(format!("API key not found for provider '{}': {e}", config.agent.provider));
    }

    report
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
