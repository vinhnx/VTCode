//! What each provider offers, by model.
//!
//! `Provider` itself lives in `vtcode-commons`; these methods need the model
//! catalog, so they are an extension trait here.

pub use vtcode_commons::provider::Provider;

use super::{ModelId, model_catalog_entry};
use crate::constants::models;
use crate::core::OpenAIServiceTier;

const GENERIC_REASONING_EFFORTS: &[&str] = &["low", "medium", "high"];

/// A provider's curated models.
struct ProviderModels {
    default: &'static str,
    supported: &'static [&'static str],
    /// Models that take a reasoning effort although the catalog does not list them.
    reasoning: &'static [&'static str],
}

const fn curated(
    default: &'static str,
    supported: &'static [&'static str],
    reasoning: &'static [&'static str],
) -> ProviderModels {
    ProviderModels { default, supported, reasoning }
}

const fn provider_models(provider: Provider) -> ProviderModels {
    use models::*;
    match provider {
        Provider::Gemini => curated(google::DEFAULT_MODEL, google::SUPPORTED_MODELS, google::REASONING_MODELS),
        Provider::OpenAI => curated(openai::DEFAULT_MODEL, openai::SUPPORTED_MODELS, openai::REASONING_MODELS),
        Provider::Anthropic => {
            curated(anthropic::DEFAULT_MODEL, anthropic::SUPPORTED_MODELS, anthropic::REASONING_MODELS)
        }
        Provider::Copilot => curated(copilot::DEFAULT_MODEL, copilot::SUPPORTED_MODELS, &[]),
        Provider::DeepSeek => curated(
            deepseek::DEFAULT_MODEL,
            deepseek::SUPPORTED_MODELS,
            &[deepseek::DEEPSEEK_FLASH, "deepseek-reasoner"],
        ),
        Provider::Meta => curated(meta::DEFAULT_MODEL, meta::SUPPORTED_MODELS, meta::REASONING_MODELS),
        Provider::OpenRouter => {
            curated(openrouter::DEFAULT_MODEL, openrouter::SUPPORTED_MODELS, openrouter::REASONING_MODELS)
        }
        Provider::Ollama => curated(ollama::DEFAULT_MODEL, ollama::SUPPORTED_MODELS, ollama::REASONING_LEVEL_MODELS),
        Provider::OllamaCloud => {
            curated(ollama::DEFAULT_CLOUD_MODEL, ollama::SUPPORTED_CLOUD_MODELS, ollama::REASONING_LEVEL_MODELS)
        }
        Provider::LmStudio => curated(lmstudio::DEFAULT_MODEL, lmstudio::SUPPORTED_MODELS, lmstudio::REASONING_MODELS),
        Provider::LlamaCpp => curated(llamacpp::DEFAULT_MODEL, llamacpp::SUPPORTED_MODELS, llamacpp::REASONING_MODELS),
        Provider::Moonshot => curated(moonshot::DEFAULT_MODEL, moonshot::SUPPORTED_MODELS, moonshot::REASONING_MODELS),
        Provider::ZAI => curated(zai::DEFAULT_MODEL, zai::SUPPORTED_MODELS, zai::REASONING_MODELS),
        Provider::Minimax => curated(minimax::DEFAULT_MODEL, minimax::SUPPORTED_MODELS, minimax::SUPPORTED_MODELS),
        Provider::MiMo => curated(mimo::DEFAULT_MODEL, mimo::SUPPORTED_MODELS, mimo::SUPPORTED_MODELS),
        Provider::Mistral => curated(mistral::DEFAULT_MODEL, mistral::SUPPORTED_MODELS, mistral::SUPPORTED_MODELS),
        Provider::HuggingFace => {
            curated(huggingface::DEFAULT_MODEL, huggingface::SUPPORTED_MODELS, huggingface::REASONING_MODELS)
        }
        Provider::Qwen => curated(qwen::DEFAULT_MODEL, qwen::SUPPORTED_MODELS, qwen::REASONING_MODELS),
        Provider::StepFun => curated(stepfun::DEFAULT_MODEL, stepfun::SUPPORTED_MODELS, stepfun::REASONING_MODELS),
        Provider::XAI => curated(xai::DEFAULT_MODEL, xai::SUPPORTED_MODELS, xai::REASONING_MODELS),
        Provider::NVIDIA => curated(nvidia::DEFAULT_MODEL, nvidia::SUPPORTED_MODELS, nvidia::REASONING_MODELS),
        Provider::MergeGateway => curated(merge_gateway::DEFAULT_MODEL, merge_gateway::SUPPORTED_MODELS, &[]),
        Provider::Vercel => curated(vercel::DEFAULT_MODEL, vercel::SUPPORTED_MODELS, &[]),
    }
}

