//! Model presets and built-in model configurations.
//!
//! This module provides pre-configured model presets for all supported providers,
//! following the pattern from OpenAI Codex's models_manager.
//!
//! Per-provider preset definitions live in the `presets` subdirectory; this
//! module owns the shared types and the two public aggregators
//! ([`builtin_model_presets`] and [`presets_for_provider`]).

use serde::{Deserialize, Serialize};

use crate::config::models::Provider;
use crate::config::types::ReasoningEffortLevel;

mod presets;

/// Reasoning effort preset with description
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasoningEffortPreset {
    /// The effort level
    pub effort: ReasoningEffortLevel,
    /// Human-readable description
    pub description: String,
}

/// Model upgrade information
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelUpgrade {
    /// Target model ID to upgrade to
    pub id: String,
    /// Optional reasoning effort mapping
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort_mapping: Option<String>,
    /// Configuration key for migration
    pub migration_config_key: String,
    /// Link to model documentation
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_link: Option<String>,
    /// Upgrade notification copy
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade_copy: Option<String>,
}

/// Remote model information received from provider APIs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// Unique model identifier/slug
    pub slug: String,
    /// Display name for UI
    pub display_name: String,
    /// Model description
    pub description: String,
    /// Provider this model belongs to
    pub provider: Provider,
    /// Default reasoning level
    #[serde(default)]
    pub default_reasoning_level: ReasoningEffortLevel,
    /// Supported reasoning levels
    #[serde(default)]
    pub supported_reasoning_levels: Vec<ReasoningEffortPreset>,
    /// Context window size
    #[serde(default)]
    pub context_window: Option<i64>,
    /// Whether this model supports tool use
    #[serde(default = "default_true")]
    pub supports_tool_use: bool,
    /// Whether this model supports streaming
    #[serde(default = "default_true")]
    pub supports_streaming: bool,
    /// Whether this model accepts image inputs
    #[serde(default)]
    pub supports_vision: bool,
    /// Whether this model supports schema-constrained structured output
    #[serde(default)]
    pub supports_structured_output: bool,
    /// Whether this model supports reasoning/thinking
    #[serde(default)]
    pub supports_reasoning: bool,
    /// Maximum generated output tokens, when published by the provider
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<i64>,
    /// Priority for sorting (lower = higher priority)
    #[serde(default)]
    pub priority: i32,
    /// Visibility in picker
    #[serde(default = "default_visibility")]
    pub visibility: String,
    /// Whether supported in API mode
    #[serde(default = "default_true")]
    pub supported_in_api: bool,
    /// Upgrade path if available
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<ModelUpgrade>,
}

fn default_true() -> bool {
    true
}

fn default_visibility() -> String {
    "list".to_string()
}

/// A preset configuration for a model shown in the picker
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPreset {
    /// Unique identifier for the preset
    pub id: String,
    /// Actual model slug to use in API calls
    pub model: String,
    /// Display name for UI
    pub display_name: String,
    /// Model description
    pub description: String,
    /// Provider
    pub provider: Provider,
    /// Default reasoning effort
    pub default_reasoning_effort: ReasoningEffortLevel,
    /// Supported reasoning efforts
    pub supported_reasoning_efforts: Vec<ReasoningEffortPreset>,
    /// Whether this is the default model
    #[serde(default)]
    pub is_default: bool,
    /// Upgrade path
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<ModelUpgrade>,
    /// Whether to show in picker
    #[serde(default = "default_true")]
    pub show_in_picker: bool,
    /// Whether supported in API mode
    #[serde(default = "default_true")]
    pub supported_in_api: bool,
    /// Context window size
    #[serde(default)]
    pub context_window: Option<i64>,
}

impl From<ModelInfo> for ModelPreset {
    fn from(info: ModelInfo) -> Self {
        Self {
            id: info.slug.clone(),
            model: info.slug,
            display_name: info.display_name,
            description: info.description,
            provider: info.provider,
            default_reasoning_effort: info.default_reasoning_level,
            supported_reasoning_efforts: info.supported_reasoning_levels,
            is_default: false,
            upgrade: info.upgrade,
            show_in_picker: info.visibility == "list",
            supported_in_api: info.supported_in_api,
            context_window: info.context_window,
        }
    }
}

