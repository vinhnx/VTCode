use std::cmp::Reverse;

use crate::models::ProviderModelSupport;

use super::ModelId;

mod capability_generated {
    include!(concat!(env!("OUT_DIR"), "/model_capabilities.rs"));
}

/// Catalog metadata generated from `docs/models.json`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelPricing {
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelCatalogEntry {
    pub(crate) provider: &'static str,
    id: &'static str,
    pub display_name: &'static str,
    pub description: &'static str,
    pub context_window: usize,
    max_output_tokens: Option<usize>,
    pub reasoning: bool,
    pub reasoning_efforts: &'static [&'static str],
    pub is_pro: bool,
    pub lightweight_model: Option<&'static str>,
    pub tool_call: bool,
    pub vision: bool,
    pub input_modalities: &'static [&'static str],
    pub caching: bool,
    pub structured_output: bool,
    pub supports_sampling: bool,
    pub supports_logprobs: bool,
    pub prompt_cache_ttl: Option<&'static str>,
    pub prompt_contract: Option<&'static str>,
    pub pricing: ModelPricing,
}

impl ModelCatalogEntry {
    /// The model's documented output-token ceiling, when the catalog has one.
    #[must_use]
    pub fn max_output_tokens(&self) -> Option<usize> {
        self.max_output_tokens
    }
}

fn catalog_provider_key(provider: &str) -> &str {
    if provider.eq_ignore_ascii_case("google") || provider.eq_ignore_ascii_case("gemini") {
        "gemini"
    } else if provider.eq_ignore_ascii_case("openai") {
        "openai"
    } else if provider.eq_ignore_ascii_case("anthropic") {
        "anthropic"
    } else if provider.eq_ignore_ascii_case("deepseek") {
        "deepseek"
    } else if provider.eq_ignore_ascii_case("meta") || provider.eq_ignore_ascii_case("meta-ai") {
        "meta"
    } else if provider.eq_ignore_ascii_case("openrouter") {
        "openrouter"
    } else if provider.eq_ignore_ascii_case("ollama") {
        "ollama"
    } else if provider.eq_ignore_ascii_case("lmstudio")
        || provider.eq_ignore_ascii_case("lm-studio")
        || provider.eq_ignore_ascii_case("lm_studio")
    {
        "lmstudio"
    } else if provider.eq_ignore_ascii_case("llamacpp")
        || provider.eq_ignore_ascii_case("llama.cpp")
        || provider.eq_ignore_ascii_case("llama-cpp")
        || provider.eq_ignore_ascii_case("llama_cpp")
        || provider.eq_ignore_ascii_case("llama.app")
        || provider.eq_ignore_ascii_case("llama-app")
    {
        "llamacpp"
    } else if provider.eq_ignore_ascii_case("moonshot") {
        "moonshot"
    } else if provider.eq_ignore_ascii_case("zai") {
        "zai"
    } else if provider.eq_ignore_ascii_case("minimax") {
        "minimax"
    } else if provider.eq_ignore_ascii_case("huggingface") {
        "huggingface"
    } else if provider.eq_ignore_ascii_case("stepfun") {
        "stepfun"
    } else if provider.eq_ignore_ascii_case("evolink") {
        "evolink"
    } else if provider.eq_ignore_ascii_case("poolside") {
        "poolside"
    } else if provider.eq_ignore_ascii_case("xai") {
        "xai"
    } else if provider.eq_ignore_ascii_case("nvidia") {
        "nvidia"
    } else if provider.eq_ignore_ascii_case("merge-gateway") {
        "merge-gateway"
    } else if provider.eq_ignore_ascii_case("vercel") || provider.eq_ignore_ascii_case("vercel-ai-gateway") {
        "vercel"
    } else {
        provider
    }
}

fn catalog_lookup_id<'a>(provider: &str, id: &'a str) -> &'a str {
    let provider_key = catalog_provider_key(provider);
    if provider_key == "evolink"
        && let Some((prefix, model_id)) = id.split_once('/')
        && prefix.eq_ignore_ascii_case(provider_key)
    {
        // Evolink namespaces its ModelId values to avoid collisions with
        // first-class providers, while its catalog stores the upstream model
        // id that the gateway receives (for example, `deepseek-v4-pro`).
        return model_id;
    }
    id
}

