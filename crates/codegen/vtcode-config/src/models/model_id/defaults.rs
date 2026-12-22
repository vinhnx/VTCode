use crate::models::Provider;

use super::ModelId;

impl ModelId {
    /// Get recommended fallback models in order of preference
    pub fn fallback_models() -> Vec<ModelId> {
        vec![
            ModelId::ClaudeSonnet56,
            ModelId::ClaudeOpus56,
            ModelId::GPT56Sol,
            ModelId::Gemini38Flash,
            ModelId::OpenAIGptOss20b,
            ModelId::ZaiGlm53,
        ]
    }

    /// Get the default orchestrator model (more capable)
    pub fn default_orchestrator() -> Self {
        ModelId::ClaudeSonnet56
    }

    /// Get provider-specific defaults for orchestrator
    pub fn default_orchestrator_for_provider(provider: Provider) -> Self {
        match provider {
            Provider::Gemini => ModelId::Gemini38Flash,
            Provider::OpenAI => ModelId::GPT56Sol,
            Provider::Anthropic => ModelId::ClaudeOpus56,
            Provider::Copilot => ModelId::CopilotAuto,
            Provider::Minimax => ModelId::MinimaxM3,
            Provider::MiMo => ModelId::MiMoV26Pro,
            Provider::Mistral => ModelId::MistralLarge3,
            Provider::DeepSeek => ModelId::DeepSeekFlash,
            Provider::Meta => ModelId::MetaMuseSpark13,
            Provider::HuggingFace => ModelId::Custom(
                "huggingface".to_string(),
                crate::constants::models::huggingface::DEFAULT_MODEL.to_string(),
            ),
            Provider::Moonshot => ModelId::MoonshotKimiK3,
            Provider::OpenRouter => ModelId::OpenRouterXiaomiMimoV26Pro,
            Provider::Ollama => ModelId::OllamaInkling2Mini,
            Provider::OllamaCloud => ModelId::OllamaInkling2SmallCloud,
            Provider::LmStudio => {
                ModelId::Custom("lmstudio".to_string(), crate::constants::models::lmstudio::DEFAULT_MODEL.to_string())
            }
            Provider::LlamaCpp => ModelId::LlamaCppInkling2Mini,
            Provider::ZAI => ModelId::ZaiGlm54,
            Provider::OpenCodeZen => ModelId::Custom(
                "opencode-zen".to_string(),
                crate::constants::models::opencode_zen::DEFAULT_MODEL.to_string(),
            ),
            Provider::OpenCodeGo => ModelId::OpenCodeGoMinimaxM3,
            Provider::Qwen => {
                ModelId::Custom("qwen".to_string(), crate::constants::models::qwen::DEFAULT_MODEL.to_string())
            }
            Provider::StepFun => ModelId::StepFun5,
            Provider::Evolink => ModelId::EvolinkGpt56,
            Provider::XAI => ModelId::XaiGrok47,
            Provider::NVIDIA => ModelId::NvidiaNemotron3Ultra550bA55b,
            Provider::MergeGateway => ModelId::MergeGatewayDefaultRouting,
            Provider::Vercel => ModelId::VercelAnthropicClaudeSonnet5,
            Provider::Poolside => ModelId::Custom("poolside".to_string(), String::new()),
        }
    }

    /// Get provider-specific defaults for single agent
    pub fn default_single_for_provider(provider: Provider) -> Self {
        match provider {
            Provider::Gemini => ModelId::Gemini38Flash,
            Provider::OpenAI => ModelId::GPT56Sol,
            Provider::Anthropic => ModelId::ClaudeSonnet5,
            Provider::Copilot => ModelId::CopilotAuto,
            Provider::Minimax => ModelId::MinimaxM3,
            Provider::MiMo => ModelId::MiMoV26Pro,
            Provider::Mistral => ModelId::MistralLarge3,
            Provider::DeepSeek => ModelId::DeepSeekFlash,
            Provider::Meta => ModelId::MetaMuseSpark13,
            Provider::HuggingFace => ModelId::Custom(
                "huggingface".to_string(),
                crate::constants::models::huggingface::DEFAULT_MODEL.to_string(),
            ),
            Provider::Moonshot => ModelId::MoonshotKimiK3,
            Provider::OpenRouter => ModelId::OpenRouterXiaomiMimoV26Pro,
            Provider::Ollama => ModelId::OllamaInkling2Mini,
            Provider::OllamaCloud => ModelId::OllamaInkling2SmallCloud,
            Provider::LmStudio => {
                ModelId::Custom("lmstudio".to_string(), crate::constants::models::lmstudio::DEFAULT_MODEL.to_string())
            }
            Provider::LlamaCpp => ModelId::LlamaCppInkling2Mini,
            Provider::ZAI => ModelId::ZaiGlm54,
            Provider::OpenCodeZen => ModelId::Custom(
                "opencode-zen".to_string(),
                crate::constants::models::opencode_zen::DEFAULT_MODEL.to_string(),
            ),
            Provider::OpenCodeGo => ModelId::OpenCodeGoMinimaxM3,
            Provider::Qwen => {
                ModelId::Custom("qwen".to_string(), crate::constants::models::qwen::DEFAULT_MODEL.to_string())
            }
            Provider::StepFun => ModelId::StepFun5,
            Provider::Evolink => ModelId::EvolinkGpt56,
            Provider::XAI => ModelId::XaiGrok47,
            Provider::NVIDIA => ModelId::NvidiaNemotron3Ultra550bA55b,
            Provider::MergeGateway => ModelId::MergeGatewayDefaultRouting,
            Provider::Vercel => ModelId::VercelAnthropicClaudeSonnet5,
            Provider::Poolside => ModelId::Custom("poolside".to_string(), String::new()),
        }
    }
}