/// Get built-in model presets for the given provider
pub fn builtin_model_presets() -> Vec<ModelPreset> {
    let mut presets = Vec::new();

    // Gemini presets
    presets.extend(presets::gemini_presets());

    // OpenAI presets
    presets.extend(presets::openai_presets());

    // Anthropic presets
    presets.extend(presets::anthropic_presets());

    // Copilot presets
    presets.extend(presets::copilot_presets());

    // DeepSeek presets
    presets.extend(presets::deepseek_presets());

    // Official Meta AI presets
    presets.extend(presets::meta_presets());

    // Z.AI presets
    presets.extend(presets::zai_presets());

    // LM Studio presets
    presets.extend(presets::lmstudio_presets());

    // llama.cpp presets
    presets.extend(presets::llamacpp_presets());

    // MiniMax presets
    presets.extend(presets::minimax_presets());

    // OpenCode Zen presets
    presets.extend(presets::opencode_zen_presets());

    // OpenCode Go presets
    presets.extend(presets::opencode_go_presets());

    // Poolside presets
    presets.extend(presets::poolside_presets());

    // StepFun presets
    presets.extend(presets::stepfun_presets());

    // xAI presets
    presets.extend(presets::xai_presets());

    // NVIDIA NIM presets
    presets.extend(presets::nvidia_presets());

    // Merge Gateway presets
    presets.extend(presets::merge_gateway_presets());

    // Evolink presets
    presets.extend(presets::evolink_presets());

    // Vercel AI Gateway presets
    presets.extend(presets::vercel_presets());

    // Remaining providers in `Provider::all_providers` relative order. Every
    // provider needs presets here: the global manager seeds from this list,
    // and anything missing warns as unknown in `create_provider_for_model`.
    // The `builtin_presets_cover_every_provider_except_poolside` test guards against drift.
    presets.extend(presets::mimo_presets());
    presets.extend(presets::mistral_presets());
    presets.extend(presets::huggingface_presets());
    presets.extend(presets::openrouter_presets());
    presets.extend(presets::ollama_presets());
    presets.extend(presets::moonshot_presets());
    presets.extend(presets::qwen_presets());

    presets
}