/// Extension trait on `Provider` for model-specific queries.
pub trait ProviderModelSupport {
    /// The model VT Code picks for this provider.
    fn default_model(&self) -> &'static str;

    /// The models VT Code offers for this provider.
    fn supported_models(&self) -> &'static [&'static str];

    /// Determine if the provider/model exposes structured reasoning output.
    ///
    /// Catalog metadata is authoritative for curated models. Unknown routes
    /// follow [`Self::supports_reasoning_effort`], so custom endpoints work
    /// without a catalog entry.
    fn supports_reasoning(&self, model: &str) -> bool;

    /// Determine if the provider supports configurable reasoning effort for the model.
    fn supports_reasoning_effort(&self, model: &str) -> bool {
        !self.supported_reasoning_efforts(model).is_empty()
    }

    /// Exact effort levels accepted by the provider/model route.
    fn supported_reasoning_efforts(&self, model: &str) -> &'static [&'static str];

    /// Determine if the provider/model supports persistent reasoning mode
    /// (OpenAI `reasoning.experimental.persistent`, 24h deadline). Persistent
    /// is mutually exclusive with a fixed reasoning effort, so only models
    /// that explicitly advertise it may enter that mode.
    fn supports_persistent_reasoning(&self, model: &str) -> bool;

    /// Determine if the provider supports the `service_tier` request parameter.
    fn supports_service_tier(&self, model: &str) -> bool;

    /// Determine if the provider supports a specific `service_tier` value.
    /// `ultrafast` is a native-OpenAI-only tier: every other provider,
    /// including OpenAI-compatible gateways that omit it wire-side, reports
    /// false even when it accepts `flex`/`priority`.
    fn supports_service_tier_value(&self, model: &str, tier: OpenAIServiceTier) -> bool;
}

impl ProviderModelSupport for Provider {
    fn default_model(&self) -> &'static str {
        provider_models(*self).default
    }

    fn supported_models(&self) -> &'static [&'static str] {
        provider_models(*self).supported
    }

    fn supports_reasoning(&self, model: &str) -> bool {
        model_catalog_entry(self.name(), model)
            .map_or_else(|| self.supports_reasoning_effort(model), |entry| entry.reasoning)
    }

    fn supported_reasoning_efforts(&self, model: &str) -> &'static [&'static str] {
        // The catalog decides for the routes it knows, so a model that only
        // exposes structured reasoning never gets an effort payload.
        if let Some(entry) = model_catalog_entry(self.name(), model) {
            return entry.reasoning_efforts;
        }
        let takes_effort = match self {
            Provider::Moonshot => return models::moonshot::reasoning_efforts_for(model),
            Provider::Vercel => true,
            Provider::MergeGateway => models::merge_gateway::route_supports_reasoning(model),
            Provider::OpenRouter => {
                // Parsing first resolves a retired id to its successor.
                let known = model.parse::<ModelId>().map(|known| known.as_str());
                models::openrouter::REASONING_MODELS.contains(&known.as_deref().unwrap_or(model))
            }
            _ => provider_models(*self).reasoning.contains(&model),
        };
        if takes_effort { GENERIC_REASONING_EFFORTS } else { &[] }
    }

    fn supports_persistent_reasoning(&self, model: &str) -> bool {
        // Native OpenAI only: gateway and OpenRouter routes for a persistent-
        // capable model do not advertise the mode until their endpoints
        // confirm the experimental payload plus hosted `clock` tool.
        *self == Provider::OpenAI && models::openai::supports_persistent_reasoning(model)
    }

    fn supports_service_tier(&self, model: &str) -> bool {
        match self {
            Provider::OpenAI => models::openai::SERVICE_TIER_MODELS.contains(&model),
            Provider::MergeGateway => model.trim().starts_with("openai/"),
            Provider::Gemini | Provider::Anthropic | Provider::Copilot => false,
            // Every other provider speaks the OpenAI-compatible protocol, which accepts it.
            _ => true,
        }
    }

    fn supports_service_tier_value(&self, model: &str, tier: OpenAIServiceTier) -> bool {
        use models::openai::{GPT_6_1_SOL, GPT_6_2_ASTRA, GPT_6_2_SOL, GPT_6_ASTRA};
        match tier {
            OpenAIServiceTier::Ultrafast => {
                *self == Provider::OpenAI && [GPT_6_2_ASTRA, GPT_6_2_SOL, GPT_6_ASTRA, GPT_6_1_SOL].contains(&model)
            }
            _ => self.supports_service_tier(model),
        }
    }
}
