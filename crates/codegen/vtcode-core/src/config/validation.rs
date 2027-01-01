//! Checks of one provider and model against the generated model catalog.

use anyhow::{Result, bail};
use vtcode_commons::provider::Provider;

use crate::config::models::{catalog_provider_keys, model_catalog_entry, supported_models_for_provider};

/// Returns the replacement for a known deprecated model, scoped to `provider`.
///
/// Scoping avoids suggesting provider-specific replacements for providers
/// that happen to share a model ID. Shared by `validate_model_exists` and
/// `config_report` so both config paths give the same migration guidance.
pub(crate) fn deprecated_model_replacement(provider: &str, model: &str) -> Option<(&'static str, &'static str)> {
    if Provider::OpenAI.name_matches(provider) {
        vtcode_config::constants::models::openai::deprecated_model_replacement(model)
    } else if Provider::Meta.name_matches(provider) {
        vtcode_config::constants::models::meta::deprecated_model_replacement(model)
    } else {
        None
    }
}

/// Validate that the configured model exists in the generated model catalog.
pub fn validate_model_exists(provider: &str, model: &str) -> Result<()> {
    if provider.eq_ignore_ascii_case("copilot") || provider.eq_ignore_ascii_case("merge-gateway") {
        if model.trim().is_empty() {
            bail!("Model must not be empty for provider '{provider}'");
        }
        return Ok(());
    }

    if let Some(models) = supported_models_for_provider(provider) {
        if !models.contains(&model) {
            if let Some((replacement, reason)) = deprecated_model_replacement(provider, model) {
                bail!("{reason}. Update your config to use '{replacement}' or run /model to pick a current model.");
            }
            bail!("Model '{}' not found for provider '{}'. Available models: {}", model, provider, models.join(", "));
        }
        Ok(())
    } else {
        bail!(
            "Provider '{}' not recognized. Available providers: {}",
            provider,
            catalog_provider_keys().join(", ")
        );
    }
}

/// Get context window size for a model from the catalog.
fn catalog_model_context_window(provider: &str, model: &str) -> Result<Option<usize>> {
    Ok(model_catalog_entry(provider, model)
        .map(|entry| entry.context_window)
        .filter(|context_window| *context_window > 0))
}

/// Resolve the effective context window size for a model.
pub fn effective_model_context_window(provider: &str, model: &str) -> Result<Option<usize>> {
    if Provider::Anthropic.name_matches(provider) {
        return Ok(Some(crate::llm::providers::anthropic::capabilities::effective_context_size(model)));
    }

    catalog_model_context_window(provider, model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_catalog_contains_providers() {
        let providers = catalog_provider_keys();
        assert!(!providers.is_empty(), "Should expose generated providers");
        assert!(
            providers.contains(&"gemini") || providers.contains(&"openai"),
            "Should have at least one major provider"
        );
    }

    #[test]
    fn validates_known_model() {
        let result = validate_model_exists("google", "gemini-3.7-flash");
        assert!(result.is_ok(), "Should validate gemini-3.7-flash for google provider");
    }

    #[test]
    fn rejects_unknown_model() {
        let result = validate_model_exists("google", "model-does-not-exist");
        assert!(result.is_err(), "Should reject unknown model");
    }

    #[test]
    fn rejects_removed_meta_contributor_models_with_replacement() {
        for model in ["muse-spark-1.2-contributor", "muse-spark-1.3-contributor"] {
            let error = validate_model_exists("meta", model).expect_err("removed Contributor tier should be rejected");
            let message = error.to_string();
            assert!(message.contains("muse-spark-1.3"), "{model}: expected replacement, got: {message}");
            assert!(message.contains("December 16, 2026"), "{model}: expected removal date, got: {message}");
        }
        // Scoped to Meta: the same ID under OpenAI gets no Meta migration advice.
        let error = validate_model_exists("openai", "muse-spark-1.3-contributor")
            .expect_err("unknown model should be rejected");
        assert!(
            !error.to_string().contains("December 16, 2026"),
            "non-Meta provider should not get Meta deprecation advice: {error}"
        );
    }

    #[test]
    fn accepts_live_copilot_model_id() {
        let result = validate_model_exists("copilot", "gpt-5-codex");
        assert!(result.is_ok(), "Should accept live Copilot model ids");
    }

    #[test]
    fn accepts_arbitrary_merge_gateway_model_id() {
        let result = validate_model_exists("merge-gateway", "deepseek/deepseek-v4-pro");
        assert!(result.is_ok(), "Merge Gateway should accept valid explicit route ids");
    }

    #[test]
    fn rejects_unknown_provider() {
        let result = validate_model_exists("provider-does-not-exist", "some-model");
        assert!(result.is_err(), "Should reject unknown provider");
    }

    #[test]
    fn gets_context_window() {
        let result = effective_model_context_window("google", "gemini-3.7-flash");
        assert!(result.is_ok(), "Should get context window");

        let context = result.unwrap();
        assert!(context.is_some() && context.unwrap() > 0, "Should have positive context window");
    }

    #[test]
    fn anthropic_46_uses_effective_context_window() {
        let result = effective_model_context_window("anthropic", "claude-sonnet-5");
        assert_eq!(result.unwrap(), Some(1_000_000));
    }

    #[test]
    fn deprecated_openai_model_produces_actionable_error() {
        let error = validate_model_exists("openai", "gpt-5").expect_err("deprecated model should be rejected");
        assert!(
            error.to_string().contains("gpt-5.6-sol"),
            "expected actionable deprecation replacement, got: {error}"
        );
    }
}