/// Get presets for a specific provider
pub fn presets_for_provider(provider: Provider) -> Vec<ModelPreset> {
    match provider {
        Provider::Gemini => presets::gemini_presets(),
        Provider::OpenAI => presets::openai_presets(),
        Provider::Anthropic => presets::anthropic_presets(),
        Provider::Copilot => presets::copilot_presets(),
        Provider::DeepSeek => presets::deepseek_presets(),
        Provider::Meta => presets::meta_presets(),
        Provider::ZAI => presets::zai_presets(),
        Provider::Minimax => presets::minimax_presets(),
        Provider::OpenRouter => presets::openrouter_presets(),
        Provider::Ollama => presets::ollama_presets(),
        Provider::OllamaCloud => presets::ollama_presets(),
        Provider::LmStudio => presets::lmstudio_presets(),
        Provider::LlamaCpp => presets::llamacpp_presets(),
        Provider::Moonshot => presets::moonshot_presets(),
        Provider::Mistral => presets::mistral_presets(),
        Provider::HuggingFace => presets::huggingface_presets(),
        Provider::OpenCodeZen => presets::opencode_zen_presets(),
        Provider::OpenCodeGo => presets::opencode_go_presets(),
        Provider::MiMo => presets::mimo_presets(),
        Provider::Qwen => presets::qwen_presets(),
        Provider::StepFun => presets::stepfun_presets(),
        Provider::Evolink => presets::evolink_presets(),
        Provider::Poolside => presets::poolside_presets(),
        Provider::XAI => presets::xai_presets(),
        Provider::NVIDIA => presets::nvidia_presets(),
        Provider::MergeGateway => presets::merge_gateway_presets(),
        Provider::Vercel => presets::vercel_presets(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::models::ModelId;
    use std::str::FromStr;

    #[test]
    fn preset_models_match_their_declared_provider() {
        for preset in builtin_model_presets() {
            let cloud_alias = preset.provider == Provider::OllamaCloud
                && (preset.model.ends_with(":cloud") || preset.model.ends_with("-cloud"));
            // Gateway presets intentionally declare cross-provider slugs
            // (vendor-prefixed router ids, bare Evolink/Zen ids) that the
            // provider-agnostic `ModelId` parser attributes to the underlying
            // model provider. Provider-scoped parsing would be needed to
            // tighten this further; the runtime `ModelsManager` checks and
            // the per-provider coverage/default tests remain the guards.
            let gateway_alias = cloud_alias
                || matches!(
                    preset.provider,
                    Provider::OpenCodeZen | Provider::Evolink | Provider::HuggingFace | Provider::OpenRouter
                );
            if let Ok(model) = ModelId::from_str(&preset.model) {
                if model.provider() != preset.provider {
                    assert!(
                        gateway_alias
                            || ModelId::models_for_provider(preset.provider)
                                .iter()
                                .any(|candidate| candidate.as_str() == preset.model),
                        "preset {} declares {} but resolves to {}",
                        preset.id,
                        preset.provider,
                        model.provider()
                    );
                }
            } else if !gateway_alias
                && let Some(provider) = vtcode_llm::model_resolver::heuristic_provider_from_model(&preset.model)
            {
                assert_eq!(
                    provider, preset.provider,
                    "preset {} declares {} but heuristically resolves to {}",
                    preset.id, preset.provider, provider
                );
            }
        }
    }

    #[test]
    fn only_one_default_per_provider() {
        let presets = builtin_model_presets();
        let providers: Vec<Provider> = Provider::all_providers();

        for provider in providers {
            let default_count = presets.iter().filter(|p| p.provider == provider && p.is_default).count();
            assert!(default_count <= 1, "Provider {provider:?} has {default_count} defaults, expected 0 or 1");
        }
    }

    /// Totality guard: the global manager (`ModelsManager::new`) seeds from
    /// `builtin_model_presets`, so every provider needs at least one preset
    /// here or its models warn as unknown in `create_provider_for_model`.
    /// Add new providers next to their `presets_for_provider` arm.
    #[test]
    fn builtin_presets_cover_every_provider_except_poolside() {
        let presets = builtin_model_presets();
        let mut uncovered = Vec::new();
        for provider in Provider::all_providers() {
            if !presets.iter().any(|preset| preset.provider == provider) {
                uncovered.push(provider);
            }
        }
        // Poolside's catalog was removed (Laguna deprecated): the enum variant
        // stays for config compat but there are no models to preset. If the
        // variant is ever removed, delete it from this expectation.
        assert_eq!(uncovered, [Provider::Poolside]);
    }

    #[test]
    fn gemini_presets_exist() {
        let presets = presets::gemini_presets();
        assert!(!presets.is_empty());
        assert!(presets.iter().any(|p| p.id.contains("gemini")));
        assert!(
            presets
                .iter()
                .any(|preset| preset.model == crate::config::constants::models::google::DEFAULT_MODEL
                    && preset.is_default)
        );
        assert!(
            presets
                .iter()
                .any(|p| p.id == "gemini-4-carbon" && p.context_window == Some(1_048_576) && p.show_in_picker)
        );
    }

    #[test]
    fn minimax_m4_is_available_in_the_model_picker() {
        let preset = presets_for_provider(Provider::Minimax)
            .into_iter()
            .find(|preset| preset.model == "MiniMax-M4")
            .expect("MiniMax M4 preset exists");

        assert!(preset.show_in_picker);
        assert!(!preset.is_default);
        assert_eq!(preset.default_reasoning_effort, ReasoningEffortLevel::Max);
        assert_eq!(preset.context_window, Some(1_000_000));
    }

    #[test]
    fn model_info_converts_to_preset() {
        let info = ModelInfo {
            slug: "test-model".to_string(),
            display_name: "Test Model".to_string(),
            description: "A test model".to_string(),
            provider: Provider::Gemini,
            default_reasoning_level: ReasoningEffortLevel::Medium,
            supported_reasoning_levels: vec![],
            context_window: Some(128_000),
            supports_tool_use: true,
            supports_streaming: true,
            supports_vision: false,
            supports_structured_output: false,
            supports_reasoning: false,
            max_output_tokens: None,
            priority: 0,
            visibility: "list".to_string(),
            supported_in_api: true,
            upgrade: None,
        };

        let preset: ModelPreset = info.into();
        assert_eq!(preset.id, "test-model");
        assert_eq!(preset.model, "test-model");
        assert!(preset.show_in_picker);
    }

    #[test]
    fn openai_codex_presets_default_to_high_reasoning() {
        let codex = presets::openai_presets()
            .into_iter()
            .find(|preset| preset.id == "gpt-5-codex")
            .expect("gpt-5.3-codex preset");

        assert_eq!(codex.default_reasoning_effort, ReasoningEffortLevel::High);
    }

    #[test]
    fn openai_gpt_62_presets_expose_reasoning_without_none() {
        for (model, expected) in [
            ("gpt-6.2-astra", ReasoningEffortLevel::High),
            ("gpt-6.2-sol", ReasoningEffortLevel::Medium),
        ] {
            let preset = presets::openai_presets()
                .into_iter()
                .find(|preset| preset.model == model)
                .expect("GPT-6.2 preset");
            assert_eq!(preset.default_reasoning_effort, expected, "{model}");
            assert_eq!(preset.context_window, Some(1_050_000), "{model}");
            assert!(
                !preset
                    .supported_reasoning_efforts
                    .iter()
                    .any(|effort| effort.effort == ReasoningEffortLevel::None),
                "{model}"
            );
            assert!(preset.show_in_picker && !preset.is_default, "{model}");
        }
    }

    #[test]
    fn mistral_presets_include_large_4_without_changing_default() {
        let presets = presets::mistral_presets();
        let large_4 = presets
            .iter()
            .find(|preset| preset.model == "mistral-large-4")
            .expect("mistral large 4 preset");
        assert_eq!(large_4.provider, Provider::Mistral);
        assert!(!large_4.is_default);
        assert!(large_4.show_in_picker);
        assert_eq!(large_4.context_window, Some(1_000_000));

        let default = presets.iter().find(|preset| preset.is_default).expect("mistral default preset");
        assert_eq!(default.model, "mistral-large-2512");
    }

    #[test]
    fn ollama_cloud_presets_include_requested_models() {
        use crate::config::constants::models;

        let presets = presets_for_provider(Provider::OllamaCloud);
        for model in [
            models::ollama::MISTRAL_LARGE_4_CLOUD,
            models::ollama::MUSE_SPARK_OPEN_CLOUD,
            models::ollama::GLM_5_3_FLASH_CLOUD,
            models::ollama::DEEPSEEK_V4_1_FLASH_CLOUD,
        ] {
            let preset = presets
                .iter()
                .find(|preset| preset.model == model)
                .expect("Ollama Cloud preset");
            assert_eq!(preset.provider, Provider::OllamaCloud);
            assert!(preset.show_in_picker);
            assert_eq!(preset.context_window, Some(1_000_000));
        }

        let glm_flash = presets
            .iter()
            .find(|preset| preset.model == models::ollama::GLM_5_3_FLASH_CLOUD)
            .expect("GLM-5.3 Flash preset");
        let supported_efforts: Vec<_> = glm_flash
            .supported_reasoning_efforts
            .iter()
            .map(|preset| preset.effort)
            .collect();
        assert_eq!(
            supported_efforts,
            vec![
                ReasoningEffortLevel::Low,
                ReasoningEffortLevel::High,
                ReasoningEffortLevel::Max
            ]
        );
    }

    #[test]
    fn moonshot_presets_exist_and_default_to_kimi_k3() {
        let presets = presets::moonshot_presets();
        assert_eq!(presets.len(), 3);
        assert!(presets.iter().any(|preset| preset.model == "kimi-k3.1-pro"));
        assert!(presets.iter().any(|preset| preset.model == "kimi-k3.2-flash"));

        let default = presets
            .iter()
            .find(|preset| preset.is_default)
            .expect("moonshot default preset");
        assert_eq!(default.id, "kimi-k3");
        assert_eq!(default.provider, Provider::Moonshot);
    }

    #[test]
    fn xai_presets_exist_and_default_to_grok46() {
        let presets = presets::xai_presets();
        assert!(presets.iter().any(|preset| preset.model == "grok-4.6"));
        assert!(presets.iter().any(|preset| preset.model == "grok-4.7"));

        let default = presets.iter().find(|preset| preset.is_default).expect("xAI default preset");
        assert_eq!(default.model, "grok-4.7");
        assert_eq!(default.context_window, Some(500_000));
        assert!(
            default
                .supported_reasoning_efforts
                .iter()
                .any(|effort| effort.effort == ReasoningEffortLevel::XHigh)
        );
        assert!(
            presets
                .iter()
                .all(|preset| preset.provider == Provider::XAI && preset.show_in_picker)
        );
    }

    #[test]
    fn nvidia_presets_expose_curated_models_and_default() {
        let presets = presets::nvidia_presets();
        assert_eq!(presets.len(), 3);
        let default = presets.iter().find(|preset| preset.is_default).expect("NVIDIA default preset");
        assert_eq!(default.model, "nvidia/nemotron-3-ultra-550b-a55b");
        assert_eq!(default.context_window, Some(1_000_000));
        assert!(
            presets
                .iter()
                .all(|preset| preset.provider == Provider::NVIDIA && preset.show_in_picker)
        );
    }

    #[test]
    fn merge_gateway_presets_expose_curated_routes_and_default() {
        let presets = presets::merge_gateway_presets();
        assert_eq!(presets.len(), 40);
        assert!(presets.iter().any(|preset| preset.model == "openai/gpt-6.3-astra"));
        assert!(
            presets
                .iter()
                .any(|preset| preset.model == "google/gemini-4-carbon" && preset.context_window == Some(1_048_576))
        );
        for route in ["openai/gpt-6.2-astra", "openai/gpt-6.2-sol"] {
            let preset = presets
                .iter()
                .find(|preset| preset.model == route)
                .expect("GPT-6.2 Merge preset");
            assert_eq!(preset.context_window, Some(1_050_000), "{route}");
            assert!(!preset.supported_reasoning_efforts.is_empty(), "{route}");
        }
        let default = presets
            .iter()
            .find(|preset| preset.is_default)
            .expect("Merge Gateway default preset");
        assert_eq!(default.model, "default_routing");
        assert_eq!(default.context_window, Some(128_000));
        assert!(
            presets
                .iter()
                .all(|preset| preset.provider == Provider::MergeGateway && preset.show_in_picker)
        );

        use crate::config::constants::models;
        let reasoning_models: Vec<&str> = presets
            .iter()
            .filter(|preset| !preset.supported_reasoning_efforts.is_empty())
            .map(|preset| preset.model.as_str())
            .collect();
        assert_eq!(reasoning_models, models::merge_gateway::REASONING_MODELS.to_vec());
        assert!(
            presets
                .iter()
                .filter(|preset| !preset.supported_reasoning_efforts.is_empty())
                .all(|preset| preset.default_reasoning_effort == ReasoningEffortLevel::Medium)
        );
    }

    #[test]
    fn meta_presets_keep_standard_default_without_contributor_tiers() {
        let presets = presets::meta_presets();
        assert_eq!(presets.len(), 5);

        let default = presets.iter().find(|preset| preset.is_default).expect("Meta default preset");
        assert_eq!(default.model, "muse-spark-1.3");
        assert!(!presets.iter().any(|preset| preset.model == "muse-spark-1.2-contributor"));
        assert!(!presets.iter().any(|preset| preset.model == "muse-spark-1.3-contributor"));
        assert!(presets.iter().any(|preset| preset.model == "muse-wonder-1.0"));
        assert!(presets.iter().any(|preset| preset.model == "muse-wonder-full-1.0"));
        let ember = presets
            .iter()
            .find(|preset| preset.model == "muse-ember-1.0")
            .expect("Meta Ember preset");
        assert_eq!(ember.context_window, Some(1_048_576));
        assert!(!ember.is_default);
        let ember11 = presets
            .iter()
            .find(|preset| preset.model == "muse-ember-1.1")
            .expect("Meta Ember 1.1 preset");
        assert_eq!(ember11.context_window, Some(1_048_576));
        assert!(!ember11.is_default);
        assert!(
            presets
                .iter()
                .all(|preset| preset.provider == Provider::Meta && preset.show_in_picker)
        );
    }

    #[test]
    fn openrouter_presets_include_meta_muse_models() {
        let presets = presets::openrouter_presets();

        let glimmer = presets
            .iter()
            .find(|preset| preset.model == "meta/muse-glimmer-30b")
            .expect("OpenRouter Glimmer preset");
        assert_eq!(glimmer.context_window, Some(131_072));
    }
}