fn generated_catalog_entry(provider: &str, id: &str) -> Option<ModelCatalogEntry> {
    let provider_key = catalog_provider_key(provider);
    let lookup_id = catalog_lookup_id(provider_key, id);
    // Exact match wins so gateway providers that store prefixed IDs
    // (`merge-gateway`/`vercel` keep `openai/gpt-5.6-luna`) keep working.
    // Fall back to stripping a provider-prefixed request model
    // (`openai/gpt-5.6-luna` on provider `openai` stores `gpt-5.6-luna`).
    // The strip is provider-scoped (prefix must equal the provider key) so an
    // unrelated prefix (`other-org/gpt-5.6-luna`) does not resolve to the bare
    // model's capabilities. Without this, reasoning-effort and context
    // lookups miss and the harness omits the effort with an empty
    // `supported:` diagnostic.
    let entry = capability_generated::metadata_for(provider_key, lookup_id).or_else(|| {
        lookup_id
            .split_once('/')
            .filter(|(prefix, _)| prefix.eq_ignore_ascii_case(provider_key))
            .and_then(|(_, rest)| capability_generated::metadata_for(provider_key, rest))
    });
    entry.map(|entry| ModelCatalogEntry {
        provider: entry.provider,
        id: entry.id,
        display_name: entry.display_name,
        description: entry.description,
        context_window: entry.context_window,
        max_output_tokens: entry.max_output_tokens,
        reasoning: entry.reasoning,
        reasoning_efforts: entry.reasoning_efforts,
        is_pro: entry.is_pro,
        lightweight_model: entry.lightweight_model,
        tool_call: entry.tool_call,
        vision: entry.vision,
        input_modalities: entry.input_modalities,
        caching: entry.caching,
        structured_output: entry.structured_output,
        supports_sampling: entry.supports_sampling,
        supports_logprobs: entry.supports_logprobs,
        prompt_cache_ttl: entry.prompt_cache_ttl,
        prompt_contract: entry.prompt_contract,
        pricing: ModelPricing {
            input: entry.pricing.input,
            output: entry.pricing.output,
            cache_read: entry.pricing.cache_read,
            cache_write: entry.pricing.cache_write,
        },
    })
}

pub fn model_catalog_entry(provider: &str, id: &str) -> Option<ModelCatalogEntry> {
    generated_catalog_entry(provider, id)
}

pub fn supported_models_for_provider(provider: &str) -> Option<&'static [&'static str]> {
    capability_generated::models_for_provider(catalog_provider_key(provider))
}

pub fn catalog_provider_keys() -> &'static [&'static str] {
    capability_generated::PROVIDERS
}

/// Numeric components of a generation string, e.g. `v2.6` -> `[2, 6]`.
fn generation_components(generation: &str) -> Vec<u64> {
    let mut components = Vec::new();
    let mut digits = String::new();
    for character in generation.chars() {
        if character.is_ascii_digit() {
            digits.push(character);
        } else if !digits.is_empty() {
            components.push(digits.parse().unwrap_or_default());
            digits.clear();
        }
    }
    if !digits.is_empty() {
        components.push(digits.parse().unwrap_or_default());
    }
    components
}

impl ModelId {
    fn generated_capabilities(&self) -> Option<ModelCatalogEntry> {
        // Custom routes keep their declared key: an arbitrary custom provider
        // must not inherit another provider's catalog entry just because the
        // model slug happens to match one there.
        generated_catalog_entry(self.provider_key(), &self.as_str())
    }

    /// Preferred built-in lightweight sibling or lower-tier fallback for this model.
    pub fn preferred_lightweight_variant(&self) -> Option<Self> {
        let target_id = self.generated_capabilities()?.lightweight_model?;
        Self::all_models().into_iter().find(|candidate| {
            candidate != self && candidate.provider() == self.provider() && candidate.as_str() == target_id
        })
    }

