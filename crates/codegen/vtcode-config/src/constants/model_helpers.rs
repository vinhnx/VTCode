use super::models::{openai, openresponses};
use crate::models::{Provider, ProviderModelSupport};

/// Get supported models for a provider
pub fn supported_for(provider: &str) -> Option<&'static [&'static str]> {
    match provider {
        "codex" => Some(openai::SUPPORTED_MODELS),
        "openresponses" => Some(openresponses::SUPPORTED_MODELS),
        _ => provider.parse::<Provider>().ok().map(|provider| provider.supported_models()),
    }
}

/// Get default model for a provider
pub fn default_for(provider: &str) -> Option<&'static str> {
    match provider {
        "codex" => Some(openai::DEFAULT_MODEL),
        "openresponses" => Some(openresponses::DEFAULT_MODEL),
        _ => provider.parse::<Provider>().ok().map(|provider| provider.default_model()),
    }
}

/// Validate if a model is supported by a provider
pub fn is_valid(provider: &str, model: &str) -> bool {
    if provider.eq_ignore_ascii_case("merge-gateway") {
        return !model.trim().is_empty();
    }
    supported_for(provider).is_some_and(|list| list.contains(&model))
}
