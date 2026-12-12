use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::str::FromStr;

use crate::core::{CustomProviderConfig, ProviderOverrideConfig};
use crate::models::Provider;
use hashbrown::HashSet;

use super::ModelId;

impl ModelId {
    /// Return the OpenRouter vendor slug when this identifier maps to a marketplace listing
    pub fn openrouter_vendor(&self) -> Option<&'static str> {
        self.openrouter_metadata().map(|meta| meta.vendor)
    }

    /// Get all available models as a vector
    pub fn all_models() -> Vec<ModelId> {
        let mut models = vec![
            // Gemini models
            ModelId::Gemini38Flash,
            ModelId::Gemini4Argon,
            ModelId::Gemini4Carbon,
            ModelId::Gemini4Neon,
            ModelId::Gemini4Hydrogen,
            // OpenAI models
            ModelId::GPT63Astra,
            ModelId::GPT62Astra,
            ModelId::GPT62Sol,
            ModelId::GPT6Astra,
            ModelId::GPT6Sol,
            ModelId::GPT61Sol,
            ModelId::GPT61Terra,
            ModelId::GPT6Luna,
            ModelId::GPT56Sol,
            ModelId::GPT56Terra,
            ModelId::GPT56Luna,
            ModelId::OpenAIGptOss20b,
            ModelId::OpenAIGptOss120b,
            // Anthropic models
            ModelId::ClaudeSonnet5,
            ModelId::ClaudeSonnet55,
            ModelId::ClaudeHaiku55,
            ModelId::ClaudeFable5,
            ModelId::ClaudeFable51,
            ModelId::ClaudeFable52,
            ModelId::ClaudeOpus5,
            ModelId::ClaudeOpus55,
            ModelId::CopilotAuto,
            ModelId::CopilotGPT52Codex,
            ModelId::CopilotGPT51CodexMax,
            ModelId::CopilotGPT54,
            ModelId::CopilotGPT54Mini,
            // DeepSeek models
            ModelId::DeepSeekFlash,
            // Official Meta AI models (kept before marketplace entries)
            ModelId::MetaMuseSpark13,
            ModelId::MetaMuseWonder10,
            ModelId::MetaMuseWonderFull10,
            ModelId::MetaMuseEmber11,
            ModelId::MetaMuseEmber10,
            // NVIDIA NIM models
            ModelId::NvidiaNemotron3Ultra550bA55b,
            ModelId::NvidiaNemotron3Super120bA12b,
            ModelId::NvidiaNemotron3Nano30bA3b,
            // Merge Gateway routes
            ModelId::MergeGatewayDefaultRouting,
            ModelId::MergeGatewayOpenAIGpt63Astra,
            ModelId::MergeGatewayOpenAIGpt62Astra,
            ModelId::MergeGatewayOpenAIGpt62Sol,
            ModelId::MergeGatewayAnthropicClaudeOpus5,
            ModelId::MergeGatewayAnthropicClaudeOpus55,
            ModelId::MergeGatewayAnthropicClaudeSonnet5,
            ModelId::MergeGatewayAnthropicClaudeSonnet55,
            ModelId::MergeGatewayXaiGrok46,
            ModelId::MergeGatewayXaiGrok47,
            ModelId::MergeGatewayMinimaxH3,
            ModelId::MergeGatewayMinimaxM31Flash,
            ModelId::MergeGatewayMoonshotKimiK3,
            ModelId::MergeGatewayMoonshotKimiK31Pro,
            ModelId::MergeGatewayThinkingMachinesInkling,
            ModelId::MergeGatewayZaiGlm53Flash,
            ModelId::MergeGatewayZaiGlm53Flashx,
            ModelId::MergeGatewayOpenAIGpt56Luna,
            ModelId::MergeGatewayOpenAIGpt56Sol,
            ModelId::MergeGatewayOpenAIGpt56Terra,
            ModelId::MergeGatewayGoogleGemini38Flash,
            ModelId::MergeGatewayGoogleGemini4Argon,
            ModelId::MergeGatewayGoogleGemini4Carbon,
            ModelId::MergeGatewayGoogleGemini4Neon,
            ModelId::MergeGatewayGoogleGemini4Hydrogen,
            ModelId::MergeGatewayAnthropicClaudeHaiku4520251001,
            ModelId::MergeGatewayAnthropicClaudeHaiku55,
            ModelId::MergeGatewayAnthropicClaudeFable51,
            ModelId::MergeGatewayAnthropicClaudeFable52,
            ModelId::MergeGatewayDeepseekFlash,
            ModelId::MergeGatewayOpenAIGpt6Astra,
            ModelId::MergeGatewayOpenAIGpt6Sol,
            ModelId::MergeGatewayOpenAIGpt61Sol,
            ModelId::MergeGatewayOpenAIGpt61Terra,
            ModelId::MergeGatewayOpenAIGpt6Luna,
            ModelId::MergeGatewayXiaomimimoMimoV26Pro,
            ModelId::MergeGatewayXiaomimimoMimoV26Flash,
            ModelId::MergeGatewayMistralLarge4,
            ModelId::MergeGatewayMetaMuseSparkOpen,
            // Mistral models
            ModelId::MistralLarge3,
            ModelId::MistralLarge4,
            // Z.AI models
            ModelId::ZaiGlm53,
            ModelId::ZaiGlm53Flash,
            ModelId::ZaiGlm53Flashx,
            ModelId::ZaiGlm54,
            // MiMo models
            ModelId::MiMoV26Pro,
            ModelId::MiMoV26Flash,
            ModelId::MiMoV26ProUltraspeed,
            // Moonshot models
            ModelId::MoonshotKimiK31Pro,
            ModelId::MoonshotKimiK3,
            // OpenCode Zen models
            // OpenCode Go models
            ModelId::OpenCodeGoGlm53,
            ModelId::OpenCodeGoGpt56Luna,
            ModelId::OpenCodeGoKimiK3,
            ModelId::OpenCodeGoMinimaxM3,
            // Ollama models
            ModelId::OllamaGptOss20b,
            ModelId::OllamaGptOss20bCloud,
            ModelId::OllamaGptOss120bCloud,
            ModelId::OllamaGlm53Cloud,
            ModelId::OllamaGlm53FlashCloud,
            ModelId::OllamaMinimaxM3Cloud,
            ModelId::OllamaMinimaxM31FlashCloud,
            ModelId::OllamaMistralLarge4Cloud,
            ModelId::OllamaMuseSparkOpenCloud,
            ModelId::OllamaDeepSeekV41FlashCloud,
            ModelId::OllamaKimiK3Cloud,
            ModelId::OllamaQwen435bA3b,
            ModelId::OllamaQwen3827b,
            ModelId::OllamaGemma4E4b,
            ModelId::OllamaGemma426bA4b,
            ModelId::OllamaInkling2Mini,
            ModelId::OllamaInkling2SmallCloud,
            // llama.cpp models
            ModelId::LlamaCppQwen435bA3b,
            ModelId::LlamaCppQwen3827b,
            ModelId::LlamaCppGemma426bA4b,
            ModelId::LlamaCppGemma4E4b,
            ModelId::LlamaCppGptOss20b,
            ModelId::LlamaCppInkling2Mini,
            // MiniMax models
            ModelId::MinimaxM4,
            ModelId::MinimaxM3,
            ModelId::MinimaxM31Flash,
            // Hugging Face models
            ModelId::HuggingFaceOpenAIGptOss20b,
            ModelId::HuggingFaceOpenAIGptOss120b,
            ModelId::HuggingFaceGlm53FlashTogether,
            ModelId::HuggingFaceGlm53Together,
            ModelId::HuggingFaceKimiK3Together,
            ModelId::HuggingFaceMinimaxM3Novita,
            ModelId::HuggingFaceMuseSparkOpenBaseten,
            ModelId::StepFun5,
            ModelId::EvolinkGpt56,
            ModelId::EvolinkGpt56Sol,
            ModelId::EvolinkGemini37Flash,
            ModelId::EvolinkMinimaxM3,
            ModelId::EvolinkClaudeSonnet5,
            ModelId::EvolinkClaudeOpus5,
            ModelId::EvolinkClaudeOpus55,
            ModelId::OpenRouterMoonshotaiKimiK3,
            ModelId::OpenRouterZaiGlm53Flash,
            ModelId::OpenRouterZaiGlm53Flashx,
            // xAI models
            ModelId::XaiGrok46,
            ModelId::XaiGrok47,
            // Vercel AI Gateway models
            ModelId::VercelAnthropicClaudeSonnet5,
            ModelId::VercelAnthropicClaudeOpus5,
            ModelId::VercelAnthropicClaudeOpus55,
            ModelId::VercelAnthropicClaudeHaiku45,
            ModelId::VercelOpenAiGpt56Sol,
            ModelId::VercelOpenAiGpt6Astra,
            ModelId::VercelOpenAiGpt56Luna,
            ModelId::VercelOpenAiGpt6Sol,
            ModelId::VercelOpenAiGpt6Luna,
            ModelId::VercelGoogleGemini38Flash,
            ModelId::VercelDeepseekFlash,
            ModelId::VercelMoonshotaiKimiK3,
            ModelId::VercelMinimaxM3,
            ModelId::VercelSpacexaiGrok47,
        ];
        models.extend(Self::openrouter_models());
        let mut seen = HashSet::new();
        models.retain(|model| seen.insert(model.clone()));
        models
    }

    /// Get all models for a specific provider
    pub fn models_for_provider(provider: Provider) -> Vec<ModelId> {
        Self::all_models()
            .into_iter()
            .filter(|model| model.provider() == provider)
            .collect()
    }

    /// Return all models including user-defined overrides from config.
    ///
    /// Merges the hardcoded model list with custom models defined in
    /// `[providers.<name>]` config sections. Custom models are appended
    /// as `ModelId::Custom` variants keyed by provider name.
    pub fn all_models_with_overrides(overrides: &BTreeMap<String, ProviderOverrideConfig>) -> Vec<ModelId> {
        let mut models = Self::all_models();
        for (provider_key, config) in overrides {
            for model_name in &config.models {
                let trimmed = model_name.trim().to_string();
                if !trimmed.is_empty() {
                    models.push(ModelId::Custom(provider_key.clone(), trimmed));
                }
            }
        }
        models
    }

    /// Get all models for a specific provider, including user-defined overrides.
    pub fn models_for_provider_with_overrides(
        provider: Provider,
        overrides: &BTreeMap<String, ProviderOverrideConfig>,
    ) -> Vec<ModelId> {
        Self::all_models_with_overrides(overrides)
            .into_iter()
            .filter(|model| model.provider() == provider)
            .collect()
    }

    /// Resolve a model identifier against a configuration, falling back to
    /// [`ModelId::from_str`].
    ///
    /// Models declared under the active provider in `[providers.<name>]`
    /// overrides or by a `[[custom_providers]]` profile are represented as
    /// [`ModelId::Custom`]. Matching is scoped to the active provider to avoid
    /// mis-routing a model ID shared across providers, mirroring the catalog
    /// and custom-provider branches of the subagent resolution path.
    ///
    /// An active-provider declaration is authoritative when the catalog would
    /// attribute the same slug to a *different* provider — for example a custom
    /// gateway serving `gpt-5.6-sol`, a setup shown in `docs/config/models.md`.
    /// Catalog identity is still preferred for a declaration under the model's
    /// own provider, so no catalog metadata is lost there. Local-provider
    /// pass-through (arbitrary Ollama/llama.cpp IDs) is intentionally not
    /// handled here.
    pub fn from_config(
        model: &str,
        provider: &str,
        provider_overrides: &BTreeMap<String, ProviderOverrideConfig>,
        custom_providers: &[CustomProviderConfig],
    ) -> Result<Self, crate::models::ModelParseError> {
        let trimmed = model.trim();
        let hinted_provider = provider.trim().parse::<Provider>().ok();
        let declared =
            Self::declared_custom_model(trimmed, provider, hinted_provider, provider_overrides, custom_providers);
        let catalog = Self::from_str(trimmed).ok();

        if let Some(declared) = &declared
            && catalog.as_ref().is_none_or(|parsed| Some(parsed.provider()) != hinted_provider)
        {
            return Ok(declared.clone());
        }
        if let Some(parsed) = catalog {
            return Ok(parsed);
        }
        if let Some(declared) = declared {
            return Ok(declared);
        }
        Self::from_str(trimmed)
    }

    /// Find a model explicitly declared by the active provider, keeping the
    /// same scoped matching rules as the resolution paths elsewhere.
    fn declared_custom_model(
        trimmed: &str,
        provider: &str,
        hinted_provider: Option<Provider>,
        provider_overrides: &BTreeMap<String, ProviderOverrideConfig>,
        custom_providers: &[CustomProviderConfig],
    ) -> Option<Self> {
        for (provider_key, override_cfg) in provider_overrides {
            let matches_hint = match hinted_provider {
                Some(active) => provider_key.parse::<Provider>().ok() == Some(active),
                None => provider_key.eq_ignore_ascii_case(provider.trim()),
            };
            if matches_hint && override_cfg.models.iter().any(|candidate| candidate.trim() == trimmed) {
                return Some(ModelId::Custom(provider_key.clone(), trimmed.to_owned()));
            }
        }
        for custom in custom_providers {
            if custom.name.eq_ignore_ascii_case(provider.trim())
                && custom.effective_models().iter().any(|candidate| candidate == trimmed)
            {
                return Some(ModelId::Custom(custom.name.to_lowercase(), trimmed.to_owned()));
            }
        }
        None
    }

    /// Newest top-tier model for a provider, resolved from the compiled catalog.
    ///
    /// Candidates sort by [`ModelId::generation_sort_key`] (newest first),
    /// then by within-generation tier rank, then (stable) catalog order.
    /// This keeps runtime defaults on SOTA without pinned per-generation
    /// constants: adding a newer top-tier model moves the default
    /// automatically, and a same-generation flagship tier (Anthropic Opus)
    /// wins over its sibling tiers instead of falling back to catalog order.
    /// Providers without a top-tier entry (local engines, niche vendors)
    /// return `None` so callers fall back to their curated `DEFAULT_MODEL`.
    pub fn latest_flagship(provider: Provider) -> Option<Self> {
        let mut candidates: Vec<Self> = Self::all_models()
            .into_iter()
            .filter(|model| model.provider() == provider && model.is_top_tier())
            .collect();
        candidates.sort_by_key(|model| (model.generation_sort_key(), Reverse(flagship_tier_rank(model))));
        candidates.into_iter().next()
    }
}

/// Within-generation tier rank for flagship selection. Only families with a
/// same-generation tier ladder need a rank today (Anthropic Claude: Opus is
/// the flagship tier, ahead of Fable and Sonnet); every other model ranks 0
/// and keeps the historical stable catalog-order tie-break.
fn flagship_tier_rank(model: &ModelId) -> u8 {
    match model {
        ModelId::ClaudeOpus5 | ModelId::ClaudeOpus55 => 40,
        ModelId::ClaudeFable5 | ModelId::ClaudeFable51 | ModelId::ClaudeFable52 => 30,
        ModelId::ClaudeSonnet5 | ModelId::ClaudeSonnet55 => 20,
        ModelId::ClaudeHaiku55 => 10,
        _ => 0,
    }
}