    /// Attempt to find a non-reasoning variant for this model.
    pub fn non_reasoning_variant(&self) -> Option<Self> {
        if let Some(meta) = self.openrouter_metadata() {
            if !meta.reasoning {
                return None;
            }

            let vendor = meta.vendor;
            let mut candidates: Vec<Self> = Self::openrouter_vendor_groups()
                .into_iter()
                .find(|(candidate_vendor, _)| *candidate_vendor == vendor)
                .map(|(_, models)| {
                    models
                        .iter()
                        .filter(|&candidate| candidate != self)
                        .filter(|&candidate| {
                            candidate.openrouter_metadata().map(|other| !other.reasoning).unwrap_or(false)
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();

            if candidates.is_empty() {
                return None;
            }

            candidates.sort_by_key(|candidate| {
                candidate
                    .openrouter_metadata()
                    .map(|data| (!data.efficient, data.display))
                    .unwrap_or((true, ""))
            });

            return candidates.into_iter().next();
        }

        self.preferred_lightweight_variant()
            .filter(|candidate| !candidate.is_reasoning_variant())
    }

    /// Check if this is a "flash" variant (optimized for speed)
    pub fn is_flash_variant(&self) -> bool {
        matches!(
            self,
            ModelId::Gemini38Flash
                | ModelId::MergeGatewayGoogleGemini38Flash
                | ModelId::VercelGoogleGemini38Flash
                | ModelId::VercelDeepseekFlash
                | ModelId::VercelOpenAiGpt56Luna
                | ModelId::VercelAnthropicClaudeHaiku45
                | ModelId::ClaudeHaiku55
                | ModelId::MergeGatewayAnthropicClaudeHaiku4520251001
                | ModelId::MergeGatewayAnthropicClaudeHaiku55
                | ModelId::MergeGatewayDeepseekFlash
                | ModelId::DeepSeekFlash
                | ModelId::OllamaDeepSeekV41FlashCloud
                | ModelId::ZaiGlm53Flash
                | ModelId::ZaiGlm53Flashx
                | ModelId::OllamaGlm53FlashCloud
                | ModelId::OllamaMinimaxM31FlashCloud
                | ModelId::MergeGatewayZaiGlm53Flash
                | ModelId::MergeGatewayZaiGlm53Flashx
                | ModelId::HuggingFaceGlm53FlashTogether
                | ModelId::MiMoV26Flash
                | ModelId::MergeGatewayXiaomimimoMimoV26Flash
                | ModelId::MinimaxM31Flash
                | ModelId::MergeGatewayMinimaxM31Flash
                | ModelId::OpenRouterMinimaxM31FlashFree
        )
    }

    /// Check if this is a "pro" variant (optimized for capability)
    pub fn is_pro_variant(&self) -> bool {
        self.generated_capabilities().is_some_and(|entry| entry.is_pro)
    }

    /// Check if this is an optimized/efficient variant
    pub fn is_efficient_variant(&self) -> bool {
        if let Some(meta) = self.openrouter_metadata() {
            return meta.efficient;
        }
        matches!(
            self,
            ModelId::Gemini38Flash
                | ModelId::MergeGatewayGoogleGemini38Flash
                | ModelId::Gemini4Neon
                | ModelId::Gemini4Hydrogen
                | ModelId::MergeGatewayGoogleGemini4Neon
                | ModelId::MergeGatewayGoogleGemini4Hydrogen
                | ModelId::GPT56Luna
                | ModelId::GPT6Luna
                | ModelId::MergeGatewayOpenAIGpt56Luna
                | ModelId::MergeGatewayOpenAIGpt6Luna
                | ModelId::CopilotGPT54Mini
                | ModelId::ClaudeHaiku55
                | ModelId::MergeGatewayAnthropicClaudeHaiku55
                | ModelId::DeepSeekFlash
                | ModelId::OllamaDeepSeekV41FlashCloud
                | ModelId::MergeGatewayDeepseekFlash
                | ModelId::MetaMuseEmber11
                | ModelId::MetaMuseEmber10
                | ModelId::MergeGatewayMinimaxH3
                | ModelId::MoonshotKimiK32Flash
                | ModelId::MiMoV26Flash
                | ModelId::ZaiGlm53Flash
                | ModelId::ZaiGlm53Flashx
                | ModelId::OllamaGlm53FlashCloud
                | ModelId::OllamaMinimaxM31FlashCloud
                | ModelId::MergeGatewayZaiGlm53Flash
                | ModelId::MergeGatewayZaiGlm53Flashx
                | ModelId::HuggingFaceGlm53FlashTogether
                | ModelId::VercelDeepseekFlash
                | ModelId::MergeGatewayXiaomimimoMimoV26Flash
                | ModelId::MinimaxM31Flash
                | ModelId::MergeGatewayMinimaxM31Flash
                | ModelId::OpenRouterMinimaxM31FlashFree
        )
    }

    /// Check if this is a top-tier model
    pub fn is_top_tier(&self) -> bool {
        if let Some(meta) = self.openrouter_metadata() {
            return meta.top_tier;
        }
        matches!(
            self,
            ModelId::Gemini38Flash
                | ModelId::MergeGatewayGoogleGemini38Flash
                | ModelId::Gemini4Argon
                | ModelId::Gemini4Carbon
                | ModelId::Gemini4Neon
                | ModelId::Gemini4Hydrogen
                | ModelId::MergeGatewayGoogleGemini4Argon
                | ModelId::MergeGatewayGoogleGemini4Carbon
                | ModelId::MergeGatewayGoogleGemini4Neon
                | ModelId::MergeGatewayGoogleGemini4Hydrogen
                | ModelId::GPT63Astra
                | ModelId::GPT62Astra
                | ModelId::GPT62Sol
                | ModelId::GPT6Astra
                | ModelId::GPT6Sol
                | ModelId::GPT61Sol
                | ModelId::GPT56Sol
                | ModelId::MergeGatewayOpenAIGpt56Sol
                | ModelId::MergeGatewayOpenAIGpt56Terra
                | ModelId::MergeGatewayOpenAIGpt56Luna
                | ModelId::MergeGatewayOpenAIGpt63Astra
                | ModelId::MergeGatewayOpenAIGpt62Astra
                | ModelId::MergeGatewayOpenAIGpt62Sol
                | ModelId::MergeGatewayOpenAIGpt6Astra
                | ModelId::MergeGatewayOpenAIGpt6Sol
                | ModelId::MergeGatewayOpenAIGpt61Sol
                | ModelId::MergeGatewayOpenAIGpt61Terra
                | ModelId::MergeGatewayOpenAIGpt6Luna
                | ModelId::ClaudeSonnet5
                | ModelId::ClaudeSonnet55
                | ModelId::ClaudeSonnet56
                | ModelId::ClaudeFable5
                | ModelId::ClaudeFable51
                | ModelId::ClaudeFable52
                | ModelId::ClaudeOpus5
                | ModelId::ClaudeOpus55
                | ModelId::ClaudeOpus56
                | ModelId::MinimaxM4
                | ModelId::MistralLarge4
                | ModelId::OpenCodeGoGlm53
                | ModelId::MiMoV26Pro
                | ModelId::MiMoV26ProUltraspeed
                | ModelId::OpenCodeGoMinimaxM3
                | ModelId::MergeGatewayDeepseekFlash
                | ModelId::VercelDeepseekFlash
                | ModelId::MetaMuseSpark13
                | ModelId::MetaMuseWonder10
                | ModelId::MetaMuseWonderFull10
                | ModelId::ZaiGlm53
                | ModelId::ZaiGlm53Flash
                | ModelId::ZaiGlm53Flashx
                | ModelId::ZaiGlm54
                | ModelId::MergeGatewayZaiGlm53Flash
                | ModelId::MergeGatewayZaiGlm53Flashx
                | ModelId::HuggingFaceGlm53FlashTogether
                | ModelId::HuggingFaceGlm53Together
                | ModelId::HuggingFaceMinimaxM3Novita
                | ModelId::StepFun5
                | ModelId::OpenRouterMoonshotaiKimiK3
                | ModelId::MoonshotKimiK31Pro
                | ModelId::MoonshotKimiK3
                | ModelId::MergeGatewayMoonshotKimiK3
                | ModelId::MergeGatewayMoonshotKimiK31Pro
                | ModelId::OllamaGlm53Cloud
                | ModelId::OllamaGlm53FlashCloud
                | ModelId::OllamaDeepSeekV41FlashCloud
                | ModelId::OllamaMistralLarge4Cloud
                | ModelId::OllamaMuseSparkOpenCloud
                | ModelId::XaiGrok46
                | ModelId::XaiGrok47
                | ModelId::MergeGatewayXaiGrok46
                | ModelId::MergeGatewayXaiGrok47
                | ModelId::VercelSpacexaiGrok47
                | ModelId::MergeGatewayXiaomimimoMimoV26Pro
                | ModelId::MergeGatewayXiaomimimoMimoV26Flash
                | ModelId::MergeGatewayMistralLarge4
                | ModelId::MergeGatewayMetaMuseSparkOpen
                | ModelId::HuggingFaceMuseSparkOpenBaseten
        )
    }

    /// Determine whether the model is a reasoning-capable variant
    pub fn is_reasoning_variant(&self) -> bool {
        if let Some(meta) = self.openrouter_metadata() {
            return meta.reasoning;
        }
        self.provider().supports_reasoning(&self.as_str())
    }

    /// Determine whether the model supports tool calls/function execution
    pub fn supports_tool_calls(&self) -> bool {
        if let Some(meta) = self.generated_capabilities() {
            return meta.tool_call;
        }
        if let Some(meta) = self.openrouter_metadata() {
            return meta.tool_call;
        }
        true
    }

    /// Ordered list of supported input modalities when VT Code has metadata for this model.
    pub fn input_modalities(&self) -> &'static [&'static str] {
        self.generated_capabilities().map(|meta| meta.input_modalities).unwrap_or(&[])
    }

    /// Whether this model's generation is at least `generation` by numeric
    /// components, e.g. `6.2` >= `6.1`, `6` < `6.2`.
    ///
    /// Generation strings are heterogeneous (`6.2`, `v2.6`, `M3.1`, `oss`), so
    /// digit runs are compared lexicographically. Models with no digits sort
    /// below every numeric generation.
    pub fn generation_at_least(&self, generation: &str) -> bool {
        generation_components(self.generation()) >= generation_components(generation)
    }

    /// Get the generation/version string for this model
    pub fn generation(&self) -> &'static str {
        if let Some(meta) = self.openrouter_metadata() {
            return meta.generation;
        }
        match self {
            // Gemini generations
            // OpenAI generations
            ModelId::GPT63Astra => "6.3",
            ModelId::GPT62Astra | ModelId::GPT62Sol => "6.2",
            ModelId::GPT6Astra | ModelId::GPT6Sol | ModelId::GPT6Luna => "6",
            ModelId::GPT61Sol | ModelId::GPT61Terra => "6.1",
            ModelId::GPT56Sol | ModelId::GPT56Terra | ModelId::GPT56Luna => "5.6",
            ModelId::OpenAIGptOss20b | ModelId::OpenAIGptOss120b => "5",
            // Anthropic generations
            ModelId::ClaudeSonnet5 => "5",
            ModelId::ClaudeSonnet55 => "5.5",
            ModelId::ClaudeSonnet56 => "5.6",
            ModelId::ClaudeHaiku55 => "5.5",
            ModelId::ClaudeFable5 => "5",
            ModelId::ClaudeFable51 => "5.1",
            ModelId::ClaudeFable52 => "5.2",
            ModelId::ClaudeOpus5 => "5",
            ModelId::ClaudeOpus55 => "5.5",
            ModelId::ClaudeOpus56 => "5.6",
            // DeepSeek generations
            ModelId::DeepSeekFlash => "4",
            ModelId::OllamaDeepSeekV41FlashCloud => "4.1",
            // Mistral generations
            ModelId::MistralLarge3 => "3",
            ModelId::MistralLarge4 => "4",
            ModelId::OllamaMistralLarge4Cloud => "4",
            ModelId::MergeGatewayDeepseekFlash => "4.1",
            ModelId::MetaMuseSpark13 => "Muse-Spark-1.3",
            ModelId::MergeGatewayMetaMuseSparkOpen | ModelId::HuggingFaceMuseSparkOpenBaseten => "Muse-Spark-Open",
            ModelId::OllamaMuseSparkOpenCloud => "Muse-Spark-Open",
            ModelId::MetaMuseWonder10 => "Muse-Wonder-1.0",
            ModelId::MetaMuseWonderFull10 => "Muse-Wonder-Full-1.0",
            ModelId::MetaMuseEmber11 => "Muse-Ember-1.1",
            ModelId::MetaMuseEmber10 => "Muse-Ember-1.0",
            // Z.AI generations
            ModelId::ZaiGlm53
            | ModelId::ZaiGlm53Flash
            | ModelId::ZaiGlm53Flashx
            | ModelId::MergeGatewayZaiGlm53Flash
            | ModelId::MergeGatewayZaiGlm53Flashx => "5.3",
            ModelId::ZaiGlm54 => "5.4",
            ModelId::OllamaGlm53FlashCloud => "5.3",
            ModelId::Gemini38Flash => "3.8",
            ModelId::MergeGatewayGoogleGemini38Flash => "3.8",
            ModelId::Gemini4Argon => "4",
            ModelId::Gemini4Carbon => "4",
            ModelId::Gemini4Neon => "4",
            ModelId::Gemini4Hydrogen => "4",
            ModelId::MergeGatewayGoogleGemini4Argon => "4",
            ModelId::MergeGatewayGoogleGemini4Carbon => "4",
            ModelId::MergeGatewayGoogleGemini4Neon => "4",
            ModelId::MergeGatewayGoogleGemini4Hydrogen => "4",
            ModelId::OpenCodeGoGlm53 => "5.3",
            ModelId::OpenCodeGoGpt56Luna => "5.6-luna",
            ModelId::OpenCodeGoKimiK3 => "k3",
            ModelId::MiMoV26Pro | ModelId::MiMoV26Flash | ModelId::MiMoV26ProUltraspeed => "v2.6",
            ModelId::MergeGatewayXiaomimimoMimoV26Pro | ModelId::MergeGatewayXiaomimimoMimoV26Flash => "v2.6",
            ModelId::MergeGatewayMistralLarge4 => "4",
            ModelId::OpenCodeGoMinimaxM3 => "m3",
            ModelId::OllamaGptOss20b => "oss",
            ModelId::OllamaGptOss20bCloud => "oss-cloud",
            ModelId::OllamaGptOss120bCloud => "oss-cloud",
            ModelId::OllamaMinimaxM3Cloud => "minimax-m3",
            ModelId::OllamaMinimaxM31FlashCloud => "minimax-m3.1",
            ModelId::OllamaGlm53Cloud => "glm-5.3",
            ModelId::OllamaQwen435bA3b => "4",
            ModelId::OllamaQwen3827b => "3.8",
            ModelId::OllamaGemma4E4b | ModelId::OllamaGemma426bA4b => "4",
            ModelId::OllamaInkling2Mini => "2-mini",
            ModelId::OllamaInkling2SmallCloud => "2-small",
            ModelId::LlamaCppQwen435bA3b => "4",
            ModelId::LlamaCppQwen3827b => "3.8",
            ModelId::LlamaCppGemma426bA4b => "4",
            ModelId::LlamaCppGemma4E4b => "4",
            ModelId::LlamaCppGptOss20b => "oss",
            ModelId::LlamaCppInkling2Mini => "2-mini",
            // MiniMax models
            ModelId::MinimaxM4 => "M4",
            ModelId::MinimaxM3 => "M3",
            ModelId::MinimaxM31Flash | ModelId::MergeGatewayMinimaxM31Flash => "M3.1",
            // StepFun models
            ModelId::StepFun5 => "5",
            // Moonshot models
            ModelId::MoonshotKimiK31Pro => "k3.1",
            ModelId::MoonshotKimiK32Flash => "k3.2",
            ModelId::MoonshotKimiK3 => "k3",
            ModelId::MergeGatewayMoonshotKimiK3 => "k3",
            ModelId::MergeGatewayMoonshotKimiK31Pro => "k3.1",
            // Hugging Face generations
            ModelId::HuggingFaceOpenAIGptOss20b => "oss",
            ModelId::HuggingFaceOpenAIGptOss120b => "oss",
            ModelId::HuggingFaceMinimaxM3Novita => "m3",
            ModelId::HuggingFaceGlm53FlashTogether => "5.3",
            ModelId::HuggingFaceGlm53Together => "5.3",
            // xAI models
            ModelId::XaiGrok46 => "4.6",
            ModelId::XaiGrok47 => "4.7",
            ModelId::MergeGatewayXaiGrok46 => "4.6",
            ModelId::MergeGatewayXaiGrok47 => "4.7",
            // Qwen models
            ModelId::MergeGatewayDefaultRouting => "routing",
            ModelId::MergeGatewayAnthropicClaudeOpus5 => "5",
            ModelId::MergeGatewayAnthropicClaudeOpus55 => "5.5",
            ModelId::MergeGatewayAnthropicClaudeOpus56 => "5.6",
            ModelId::MergeGatewayAnthropicClaudeSonnet5 => "5",
            ModelId::MergeGatewayAnthropicClaudeSonnet55 => "5.5",
            ModelId::MergeGatewayAnthropicClaudeSonnet56 => "5.6",
            ModelId::MergeGatewayAnthropicClaudeHaiku55 => "5.5",
            ModelId::MergeGatewayAnthropicClaudeFable51 => "5.1",
            ModelId::MergeGatewayAnthropicClaudeFable52 => "5.2",
            ModelId::MergeGatewayAnthropicClaudeHaiku4520251001 => "4.5",
            ModelId::MergeGatewayMinimaxH3 => "H3",
            ModelId::MergeGatewayThinkingMachinesInkling => "Inkling",
            ModelId::MergeGatewayOpenAIGpt56Luna
            | ModelId::MergeGatewayOpenAIGpt56Sol
            | ModelId::MergeGatewayOpenAIGpt56Terra => "5.6",
            ModelId::MergeGatewayOpenAIGpt63Astra => "6.3",
            ModelId::MergeGatewayOpenAIGpt62Astra | ModelId::MergeGatewayOpenAIGpt62Sol => "6.2",
            ModelId::MergeGatewayOpenAIGpt6Astra
            | ModelId::MergeGatewayOpenAIGpt6Sol
            | ModelId::MergeGatewayOpenAIGpt6Luna => "6",
            ModelId::MergeGatewayOpenAIGpt61Sol | ModelId::MergeGatewayOpenAIGpt61Terra => "6.1",
            // Vercel AI Gateway models
            ModelId::VercelAnthropicClaudeSonnet5 => "5",
            ModelId::VercelAnthropicClaudeSonnet56 => "5.6",
            ModelId::VercelAnthropicClaudeOpus5 => "5",
            ModelId::VercelAnthropicClaudeOpus55 => "5.5",
            ModelId::VercelAnthropicClaudeOpus56 => "5.6",
            ModelId::VercelAnthropicClaudeHaiku45 => "4.5",
            ModelId::VercelOpenAiGpt56Sol | ModelId::VercelOpenAiGpt56Luna => "5.6",
            ModelId::VercelOpenAiGpt6Sol | ModelId::VercelOpenAiGpt6Luna => "6",
            ModelId::VercelOpenAiGpt6Astra => "6",
            ModelId::VercelGoogleGemini38Flash => "3.8",
            ModelId::VercelDeepseekFlash => "4.1",
            ModelId::VercelMoonshotaiKimiK3 => "k3",
            ModelId::VercelMinimaxM3 => "M3",
            ModelId::VercelSpacexaiGrok47 => "4.7",
            _ => "unknown",
        }
    }

    /// Sort key that orders models by generation, newest first.
    ///
    /// Generation strings are heterogeneous (`6.2`, `v2.6`, `M3.1`,
    /// `Muse-Spark-1.3`, `oss`), so every run of ASCII digits is read as a
    /// version component. Models without digits sort last, and equal keys
    /// keep their input order when used with a stable sort.
    pub fn generation_sort_key(&self) -> Reverse<Vec<u64>> {
        Reverse(generation_components(self.generation()))
    }

    /// Determine if this model supports optimized apply_patch tool
    pub fn supports_apply_patch_tool(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixed_request_model_resolves_on_bare_provider() {
        // Regression for `openai/gpt-5.6-luna` on provider `openai` resolving
        // to empty `supported:` and omitting reasoning effort: exact bare hit
        // and prefixed fallback must agree, while gateway prefixed entries
        // keep their exact match.
        let bare = model_catalog_entry("openai", "gpt-5.6-luna").expect("bare openai entry exists");
        let prefixed = model_catalog_entry("openai", "openai/gpt-5.6-luna").expect("prefixed fallback must resolve");
        assert_eq!(bare.reasoning_efforts, prefixed.reasoning_efforts);
        assert!(!prefixed.reasoning_efforts.is_empty());

        let gateway =
            model_catalog_entry("merge-gateway", "openai/gpt-5.6-luna").expect("gateway prefixed entry exists");
        assert!(!gateway.reasoning_efforts.is_empty());

        // Asymmetric boundary: unknown model stays missing on both shapes,
        // and an unrelated prefix must not resolve to the bare model.
        assert!(model_catalog_entry("openai", "no-such-model-xyz").is_none());
        assert!(model_catalog_entry("openai", "openai/no-such-model-xyz").is_none());
        assert!(model_catalog_entry("openai", "other-org/gpt-5.6-luna").is_none());
    }

    #[test]
    fn generation_components_reads_digit_runs_across_generation_shapes() {
        assert_eq!(generation_components("6.2"), [6, 2]);
        assert_eq!(generation_components("v2.6"), [2, 6]);
        assert_eq!(generation_components("M3.1"), [3, 1]);
        assert_eq!(generation_components("Muse-Spark-1.3"), [1, 3]);
        assert_eq!(generation_components("5.6-luna"), [5, 6]);
        assert_eq!(generation_components("oss"), Vec::<u64>::new());
        assert_eq!(generation_components(""), Vec::<u64>::new());
    }

    #[test]
    fn minimax_m4_catalog_has_effort_and_context_metadata() {
        let entry = model_catalog_entry("minimax", "MiniMax-M4").expect("MiniMax M4 catalog entry exists");

        assert_eq!(entry.context_window, 1_000_000);
        assert_eq!(entry.reasoning_efforts, ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(entry.input_modalities, ["text", "image"]);
        assert!(entry.reasoning);
        assert!(entry.tool_call);
    }

    #[test]
    fn generation_at_least_compares_numeric_components_across_families() {
        assert!(ModelId::GPT62Sol.generation_at_least("6.2"));
        assert!(ModelId::GPT62Astra.generation_at_least("6.1"));
        assert!(ModelId::GPT62Sol.generation_at_least("6"));
        assert!(ModelId::MergeGatewayOpenAIGpt62Sol.generation_at_least("6.2"));

        assert!(!ModelId::GPT61Sol.generation_at_least("6.2"));
        assert!(!ModelId::GPT6Sol.generation_at_least("6.2"));
        assert!(!ModelId::GPT56Sol.generation_at_least("6.2"));
        assert!(!ModelId::MergeGatewayDefaultRouting.generation_at_least("6.2"));
    }

    #[test]
    fn generation_sort_key_orders_versions_newest_first_and_keeps_ties_stable() {
        let mut models = vec![
            ModelId::GPT56Sol, // 5.6
            ModelId::GPT62Sol, // 6.2
            ModelId::GPT6Sol,  // 6
            ModelId::GPT61Sol, // 6.1
        ];
        models.sort_by_key(|model| model.generation_sort_key());
        assert_eq!(
            models,
            [
                ModelId::GPT62Sol,
                ModelId::GPT61Sol,
                ModelId::GPT6Sol,
                ModelId::GPT56Sol
            ]
        );

        // Equal generations keep their arrival order (stable sort).
        let mut ties = vec![ModelId::GPT6Luna, ModelId::GPT6Astra, ModelId::GPT6Sol]; // all "6"
        ties.sort_by_key(|model| model.generation_sort_key());
        assert_eq!(ties, [ModelId::GPT6Luna, ModelId::GPT6Astra, ModelId::GPT6Sol]);

        // Generations with no numeric component sort after versioned ones.
        let mut mixed = vec![ModelId::OllamaGptOss20b, ModelId::GPT6Sol]; // "oss", "6"
        mixed.sort_by_key(|model| model.generation_sort_key());
        assert_eq!(mixed, [ModelId::GPT6Sol, ModelId::OllamaGptOss20b]);
    }
}
