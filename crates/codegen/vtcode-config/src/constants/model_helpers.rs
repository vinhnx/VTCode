use super::models;

/// Get supported models for a provider
pub fn supported_for(provider: &str) -> Option<&'static [&'static str]> {
    match provider {
        "google" | "gemini" => Some(models::google::SUPPORTED_MODELS),
        "openai" | "codex" => Some(models::openai::SUPPORTED_MODELS),
        "openresponses" => Some(models::openresponses::SUPPORTED_MODELS),
        "anthropic" => Some(models::anthropic::SUPPORTED_MODELS),
        "copilot" => Some(models::copilot::SUPPORTED_MODELS),
        "mimo" => Some(models::mimo::SUPPORTED_MODELS),
        "minimax" => Some(models::minimax::SUPPORTED_MODELS),
        "mistral" => Some(models::mistral::SUPPORTED_MODELS),
        "huggingface" => Some(models::huggingface::SUPPORTED_MODELS),
        "deepseek" => Some(models::deepseek::SUPPORTED_MODELS),
        "openrouter" => Some(models::openrouter::SUPPORTED_MODELS),
        "moonshot" => Some(models::moonshot::SUPPORTED_MODELS),
        "zai" => Some(models::zai::SUPPORTED_MODELS),
        "opencode-zen" => Some(models::opencode_zen::CONFIGURED_MODELS),
        "opencode-go" => Some(models::opencode_go::CONFIGURED_MODELS),
        "llamacpp" => Some(models::llamacpp::SUPPORTED_MODELS),
        "lmstudio" => Some(models::lmstudio::SUPPORTED_MODELS),
        "ollama" => Some(models::ollama::SUPPORTED_MODELS),
        "ollama-cloud" => Some(models::ollama::SUPPORTED_CLOUD_MODELS),
        "qwen" => Some(models::qwen::SUPPORTED_MODELS),
        "stepfun" => Some(models::stepfun::SUPPORTED_MODELS),
        "evolink" => Some(models::evolink::SUPPORTED_MODELS),
        "poolside" => Some(models::poolside::SUPPORTED_MODELS),
        "xai" => Some(models::xai::SUPPORTED_MODELS),
        "nvidia" => Some(models::nvidia::SUPPORTED_MODELS),
        "merge-gateway" => Some(models::merge_gateway::SUPPORTED_MODELS),
        "vercel" | "vercel-ai-gateway" | "ai-gateway" => Some(models::vercel::SUPPORTED_MODELS),
        "meta" | "meta-ai" => Some(models::meta::SUPPORTED_MODELS),
        _ => None,
    }
}

/// Get default model for a provider
pub fn default_for(provider: &str) -> Option<&'static str> {
    match provider {
        "google" | "gemini" => Some(models::google::DEFAULT_MODEL),
        "openai" | "codex" => Some(models::openai::DEFAULT_MODEL),
        "openresponses" => Some(models::openresponses::DEFAULT_MODEL),
        "anthropic" => Some(models::anthropic::DEFAULT_MODEL),
        "copilot" => Some(models::copilot::DEFAULT_MODEL),
        "mimo" => Some(models::mimo::DEFAULT_MODEL),
        "minimax" => Some(models::minimax::DEFAULT_MODEL),
        "mistral" => Some(models::mistral::DEFAULT_MODEL),
        "huggingface" => Some(models::huggingface::DEFAULT_MODEL),
        "deepseek" => Some(models::deepseek::DEFAULT_MODEL),
        "openrouter" => Some(models::openrouter::DEFAULT_MODEL),
        "moonshot" => Some(models::moonshot::DEFAULT_MODEL),
        "zai" => Some(models::zai::DEFAULT_MODEL),
        "opencode-zen" => Some(models::opencode_zen::DEFAULT_MODEL),
        "opencode-go" => Some(models::opencode_go::DEFAULT_MODEL),
        "llamacpp" => Some(models::llamacpp::DEFAULT_MODEL),
        "lmstudio" => Some(models::lmstudio::DEFAULT_MODEL),
        "ollama" => Some(models::ollama::DEFAULT_MODEL),
        "ollama-cloud" => Some(models::ollama::DEFAULT_CLOUD_MODEL),
        "qwen" => Some(models::qwen::DEFAULT_MODEL),
        "stepfun" => Some(models::stepfun::DEFAULT_MODEL),
        "evolink" => Some(models::evolink::DEFAULT_MODEL),
        "poolside" => Some(models::poolside::DEFAULT_MODEL),
        "xai" => Some(models::xai::DEFAULT_MODEL),
        "nvidia" => Some(models::nvidia::DEFAULT_MODEL),
        "merge-gateway" => Some(models::merge_gateway::DEFAULT_MODEL),
        "vercel" | "vercel-ai-gateway" | "ai-gateway" => Some(models::vercel::DEFAULT_MODEL),
        "meta" | "meta-ai" => Some(models::meta::DEFAULT_MODEL),
        _ => None,
    }
}

/// Validate if a model is supported by a provider
pub fn is_valid(provider: &str, model: &str) -> bool {
    if provider.eq_ignore_ascii_case("merge-gateway") {
        return !model.trim().is_empty();
    }
    supported_for(provider).map(|list| list.contains(&model)).unwrap_or(false)
}
