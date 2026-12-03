use super::*;
use crate::constants::{model_helpers, models};
use std::str::FromStr;

mod gpt62;

#[test]
fn test_model_string_conversion() {
    // Gemini models
    assert_eq!(ModelId::Gemini38Flash.as_str(), models::GEMINI_3_8_FLASH);
    // OpenAI models
    assert_eq!(ModelId::GPT56Sol.as_str(), models::GPT_5_6_SOL);
    assert_eq!(ModelId::GPT56Luna.as_str(), models::openai::GPT_5_6_LUNA);
    // Anthropic models
    assert_eq!(ModelId::ClaudeOpus5.as_str(), models::CLAUDE_OPUS_5);
    assert_eq!(ModelId::ClaudeSonnet5.as_str(), models::CLAUDE_SONNET_5);
    // DeepSeek models
    assert_eq!(ModelId::DeepSeekFlash.as_str(), models::deepseek::DEEPSEEK_FLASH);
    // Official Meta AI models
    assert_eq!(ModelId::MetaMuseSpark13.as_str(), models::meta::MUSE_SPARK_1_3);
    assert_eq!(ModelId::MetaMuseEmber10.as_str(), models::meta::MUSE_EMBER_1_0);
    // Hugging Face models
    assert_eq!(ModelId::HuggingFaceKimiK3Together.as_str(), models::huggingface::KIMI_K3_TOGETHER);
    // xAI models
    assert_eq!(ModelId::XaiGrok46.as_str(), models::xai::GROK_4_6);
    assert_eq!(ModelId::XaiGrok46.as_str(), models::xai::GROK_4_6);
    // OpenCode models
    for entry in openrouter_generated::ENTRIES {
        assert_eq!(entry.variant.as_str(), entry.id);
    }
}

#[test]
fn test_model_from_string() {
    // Gemini models
    // OpenAI models
    assert_eq!(models::GPT_5_6_SOL.parse::<ModelId>().unwrap(), ModelId::GPT56Sol);
    assert_eq!(models::GPT_5_CODEX.parse::<ModelId>().unwrap(), ModelId::GPT56Sol);
    assert_eq!(models::openai::GPT_5_6_LUNA.parse::<ModelId>().unwrap(), ModelId::GPT56Luna);
    assert_eq!(models::openai::GPT_5_6_LUNA.parse::<ModelId>().unwrap(), ModelId::GPT56Luna);
    assert_eq!(models::openai::GPT_OSS_20B.parse::<ModelId>().unwrap(), ModelId::OpenAIGptOss20b);
    assert_eq!(models::openai::GPT_OSS_120B.parse::<ModelId>().unwrap(), ModelId::OpenAIGptOss120b);
    // Anthropic models
    assert_eq!(models::CLAUDE_SONNET_5.parse::<ModelId>().unwrap(), ModelId::ClaudeSonnet5);
    assert_eq!(models::CLAUDE_SONNET_5.parse::<ModelId>().unwrap(), ModelId::ClaudeSonnet5);
    assert_eq!(models::CLAUDE_OPUS_5.parse::<ModelId>().unwrap(), ModelId::ClaudeOpus5);
    assert_eq!(models::CLAUDE_SONNET_5.parse::<ModelId>().unwrap(), ModelId::ClaudeSonnet5);
    // DeepSeek models
    assert_eq!(models::deepseek::DEEPSEEK_FLASH.parse::<ModelId>().unwrap(), ModelId::DeepSeekFlash);
    assert_eq!(models::meta::MUSE_SPARK_1_3.parse::<ModelId>().unwrap(), ModelId::MetaMuseSpark13);
    assert_eq!(models::meta::MUSE_EMBER_1_0.parse::<ModelId>().unwrap(), ModelId::MetaMuseEmber10);
    // Hugging Face models
    assert_eq!(
        models::huggingface::KIMI_K3_TOGETHER.parse::<ModelId>().unwrap(),
        ModelId::HuggingFaceKimiK3Together
    );
    assert_eq!(models::xai::GROK_4_6.parse::<ModelId>().unwrap(), ModelId::XaiGrok46);
    assert_eq!(models::xai::GROK_4_6.parse::<ModelId>().unwrap(), ModelId::XaiGrok46);
    for entry in openrouter_generated::ENTRIES {
        assert_eq!(entry.id.parse::<ModelId>().unwrap(), entry.variant);
    }
    // Invalid model
    assert!("invalid-model".parse::<ModelId>().is_err());
}

#[test]
fn test_provider_parsing() {
    assert_eq!("gemini".parse::<Provider>().unwrap(), Provider::Gemini);
    assert_eq!("openai".parse::<Provider>().unwrap(), Provider::OpenAI);
    assert_eq!("anthropic".parse::<Provider>().unwrap(), Provider::Anthropic);
    assert_eq!("deepseek".parse::<Provider>().unwrap(), Provider::DeepSeek);
    assert_eq!("meta".parse::<Provider>().unwrap(), Provider::Meta);
    assert_eq!("meta-ai".parse::<Provider>().unwrap(), Provider::Meta);
    assert_eq!("nvidia".parse::<Provider>().unwrap(), Provider::NVIDIA);
    assert_eq!("nvidia-nim".parse::<Provider>().unwrap(), Provider::NVIDIA);
    assert_eq!("merge-gateway".parse::<Provider>().unwrap(), Provider::MergeGateway);
    assert_eq!("merge_gateway".parse::<Provider>().unwrap(), Provider::MergeGateway);
    assert_eq!("openrouter".parse::<Provider>().unwrap(), Provider::OpenRouter);
    assert_eq!("zai".parse::<Provider>().unwrap(), Provider::ZAI);
    assert_eq!("moonshot".parse::<Provider>().unwrap(), Provider::Moonshot);
    assert_eq!("opencode-zen".parse::<Provider>().unwrap(), Provider::OpenCodeZen);
    assert_eq!("opencode-go".parse::<Provider>().unwrap(), Provider::OpenCodeGo);
    assert_eq!("lmstudio".parse::<Provider>().unwrap(), Provider::LmStudio);
    assert!("invalid-provider".parse::<Provider>().is_err());
}

#[test]
fn test_model_providers() {
    assert_eq!(ModelId::Gemini38Flash.provider(), Provider::Gemini);
    assert_eq!(ModelId::GPT56Sol.provider(), Provider::OpenAI);
    assert_eq!(ModelId::ClaudeOpus5.provider(), Provider::Anthropic);
    assert_eq!(ModelId::ClaudeSonnet5.provider(), Provider::Anthropic);
    assert_eq!(ModelId::ClaudeSonnet5.provider(), Provider::Anthropic);
    assert_eq!(ModelId::NvidiaNemotron3Ultra550bA55b.provider(), Provider::NVIDIA);
    assert_eq!(ModelId::MergeGatewayDefaultRouting.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayAnthropicClaudeOpus5.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayGoogleGemini38Flash.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayAnthropicClaudeFable51.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayDeepseekFlash.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayXaiGrok46.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayMinimaxH3.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayMoonshotKimiK3.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayThinkingMachinesInkling.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayOpenAIGpt56Luna.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayOpenAIGpt56Sol.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::MergeGatewayOpenAIGpt56Terra.provider(), Provider::MergeGateway);
    assert_eq!(ModelId::ZaiGlm53.provider(), Provider::ZAI);
    assert_eq!(ModelId::OpenCodeGoMinimaxM3.provider(), Provider::OpenCodeGo);
    assert_eq!(ModelId::OllamaGptOss20b.provider(), Provider::Ollama);
    assert_eq!(ModelId::OllamaGptOss120bCloud.provider(), Provider::OllamaCloud);
    assert_eq!(ModelId::OpenRouterAnthropicClaudeSonnet5.provider(), Provider::OpenRouter);

    for entry in openrouter_generated::ENTRIES {
        assert_eq!(entry.variant.provider(), Provider::OpenRouter);
    }
}

#[test]
fn test_provider_defaults() {
    assert_eq!(ModelId::default_orchestrator_for_provider(Provider::Gemini), ModelId::Gemini38Flash);
    assert_eq!(model_helpers::default_for("google"), Some(models::google::DEFAULT_MODEL));
    assert_eq!(ModelId::default_orchestrator_for_provider(Provider::OpenAI), ModelId::GPT56Sol);
    assert_eq!(ModelId::default_orchestrator_for_provider(Provider::Anthropic), ModelId::ClaudeOpus55);
    assert_eq!(ModelId::default_orchestrator_for_provider(Provider::DeepSeek), ModelId::DeepSeekFlash);
    assert_eq!(ModelId::default_orchestrator_for_provider(Provider::Meta), ModelId::MetaMuseSpark13);
    assert_eq!(ModelId::default_orchestrator_for_provider(Provider::NVIDIA), ModelId::NvidiaNemotron3Ultra550bA55b);
    assert_eq!(
        ModelId::default_orchestrator_for_provider(Provider::OpenRouter),
        ModelId::OpenRouterXiaomiMimoV26Pro
    );
    assert_eq!(ModelId::default_orchestrator_for_provider(Provider::Ollama), ModelId::OllamaGptOss20b);
    assert_eq!(ModelId::default_orchestrator_for_provider(Provider::ZAI), ModelId::ZaiGlm54);
    assert_eq!(ModelId::default_orchestrator_for_provider(Provider::OpenCodeGo), ModelId::OpenCodeGoMinimaxM3);
    assert_eq!(ModelId::default_orchestrator_for_provider(Provider::XAI), ModelId::XaiGrok47);
    assert_eq!(ModelId::default_single_for_provider(Provider::XAI), ModelId::XaiGrok47);
    assert_eq!(
        ModelId::default_orchestrator_for_provider(Provider::MergeGateway),
        ModelId::MergeGatewayDefaultRouting
    );
    assert_eq!(ModelId::default_single_for_provider(Provider::MergeGateway), ModelId::MergeGatewayDefaultRouting);
}

#[test]
fn test_model_defaults() {
    assert_eq!(ModelId::default(), ModelId::ClaudeSonnet5);
    assert_eq!(ModelId::default_model(), ModelId::ClaudeSonnet5);
    assert_eq!(ModelId::default_orchestrator(), ModelId::ClaudeSonnet5);
}

#[test]
fn test_model_variants() {
    // Flash variants
    assert!(ModelId::Gemini38Flash.is_flash_variant());
    assert!(!ModelId::GPT56Sol.is_flash_variant());

    // Pro variants
    assert!(ModelId::GPT56Sol.is_pro_variant());
    assert!(ModelId::GPT56Sol.is_pro_variant());
    assert!(ModelId::ClaudeOpus5.is_pro_variant());
    assert!(ModelId::ClaudeSonnet5.is_pro_variant());
    assert!(ModelId::MetaMuseSpark13.is_pro_variant());
    assert!(ModelId::MetaMuseSpark13Contributor.is_pro_variant());
    assert!(ModelId::MetaMuseWonder10.is_pro_variant());
    assert!(ModelId::MetaMuseWonderFull10.is_pro_variant());
    assert!(ModelId::XaiGrok46.is_pro_variant());
    assert!(!ModelId::Gemini38Flash.is_pro_variant());

    // Efficient variants
    assert!(ModelId::Gemini38Flash.is_efficient_variant());
    assert!(ModelId::GPT56Luna.is_efficient_variant());
    assert!(ModelId::MetaMuseEmber10.is_efficient_variant());
    assert!(!ModelId::GPT56Sol.is_efficient_variant());

    for entry in openrouter_generated::ENTRIES {
        assert_eq!(entry.variant.is_efficient_variant(), entry.efficient);
    }

    // Top tier models
    assert!(ModelId::GPT56Sol.is_top_tier());
    assert!(ModelId::ClaudeOpus5.is_top_tier());
    assert!(ModelId::ClaudeSonnet5.is_top_tier());
    assert!(ModelId::MetaMuseSpark13.is_top_tier());
    assert!(ModelId::MetaMuseSpark13Contributor.is_top_tier());
    assert!(ModelId::MetaMuseWonder10.is_top_tier());
    assert!(ModelId::MetaMuseWonderFull10.is_top_tier());
    assert!(!ModelId::MetaMuseEmber10.is_top_tier());
    assert!(ModelId::ZaiGlm53.is_top_tier());
    assert!(ModelId::Gemini38Flash.is_top_tier());
    assert!(ModelId::XaiGrok46.is_top_tier());
    assert!(!ModelId::OpenAIGptOss20b.is_top_tier());

    for entry in openrouter_generated::ENTRIES {
        assert_eq!(entry.variant.is_top_tier(), entry.top_tier);
    }
}

#[test]
fn test_preferred_lightweight_variant() {
    assert_eq!(ModelId::GPT56Sol.preferred_lightweight_variant(), Some(ModelId::GPT56Terra));
    assert_eq!(ModelId::ClaudeSonnet5.preferred_lightweight_variant(), None);
    assert_eq!(ModelId::Gemini38Flash.preferred_lightweight_variant(), None);
    assert_eq!(ModelId::ZaiGlm53.preferred_lightweight_variant(), None);
    assert_eq!(ModelId::MetaMuseSpark13.preferred_lightweight_variant(), None);
    assert_eq!(ModelId::MetaMuseSpark13Contributor.preferred_lightweight_variant(), None);
    assert_eq!(ModelId::MetaMuseWonder10.preferred_lightweight_variant(), Some(ModelId::MetaMuseSpark13));
    assert_eq!(ModelId::MetaMuseWonderFull10.preferred_lightweight_variant(), Some(ModelId::MetaMuseWonder10));
    assert_eq!(ModelId::GPT56Luna.preferred_lightweight_variant(), None);
    assert_eq!(ModelId::XaiGrok46.preferred_lightweight_variant(), None);
}

#[test]
fn test_model_generation() {
    // Gemini generations
    assert_eq!(ModelId::Gemini38Flash.generation(), "3.8");

    // OpenAI generations
    assert_eq!(ModelId::GPT56Sol.generation(), "5.6");
    assert_eq!(ModelId::GPT56Terra.generation(), "5.6");
    assert_eq!(ModelId::GPT56Luna.generation(), "5.6");
    assert_eq!(ModelId::OpenAIGptOss20b.generation(), "5");

    // Anthropic generations
    assert_eq!(ModelId::ClaudeOpus5.generation(), "5");
    assert_eq!(ModelId::ClaudeSonnet5.generation(), "5");

    // DeepSeek generations
    assert_eq!(ModelId::DeepSeekFlash.generation(), "4");
    assert_eq!(ModelId::MetaMuseSpark13.generation(), "Muse-Spark-1.3");
    assert_eq!(ModelId::MetaMuseSpark13Contributor.generation(), "Muse-Spark-1.3");
    assert_eq!(ModelId::MetaMuseWonder10.generation(), "Muse-Wonder-1.0");
    assert_eq!(ModelId::MetaMuseWonderFull10.generation(), "Muse-Wonder-Full-1.0");
    assert_eq!(ModelId::MetaMuseEmber10.generation(), "Muse-Ember-1.0");

    // Z.AI generations
    assert_eq!(ModelId::ZaiGlm53.generation(), "5.3");
    assert_eq!(ModelId::OpenCodeGoMinimaxM3.generation(), "m3");
    // xAI generations
    assert_eq!(ModelId::XaiGrok46.generation(), "4.6");

    for entry in openrouter_generated::ENTRIES {
        assert_eq!(entry.variant.generation(), entry.generation);
    }
}

#[test]
fn test_models_for_provider() {
    let gemini_models = ModelId::models_for_provider(Provider::Gemini);
    assert!(gemini_models.contains(&ModelId::Gemini38Flash));
    assert!(gemini_models.contains(&ModelId::Gemini4Carbon));
    assert!(gemini_models.contains(&ModelId::Gemini4Neon));
    assert!(gemini_models.contains(&ModelId::Gemini4Hydrogen));
    assert!(!gemini_models.contains(&ModelId::GPT56Sol));

    let openai_models = ModelId::models_for_provider(Provider::OpenAI);
    assert!(openai_models.contains(&ModelId::GPT56Sol));
    assert!(openai_models.contains(&ModelId::GPT56Sol));
    assert!(!openai_models.contains(&ModelId::Gemini38Flash));

    let anthropic_models = ModelId::models_for_provider(Provider::Anthropic);
    assert!(anthropic_models.contains(&ModelId::ClaudeOpus5));
    assert!(anthropic_models.contains(&ModelId::ClaudeSonnet5));
    assert!(anthropic_models.contains(&ModelId::ClaudeSonnet55));
    assert!(anthropic_models.contains(&ModelId::ClaudeHaiku55));
    assert!(!anthropic_models.contains(&ModelId::GPT56Sol));

    let deepseek_models = ModelId::models_for_provider(Provider::DeepSeek);
    assert!(deepseek_models.contains(&ModelId::DeepSeekFlash));

    let meta_models = ModelId::models_for_provider(Provider::Meta);
    assert_eq!(
        meta_models,
        &[
            ModelId::MetaMuseSpark13,
            ModelId::MetaMuseSpark13Contributor,
            ModelId::MetaMuseWonder10,
            ModelId::MetaMuseWonderFull10,
            ModelId::MetaMuseEmber10
        ]
    );

    let nvidia_models = ModelId::models_for_provider(Provider::NVIDIA);
    assert_eq!(nvidia_models.len(), 3);
    assert!(nvidia_models.contains(&ModelId::NvidiaNemotron3Ultra550bA55b));
    assert!(nvidia_models.contains(&ModelId::NvidiaNemotron3Super120bA12b));

    let merge_gateway_models = ModelId::models_for_provider(Provider::MergeGateway);
    assert_eq!(merge_gateway_models.len(), 38);
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayMoonshotKimiK31Pro));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayXiaomimimoMimoV26Pro));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayXiaomimimoMimoV26Flash));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayDefaultRouting));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayGoogleGemini38Flash));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayGoogleGemini4Argon));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayGoogleGemini4Carbon));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayGoogleGemini4Neon));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayGoogleGemini4Hydrogen));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayAnthropicClaudeFable51));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayDeepseekFlash));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayOpenAIGpt56Terra));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayOpenAIGpt62Astra));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayOpenAIGpt62Sol));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayOpenAIGpt6Astra));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayOpenAIGpt6Sol));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayOpenAIGpt61Sol));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayOpenAIGpt61Terra));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayOpenAIGpt6Luna));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayAnthropicClaudeHaiku4520251001));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayAnthropicClaudeHaiku55));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayXaiGrok47));
    assert!(merge_gateway_models.contains(&ModelId::MergeGatewayMistralLarge4));

    let openrouter_models = ModelId::models_for_provider(Provider::OpenRouter);
    assert!(openrouter_models.contains(&ModelId::OpenRouterMetaMuseGlimmer30b));
    for entry in openrouter_generated::ENTRIES {
        assert!(openrouter_models.contains(&entry.variant));
    }

    let zai_models = ModelId::models_for_provider(Provider::ZAI);
    assert!(zai_models.contains(&ModelId::ZaiGlm53));

    let xai_models = ModelId::models_for_provider(Provider::XAI);
    assert!(xai_models.contains(&ModelId::XaiGrok46));
    assert!(xai_models.contains(&ModelId::XaiGrok46));
    assert!(!xai_models.contains(&ModelId::GPT56Sol));

    let opencode_go_models = ModelId::models_for_provider(Provider::OpenCodeGo);
    assert!(opencode_go_models.contains(&ModelId::OpenCodeGoMinimaxM3));

    let ollama_models = ModelId::models_for_provider(Provider::Ollama);
    assert!(ollama_models.contains(&ModelId::OllamaGptOss20b));

    let ollama_cloud_models = ModelId::models_for_provider(Provider::OllamaCloud);
    assert!(ollama_cloud_models.contains(&ModelId::OllamaGptOss20bCloud));
    assert!(ollama_cloud_models.contains(&ModelId::OllamaGptOss120bCloud));
    assert!(ollama_cloud_models.contains(&ModelId::OllamaMinimaxM3Cloud));
    assert!(ollama_cloud_models.contains(&ModelId::OllamaMinimaxM31FlashCloud));

    let _hf_models = ModelId::models_for_provider(Provider::HuggingFace);
}

#[test]
fn test_ollama_cloud_models() {
    use crate::constants::models;

    // Test parsing of Ollama cloud models
    let model_pairs = vec![
        (ModelId::OllamaGptOss20bCloud, models::ollama::GPT_OSS_20B_CLOUD),
        (ModelId::OllamaGptOss120bCloud, models::ollama::GPT_OSS_120B_CLOUD),
        (ModelId::OllamaMinimaxM3Cloud, models::ollama::MINIMAX_M3_CLOUD),
        (ModelId::OllamaMinimaxM31FlashCloud, models::ollama::MINIMAX_M3_1_FLASH_CLOUD),
        (ModelId::OllamaGlm53Cloud, models::ollama::GLM_5_3_CLOUD),
        (ModelId::OllamaGlm53FlashCloud, models::ollama::GLM_5_3_FLASH_CLOUD),
        (ModelId::OllamaMistralLarge4Cloud, models::ollama::MISTRAL_LARGE_4_CLOUD),
        (ModelId::OllamaMuseSparkOpenCloud, models::ollama::MUSE_SPARK_OPEN_CLOUD),
        (ModelId::OllamaDeepSeekV41FlashCloud, models::ollama::DEEPSEEK_V4_1_FLASH_CLOUD),
        (ModelId::OllamaKimiK3Cloud, models::ollama::KIMI_K3_CLOUD),
    ];

    for (model_id, expected_str) in model_pairs {
        assert_eq!(model_id.as_str(), expected_str);
        assert_eq!(ModelId::from_str(expected_str).unwrap(), model_id);
        assert_eq!(model_id.provider(), Provider::OllamaCloud);
        assert!(ModelId::models_for_provider(Provider::OllamaCloud).contains(&model_id));
        assert!(models::ollama::SUPPORTED_MODELS.contains(&expected_str));
        assert!(models::ollama::REASONING_MODELS.contains(&expected_str));

        if matches!(
            model_id,
            ModelId::OllamaGlm53FlashCloud
                | ModelId::OllamaMistralLarge4Cloud
                | ModelId::OllamaMuseSparkOpenCloud
                | ModelId::OllamaDeepSeekV41FlashCloud
        ) {
            assert!(model_id.is_top_tier());
        }

        if matches!(
            model_id,
            ModelId::OllamaGlm53FlashCloud | ModelId::OllamaDeepSeekV41FlashCloud | ModelId::OllamaMinimaxM31FlashCloud
        ) {
            assert!(model_id.is_flash_variant());
            assert!(model_id.is_efficient_variant());
        }

        // Verify display names are not empty
        assert!(!model_id.display_name().is_empty());

        // Verify descriptions are not empty
        assert!(!model_id.description().is_empty());

        // Verify generation is not empty
        assert!(!model_id.generation().is_empty());
    }
}

#[test]
fn test_fallback_models() {
    let fallbacks = ModelId::fallback_models();
    assert!(!fallbacks.is_empty());
    assert!(fallbacks.contains(&ModelId::Gemini38Flash));
    assert!(fallbacks.contains(&ModelId::GPT56Sol));
    assert!(fallbacks.contains(&ModelId::GPT56Sol));
    assert!(fallbacks.contains(&ModelId::ClaudeOpus5));
    assert!(fallbacks.contains(&ModelId::ClaudeSonnet5));
    assert!(fallbacks.contains(&ModelId::ZaiGlm53));
}

#[test]
fn test_provider_local_helpers() {
    assert!(Provider::Ollama.is_local());
    assert!(Provider::LmStudio.is_local());
    assert!(Provider::LlamaCpp.is_local());
    assert!(!Provider::OpenAI.is_local());
    assert!(Provider::Ollama.is_dynamic());
    assert!(Provider::LmStudio.is_dynamic());
    assert!(Provider::LlamaCpp.is_dynamic());
    assert!(Provider::Copilot.is_dynamic());
    assert!(!Provider::OpenAI.is_dynamic());
    assert!(Provider::Ollama.local_install_instructions().is_some());
    assert!(Provider::LmStudio.local_install_instructions().is_some());
    assert!(Provider::LlamaCpp.local_install_instructions().is_some());
    assert!(Provider::OpenAI.local_install_instructions().is_none());
}

#[test]
fn test_core_capability_helpers() {
    assert_eq!(ModelId::XaiGrok46.non_reasoning_variant(), None);
    assert!(ModelId::GPT56Sol.supports_shell_tool());
    assert!(ModelId::GPT56Sol.supports_shell_tool());
    assert!(!ModelId::GPT56Sol.supports_apply_patch_tool());
    assert!(Provider::XAI.supports_reasoning_effort(models::xai::GROK_4_6));
    assert!(ModelId::XaiGrok46.is_reasoning_variant());
}

#[test]
fn catalog_reasoning_does_not_imply_configurable_effort() {
    assert!(Provider::OpenRouter.supports_reasoning("deepseek/deepseek-v4.1-flash-1017"));
    assert!(!Provider::OpenRouter.supports_reasoning_effort("deepseek/deepseek-v4.1-flash-1017"));
    assert!(
        Provider::OpenRouter
            .supported_reasoning_efforts("deepseek/deepseek-v4.1-flash-1017")
            .is_empty()
    );
}

#[test]
#[expect(clippy::cognitive_complexity, reason = "table-driven preset assertions")]
fn test_generated_model_capability_lookup() {
    let gpt54_catalog = model_catalog_entry("openai", "gpt-5.6-sol").expect("gpt-5.4 metadata");
    assert_eq!(gpt54_catalog.context_window, 1_050_000);
    assert!(gpt54_catalog.tool_call);
    assert_eq!(gpt54_catalog.input_modalities, &["text", "image"]);
    let gpt55_catalog = model_catalog_entry("openai", "gpt-5.6-sol").expect("gpt-5.5 metadata");
    assert_eq!(gpt55_catalog.context_window, 1_050_000);
    assert!(gpt55_catalog.tool_call);
    assert_eq!(gpt55_catalog.input_modalities, &["text", "image"]);

    let gemini_catalog = model_catalog_entry("google", "gemini-3.8-flash").expect("gemini-3.8-flash metadata");
    assert_eq!(gemini_catalog.provider, "gemini");
    assert_eq!(gemini_catalog.context_window, 1_048_576);
    let gemini_37_alias = model_catalog_entry("google", "gemini-3.7-flash").expect("Gemini 3.7 alias metadata");
    assert!(gemini_37_alias.description.contains("automatically route to gemini-3.8-flash"));

    let nano_banana =
        model_catalog_entry("google", models::google::GEMINI_NANO_BANANA_2_1).expect("Nano Banana 2.1 metadata");
    assert_eq!(nano_banana.context_window, 131_072);
    assert!(!nano_banana.tool_call);
    assert_eq!(nano_banana.input_modalities, &["text", "image", "video", "pdf"]);
    assert_eq!(nano_banana.reasoning_efforts, &["minimal", "medium", "high"]);
    assert!(models::google::IMAGE_GENERATION_MODELS.contains(&models::google::GEMINI_NANO_BANANA_2_1));
    assert!(model_catalog_entry("google", "gemini-3-pro-image-preview").is_none());

    let nvidia_catalog = model_catalog_entry("nvidia", models::nvidia::DEFAULT_MODEL).expect("NVIDIA metadata");
    assert_eq!(nvidia_catalog.context_window, 1_000_000);
    assert!(nvidia_catalog.reasoning);
    assert!(nvidia_catalog.tool_call);
    assert!(catalog_provider_keys().contains(&"nvidia"));
    let merge_gateway_catalog =
        model_catalog_entry("merge-gateway", models::merge_gateway::DEFAULT_ROUTING).expect("Merge metadata");
    assert_eq!(merge_gateway_catalog.context_window, 128_000);
    assert!(!merge_gateway_catalog.reasoning);
    assert!(merge_gateway_catalog.tool_call);
    assert!(catalog_provider_keys().contains(&"merge-gateway"));
    let merge_gateway_gemini =
        model_catalog_entry("merge-gateway", models::merge_gateway::GOOGLE_GEMINI_3_8_FLASH).expect("Gemini metadata");
    assert_eq!(merge_gateway_gemini.context_window, 1_000_000);
    assert!(merge_gateway_gemini.vision);
    let merge_gateway_argon =
        model_catalog_entry("merge-gateway", models::merge_gateway::GOOGLE_GEMINI_4_ARGON).expect("Argon metadata");
    assert_eq!(merge_gateway_argon.context_window, 1_048_576);
    assert!(merge_gateway_argon.vision);
    assert!(merge_gateway_argon.is_pro);
    let merge_gateway_carbon =
        model_catalog_entry("merge-gateway", models::merge_gateway::GOOGLE_GEMINI_4_CARBON).expect("Carbon metadata");
    assert_eq!(merge_gateway_carbon.context_window, 1_048_576);
    assert!(merge_gateway_carbon.vision);
    assert!(merge_gateway_carbon.is_pro);
    let merge_gateway_hydrogen = model_catalog_entry("merge-gateway", models::merge_gateway::GOOGLE_GEMINI_4_HYDROGEN)
        .expect("Hydrogen metadata");
    assert_eq!(merge_gateway_hydrogen.context_window, 1_048_576);
    assert!(merge_gateway_hydrogen.vision);
    assert!(merge_gateway_hydrogen.is_pro);
    let merge_gateway_neon =
        model_catalog_entry("merge-gateway", models::merge_gateway::GOOGLE_GEMINI_4_NEON).expect("Neon metadata");
    assert_eq!(merge_gateway_neon.context_window, 1_048_576);
    assert!(merge_gateway_neon.vision);
    assert!(merge_gateway_neon.is_pro);
    let gemini_neon = model_catalog_entry("google", "gemini-4-neon").expect("gemini-4-neon metadata");
    assert_eq!(gemini_neon.context_window, 1_048_576);
    assert!(gemini_neon.reasoning);
    assert!(gemini_neon.reasoning_efforts.contains(&"xhigh"));
    assert_eq!(gemini_neon.pricing.input, Some(3e-6));
    assert_eq!(gemini_neon.pricing.output, Some(15e-6));
    let gemini_carbon = model_catalog_entry("google", "gemini-4-carbon").expect("gemini-4-carbon metadata");
    assert_eq!(gemini_carbon.provider, "gemini");
    assert_eq!(gemini_carbon.context_window, 1_048_576);
    assert!(gemini_carbon.reasoning);
    assert!(gemini_carbon.is_pro);
    let merge_gateway_gpt =
        model_catalog_entry("merge-gateway", models::merge_gateway::OPENAI_GPT_5_6_SOL).expect("GPT metadata");
    assert_eq!(merge_gateway_gpt.context_window, 1_100_000);
    assert!(merge_gateway_gpt.vision);
    // Both the native Anthropic model and its Merge Gateway route must resolve
    // in the generated catalog: reasoning-effort and context lookups key on it.
    for (provider, id) in [
        ("anthropic", models::anthropic::CLAUDE_FABLE_5_2),
        ("merge-gateway", models::merge_gateway::ANTHROPIC_CLAUDE_FABLE_5_2),
    ] {
        let entry = model_catalog_entry(provider, id).unwrap_or_else(|| panic!("{provider} {id} catalog entry"));
        assert_eq!(entry.context_window, 1_000_000, "{id}");
        assert!(entry.reasoning, "{id}");
        assert!(!entry.reasoning_efforts.is_empty(), "{id}");
        assert!(entry.is_pro, "{id}");
    }
    let ollama_cloud_catalog =
        model_catalog_entry("ollama", models::ollama::GPT_OSS_20B_CLOUD).expect("Ollama Cloud metadata");
    assert_eq!(ollama_cloud_catalog.context_window, 131_072);
    for model in [
        models::ollama::MISTRAL_LARGE_4_CLOUD,
        models::ollama::MUSE_SPARK_OPEN_CLOUD,
        models::ollama::GLM_5_3_FLASH_CLOUD,
        models::ollama::DEEPSEEK_V4_1_FLASH_CLOUD,
    ] {
        let catalog = model_catalog_entry("ollama", model).expect("Ollama Cloud model metadata");
        assert_eq!(catalog.context_window, 1_000_000);
        assert!(catalog.reasoning);
        assert!(catalog.tool_call);
        assert!(catalog.vision);
        assert_eq!(catalog.input_modalities, &["text", "image"]);
    }
    assert_eq!(
        model_catalog_entry("ollama", models::ollama::GLM_5_3_FLASH_CLOUD)
            .expect("GLM Flash metadata")
            .reasoning_efforts,
        &["low", "high", "max"]
    );

    let xai_catalog = model_catalog_entry("xai", models::xai::GROK_4_6).expect("grok-4.6 metadata");
    assert_eq!(xai_catalog.context_window, 500_000);
    assert!(xai_catalog.reasoning);
    assert!(xai_catalog.tool_call);
    assert_eq!(xai_catalog.input_modalities, &["text", "image"]);

    let openai_models = supported_models_for_provider("openai").expect("openai models");
    assert!(openai_models.contains(&models::GPT_5_6_SOL));
    assert!(catalog_provider_keys().contains(&"openai"));
    let openrouter_models = supported_models_for_provider("openrouter").expect("openrouter models");
    assert!(openrouter_models.contains(&"openai/gpt-6-astra"));
    let meta_models = supported_models_for_provider("meta-ai").expect("Meta AI models");
    assert!(meta_models.contains(&models::meta::MUSE_WONDER_1_0));
    assert!(meta_models.contains(&models::meta::MUSE_WONDER_FULL_1_0));
    assert!(meta_models.contains(&models::meta::MUSE_EMBER_1_0));
    assert!(catalog_provider_keys().contains(&"meta"));
    let meta_catalog = model_catalog_entry("meta", models::meta::MUSE_WONDER_1_0).expect("muse-wonder-1.0 metadata");
    assert_eq!(meta_catalog.context_window, 1_048_576);
    let ember_catalog = model_catalog_entry("meta", models::meta::MUSE_EMBER_1_0).expect("muse-ember-1.0 metadata");
    assert_eq!(ember_catalog.context_window, 1_048_576);
    assert!(ember_catalog.reasoning);
    assert!(ember_catalog.tool_call);
    assert_eq!(ember_catalog.input_modalities, &["text", "image", "video", "audio", "pdf"]);
    assert_eq!(ember_catalog.pricing.input, Some(1e-7));
    assert_eq!(ember_catalog.pricing.output, Some(5e-7));
    assert_eq!(ember_catalog.pricing.cache_read, Some(4e-9));
    let _opencode_zen_models = supported_models_for_provider("opencode-zen");
    let opencode_go_models = supported_models_for_provider("opencode-go").expect("opencode go models");
    assert!(opencode_go_models.contains(&models::opencode_go::MINIMAX_M3));
    let xai_models = supported_models_for_provider("xai").expect("xai models");
    assert!(xai_models.contains(&models::xai::GROK_4_6));
    assert!(catalog_provider_keys().contains(&"xai"));

    assert_eq!(ModelId::GPT56Sol.input_modalities(), &["text", "image"]);
    assert_eq!(ModelId::GPT56Sol.input_modalities(), &["text", "image"]);
    assert_eq!(ModelId::Gemini38Flash.input_modalities(), &["text", "image", "video", "audio", "pdf"]);
    assert_eq!(ModelId::ClaudeOpus5.input_modalities(), &["text", "image"]);

    assert!(ModelId::GPT56Sol.supports_tool_calls());
    assert!(ModelId::GPT56Sol.supports_tool_calls());
    assert!(ModelId::Gemini38Flash.supports_tool_calls());
}

#[test]
fn test_gpt_5_5_dated_alias_round_trips_to_gpt55_capabilities() {
    assert_eq!(ModelId::from_str(models::openai::GPT_5_6_SOL).unwrap(), ModelId::GPT56Sol);
    assert_eq!(ModelId::GPT56Sol.input_modalities(), &["text", "image"]);
    assert!(
        models::openai::RESPONSES_API_MODELS.contains(&models::openai::GPT_5_6_SOL),
        "dated GPT-5.5 alias should stay on the Responses API path"
    );
    assert!(
        Provider::OpenAI.supports_reasoning_effort(models::openai::GPT_5_6_SOL),
        "dated GPT-5.5 alias should inherit reasoning-effort support"
    );
    assert!(
        Provider::OpenAI.supports_service_tier(models::openai::GPT_5_6_SOL),
        "dated GPT-5.5 alias should inherit service-tier support"
    );
}

#[test]
fn test_minimax_m31_flash_routes_and_reasoning_metadata() {
    let native = ModelId::from_str("MiniMax-M3.1-Flash").expect("native MiniMax M3.1 Flash");
    assert_eq!(native, ModelId::MinimaxM31Flash);
    assert_eq!(native.provider(), Provider::Minimax);
    assert!(Provider::Minimax.supports_reasoning(native.as_str().as_ref()));
    assert!(Provider::Minimax.supports_reasoning_effort(native.as_str().as_ref()));

    let merge_route = models::merge_gateway::MINIMAX_M3_1_FLASH;
    assert_eq!(ModelId::from_str(merge_route), Ok(ModelId::MergeGatewayMinimaxM31Flash));
    assert!(models::merge_gateway::route_uses_thinking_budget(merge_route));
    assert!(models::merge_gateway::REASONING_MODELS.contains(&merge_route));
    assert!(Provider::MergeGateway.supports_reasoning_effort(merge_route));

    let openrouter = ModelId::from_str("minimax/minimax-m3.1-flash:free").expect("OpenRouter free listing");
    assert_eq!(openrouter, ModelId::OpenRouterMinimaxM31FlashFree);
    assert_eq!(openrouter.provider(), Provider::OpenRouter);
    assert!(openrouter.is_flash_variant());
    assert!(openrouter.is_efficient_variant());
    assert_eq!(
        Provider::OpenRouter.supported_reasoning_efforts(openrouter.as_str().as_ref()),
        ["low", "medium", "high", "xhigh", "max"]
    );

    // Ollama Cloud route serves the same model; reasoning readiness comes
    // from the Ollama REASONING_MODELS list, while structured reasoning
    // efforts are not available on the boolean `think` wire.
    let ollama_cloud =
        ModelId::from_str(models::ollama::MINIMAX_M3_1_FLASH_CLOUD).expect("Ollama Cloud MiniMax M3.1 Flash");
    assert_eq!(ollama_cloud, ModelId::OllamaMinimaxM31FlashCloud);
    assert_eq!(ModelId::OllamaMinimaxM31FlashCloud.as_str(), models::ollama::MINIMAX_M3_1_FLASH_CLOUD);
    assert_eq!(ollama_cloud.provider(), Provider::OllamaCloud);
    assert!(models::ollama::REASONING_MODELS.contains(&ollama_cloud.as_str().as_ref()));
    assert!(!Provider::OllamaCloud.supports_reasoning_effort(ollama_cloud.as_str().as_ref()));
    assert!(ollama_cloud.is_flash_variant());
    assert!(ollama_cloud.is_efficient_variant());
}

#[test]
fn test_merge_gateway_haiku_55_stays_out_of_reasoning() {
    // The gateway has no vendor serving reasoning jointly with tools for
    // `anthropic/claude-haiku-5-5`: every reasoning classifier must agree it
    // is non-reasoning so effort is omitted instead of 400ing.
    let route = models::merge_gateway::ANTHROPIC_CLAUDE_HAIKU_5_5;
    assert!(!models::merge_gateway::route_uses_thinking_budget(route));
    assert!(!models::merge_gateway::route_supports_reasoning(route));
    assert!(!models::merge_gateway::REASONING_MODELS.contains(&route));
    assert!(!models::merge_gateway::THINKING_BUDGET_ROUTES.contains(&route));
    assert!(!Provider::MergeGateway.supports_reasoning(route));
    assert!(!Provider::MergeGateway.supports_reasoning_effort(route));
    assert!(Provider::MergeGateway.supported_reasoning_efforts(route).is_empty());
    // Control: a reasoning route still advertises thinking-budget support.
    let sonnet = models::merge_gateway::ANTHROPIC_CLAUDE_SONNET_5_5;
    assert!(models::merge_gateway::route_uses_thinking_budget(sonnet));
    assert!(models::merge_gateway::route_supports_reasoning(sonnet));
    assert!(Provider::MergeGateway.supports_reasoning_effort(sonnet));
}

#[test]
fn test_gpt_61_sol_openai_and_merge_gateway() {
    // OpenAI native route
    assert_eq!(ModelId::from_str(models::openai::GPT_6_1_SOL).unwrap(), ModelId::GPT61Sol);
    assert_eq!(ModelId::GPT61Sol.as_str(), models::openai::GPT_6_1_SOL);
    assert_eq!(ModelId::GPT61Sol.display_name(), "GPT-6.1 Sol");
    assert!(models::openai::SUPPORTED_MODELS.contains(&models::openai::GPT_6_1_SOL));
    assert!(models::openai::REASONING_MODELS.contains(&models::openai::GPT_6_1_SOL));
    assert!(models::openai::RESPONSES_API_MODELS.contains(&models::openai::GPT_6_1_SOL));
    assert!(Provider::OpenAI.supports_service_tier(models::openai::GPT_6_1_SOL));
    assert!(ModelId::GPT61Sol.is_top_tier());
    assert_eq!(ModelId::GPT61Sol.generation(), "6.1");

    // Merge Gateway route
    assert_eq!(
        ModelId::from_str(models::merge_gateway::OPENAI_GPT_6_1_SOL).unwrap(),
        ModelId::MergeGatewayOpenAIGpt61Sol
    );
    assert_eq!(ModelId::MergeGatewayOpenAIGpt61Sol.as_str(), models::merge_gateway::OPENAI_GPT_6_1_SOL);
    assert!(models::merge_gateway::SUPPORTED_MODELS.contains(&models::merge_gateway::OPENAI_GPT_6_1_SOL));
    assert!(models::merge_gateway::REASONING_MODELS.contains(&models::merge_gateway::OPENAI_GPT_6_1_SOL));
    assert!(models::merge_gateway::REASONING_EFFORT_ROUTES.contains(&models::merge_gateway::OPENAI_GPT_6_1_SOL));
    assert_eq!(ModelId::MergeGatewayOpenAIGpt61Sol.generation(), "6.1");
    assert!(ModelId::MergeGatewayOpenAIGpt61Sol.is_top_tier());
}

#[test]
fn test_gpt_61_terra_openai_and_merge_gateway() {
    // OpenAI native route
    assert_eq!(ModelId::from_str(models::openai::GPT_6_1_TERRA).unwrap(), ModelId::GPT61Terra);
    assert_eq!(ModelId::GPT61Terra.as_str(), models::openai::GPT_6_1_TERRA);
    assert_eq!(ModelId::GPT61Terra.display_name(), "GPT-6.1 Terra");
    assert!(models::openai::SUPPORTED_MODELS.contains(&models::openai::GPT_6_1_TERRA));
    assert!(models::openai::REASONING_MODELS.contains(&models::openai::GPT_6_1_TERRA));
    assert!(models::openai::RESPONSES_API_MODELS.contains(&models::openai::GPT_6_1_TERRA));
    assert!(Provider::OpenAI.supports_service_tier(models::openai::GPT_6_1_TERRA));
    assert!(!ModelId::GPT61Terra.is_top_tier());
    assert_eq!(ModelId::GPT61Terra.generation(), "6.1");
    assert!(crate::core::prompt_cache::supports_openai_explicit_prompt_cache(models::openai::GPT_6_1_TERRA));
    // Balanced tier slots between Sol and Luna, mirroring the GPT-5.6 chain.
    assert_eq!(ModelId::GPT61Sol.preferred_lightweight_variant(), Some(ModelId::GPT61Terra));
    assert_eq!(ModelId::GPT61Terra.preferred_lightweight_variant(), Some(ModelId::GPT6Luna));

    // Merge Gateway route
    assert_eq!(
        ModelId::from_str(models::merge_gateway::OPENAI_GPT_6_1_TERRA).unwrap(),
        ModelId::MergeGatewayOpenAIGpt61Terra
    );
    assert_eq!(ModelId::MergeGatewayOpenAIGpt61Terra.as_str(), models::merge_gateway::OPENAI_GPT_6_1_TERRA);
    assert!(models::merge_gateway::SUPPORTED_MODELS.contains(&models::merge_gateway::OPENAI_GPT_6_1_TERRA));
    assert!(models::merge_gateway::REASONING_MODELS.contains(&models::merge_gateway::OPENAI_GPT_6_1_TERRA));
    assert!(models::merge_gateway::REASONING_EFFORT_ROUTES.contains(&models::merge_gateway::OPENAI_GPT_6_1_TERRA));
    assert_eq!(ModelId::MergeGatewayOpenAIGpt61Terra.generation(), "6.1");
    assert!(ModelId::MergeGatewayOpenAIGpt61Terra.is_top_tier());
    assert_eq!(
        ModelId::MergeGatewayOpenAIGpt61Sol.preferred_lightweight_variant(),
        Some(ModelId::MergeGatewayOpenAIGpt61Terra)
    );
}

#[test]
fn test_service_tier_ultrafast_supported_on_openai_compatibles_only() {
    use crate::core::OpenAIServiceTier;

    assert_eq!(OpenAIServiceTier::parse("ultrafast"), Some(OpenAIServiceTier::Ultrafast));
    // Native OpenAI curated model
    assert!(Provider::OpenAI.supports_service_tier(models::openai::GPT_6_1_SOL));
    // Merge Gateway openai/ routes proxy OpenAI service tiers including ultrafast
    assert!(Provider::MergeGateway.supports_service_tier(models::merge_gateway::OPENAI_GPT_6_1_SOL));
    assert!(!Provider::MergeGateway.supports_service_tier(models::merge_gateway::MINIMAX_H3));
    // Other OpenAI-compatible providers accept service_tier
    assert!(Provider::XAI.supports_service_tier("grok-4.7"));
    assert!(Provider::Vercel.supports_service_tier("openai/gpt-6-astra"));
    // Native non-compat APIs do not
    assert!(!Provider::Anthropic.supports_service_tier(models::anthropic::CLAUDE_SONNET_5));
    assert!(!Provider::Gemini.supports_service_tier(models::GEMINI_3_8_FLASH));
    assert!(!Provider::Copilot.supports_service_tier(models::copilot::AUTO));
}

#[test]
fn test_service_tier_value_ultrafast_is_native_openai_only() {
    use crate::core::OpenAIServiceTier;

    // Native OpenAI: every tier allowed on supported models.
    assert!(Provider::OpenAI.supports_service_tier_value(models::openai::GPT_6_1_SOL, OpenAIServiceTier::Flex));
    assert!(Provider::OpenAI.supports_service_tier_value(models::openai::GPT_6_1_SOL, OpenAIServiceTier::Priority));
    assert!(Provider::OpenAI.supports_service_tier_value(models::openai::GPT_6_1_SOL, OpenAIServiceTier::Ultrafast));
    assert!(Provider::OpenAI.supports_service_tier_value(models::openai::GPT_6_ASTRA, OpenAIServiceTier::Ultrafast));
    assert!(Provider::OpenAI.supports_service_tier_value(models::openai::GPT_6_2_ASTRA, OpenAIServiceTier::Ultrafast));
    assert!(Provider::OpenAI.supports_service_tier_value(models::openai::GPT_6_2_SOL, OpenAIServiceTier::Ultrafast));
    for model in ["gpt-5", "gpt-5.6-sol", "gpt-6-astra-pro", "gpt-6.1-sol-preview"] {
        assert!(!Provider::OpenAI.supports_service_tier_value(model, OpenAIServiceTier::Ultrafast), "{model}");
    }
    // ... but not on models outside the tier allowlist.
    assert!(!Provider::OpenAI.supports_service_tier_value(models::openai::GPT_OSS_20B, OpenAIServiceTier::Ultrafast));
    // Compat providers accept flex/priority yet must never offer ultrafast.
    assert!(
        Provider::MergeGateway
            .supports_service_tier_value(models::merge_gateway::OPENAI_GPT_6_1_SOL, OpenAIServiceTier::Flex)
    );
    assert!(
        !Provider::MergeGateway
            .supports_service_tier_value(models::merge_gateway::OPENAI_GPT_6_1_SOL, OpenAIServiceTier::Ultrafast)
    );
    assert!(Provider::XAI.supports_service_tier_value("grok-4.7", OpenAIServiceTier::Priority));
    assert!(!Provider::XAI.supports_service_tier_value("grok-4.7", OpenAIServiceTier::Ultrafast));
    // Native non-compat APIs support no tier value.
    assert!(!Provider::Anthropic.supports_service_tier_value("claude-sonnet-5", OpenAIServiceTier::Flex));
}

#[test]
fn test_model_helpers_include_curated_opencode_models() {
    let zen_models = model_helpers::supported_for("opencode-zen").expect("opencode zen helpers");
    assert!(zen_models.contains(&models::opencode_zen::GPT_5_6_SOL));
    assert!(zen_models.contains(&models::opencode_zen::CLAUDE_SONNET_5));
    assert!(!zen_models.contains(&models::opencode_zen::GPT_5_6));
    assert_eq!(model_helpers::default_for("opencode-zen"), Some(models::opencode_zen::DEFAULT_MODEL));

    let go_models = model_helpers::supported_for("opencode-go").expect("opencode go helpers");
    assert!(go_models.contains(&models::opencode_go::MINIMAX_M3));
    assert!(go_models.contains(&models::opencode_go::GLM_5_3));
    assert_eq!(model_helpers::default_for("opencode-go"), Some(models::opencode_go::DEFAULT_MODEL));
    assert!(model_helpers::is_valid("merge-gateway", "deepseek/deepseek-v4-pro"));
    assert!(!model_helpers::is_valid("merge-gateway", "   "));
}

#[test]
fn test_enum_variants_match_all_models_collection() {
    let src = include_str!("model_id.rs");
    let mut in_enum = false;
    let mut enum_variants = std::collections::BTreeSet::new();

    for raw in src.lines() {
        let line = raw.trim();
        if line.starts_with("pub enum ModelId") {
            in_enum = true;
            continue;
        }
        if in_enum && line.starts_with('}') {
            break;
        }
        if !in_enum || line.is_empty() || line.starts_with("//") || line.starts_with("///") || line.starts_with("#[") {
            continue;
        }
        if let Some((name, _)) = line.split_once(',') {
            let variant_name = name.trim().to_string();
            // Custom is a runtime-only variant not included in all_models()
            if !variant_name.starts_with("Custom") {
                enum_variants.insert(variant_name);
            }
        }
    }

    let all_models_vec = ModelId::all_models();
    let all_models: std::collections::BTreeSet<String> =
        all_models_vec.iter().map(|model| format!("{model:?}")).collect();

    assert_eq!(all_models_vec.len(), all_models.len(), "all_models should not contain duplicate variants");
    let only_in_all: Vec<_> = all_models.difference(&enum_variants).cloned().collect();
    let only_in_enum: Vec<_> = enum_variants.difference(&all_models).cloned().collect();
    assert!(
        all_models == enum_variants,
        "all_models and enum_variants should match. only_in_all={:?} only_in_enum={:?} all_models={:?} enum_variants={:?}",
        only_in_all,
        only_in_enum,
        all_models,
        enum_variants
    );
}

#[test]
fn test_all_models_have_non_empty_metadata_and_parse() {
    for model in ModelId::all_models() {
        assert!(!model.as_str().is_empty());
        assert!(!model.display_name().is_empty());
        assert!(!model.description().is_empty());
        assert!(!model.generation().is_empty());
        let parsed = match model {
            ModelId::OpenCodeGoMinimaxM3 => ModelId::from_str("opencode-go/minimax-m3"),
            // LlamaCpp/Ollama GPT-OSS-20B share the same model string as OpenAI's variant;
            // `gpt-oss-20b` resolves to OpenAIGptOss20b first.
            ModelId::LlamaCppGptOss20b | ModelId::OllamaGptOss20b => continue,
            // GLM-5.2 is shared with OpenRouter; bare parsing preserves the
            // existing OpenRouter precedence.
            ModelId::NvidiaNemotron3Ultra550bA55b => continue,
            // OpenCode Go routes Grok 4.5 through a prefix, while the bare
            // model id remains owned by xAI.
            ModelId::OpenCodeGoGlm53 | ModelId::OpenCodeGoGpt56Luna | ModelId::OpenCodeGoKimiK3 => continue,
            // Merge Gateway deliberately reuses upstream provider/model ids;
            // bare parsing preserves OpenRouter precedence for overlapping ids.
            ModelId::MergeGatewayAnthropicClaudeOpus5
            | ModelId::MergeGatewayAnthropicClaudeOpus55
            | ModelId::MergeGatewayAnthropicClaudeSonnet5
            | ModelId::MergeGatewayAnthropicClaudeSonnet55
            | ModelId::MergeGatewayGoogleGemini38Flash
            | ModelId::MergeGatewayOpenAIGpt6Astra
            | ModelId::MergeGatewayOpenAIGpt6Sol
            | ModelId::MergeGatewayOpenAIGpt6Luna
            | ModelId::MergeGatewayDeepseekFlash
            | ModelId::MergeGatewayMetaMuseSparkOpen => continue,
            // Vercel AI Gateway reuses `vendor/model` ids that overlap with
            // OpenRouter/Merge Gateway; bare parsing preserves the existing
            // precedence and explicit provider configuration selects Vercel.
            ModelId::VercelAnthropicClaudeSonnet5
            | ModelId::VercelAnthropicClaudeOpus5
            | ModelId::VercelAnthropicClaudeOpus55
            | ModelId::VercelOpenAiGpt6Astra
            | ModelId::VercelOpenAiGpt56Sol
            | ModelId::VercelOpenAiGpt56Luna
            | ModelId::VercelOpenAiGpt6Sol
            | ModelId::VercelOpenAiGpt6Luna
            | ModelId::VercelGoogleGemini38Flash
            | ModelId::VercelDeepseekFlash
            | ModelId::VercelMoonshotaiKimiK3 => continue,
            _ => ModelId::from_str(&model.as_str()),
        };
        assert_eq!(parsed.unwrap(), model);
    }
}

#[test]
fn from_config_accepts_custom_provider_model() {
    let custom = crate::core::CustomProviderConfig {
        name: "zen-free".to_string(),
        display_name: "Zen Free".to_string(),
        base_url: "https://opencode.ai/zen/v1".to_string(),
        context_window: None,
        api_key_env: "OPENCODE_API_KEY".to_string(),
        auth: None,
        model: "".to_string(),
        models: vec!["deepseek-flash-free".to_string(), "x-preview-f-free".to_string()],
        ..crate::core::CustomProviderConfig::default()
    };

    let parsed =
        ModelId::from_config("x-preview-f-free", "zen-free", &Default::default(), std::slice::from_ref(&custom))
            .unwrap();
    assert_eq!(parsed, ModelId::Custom("zen-free".to_string(), "x-preview-f-free".to_string()));
    assert_eq!(parsed.as_str(), "x-preview-f-free");

    // Case-insensitive provider matching.
    let parsed = ModelId::from_config("x-preview-f-free", "Zen-Free", &Default::default(), &[custom]).unwrap();
    assert_eq!(parsed, ModelId::Custom("zen-free".to_string(), "x-preview-f-free".to_string()));
}

#[test]
fn from_config_accepts_provider_override_model() {
    let mut overrides = std::collections::BTreeMap::new();
    overrides.insert(
        "opencode-zen".to_string(),
        crate::core::ProviderOverrideConfig {
            models: vec!["my-fine-tuned-gpt".to_string()],
            base_url: None,
            api_key_env: None,
        },
    );

    let parsed = ModelId::from_config("my-fine-tuned-gpt", "opencode-zen", &overrides, &[]).unwrap();
    assert_eq!(parsed, ModelId::Custom("opencode-zen".to_string(), "my-fine-tuned-gpt".to_string()));
}

#[test]
fn from_config_rejects_custom_model_for_unrelated_provider() {
    let custom = crate::core::CustomProviderConfig {
        name: "zen-free".to_string(),
        display_name: "Zen Free".to_string(),
        base_url: "https://opencode.ai/zen/v1".to_string(),
        context_window: None,
        api_key_env: "OPENCODE_API_KEY".to_string(),
        auth: None,
        model: "".to_string(),
        models: vec!["x-preview-f-free".to_string()],
        ..crate::core::CustomProviderConfig::default()
    };

    // The model exists for zen-free but not for openai: standard parsing must fail.
    assert!(ModelId::from_config("x-preview-f-free", "openai", &Default::default(), &[custom]).is_err());
}

#[test]
fn from_config_falls_through_to_catalog_for_known_models() {
    let parsed = ModelId::from_config("gpt-5.6-sol", "openai", &Default::default(), &[]).unwrap();
    assert_eq!(parsed, ModelId::GPT56Sol);
}

#[test]
fn catalog_fallbacks_preserve_provider_and_are_acyclic() {
    for model in ModelId::all_models() {
        let mut seen = vec![model.clone()];
        let mut current = model.clone();
        while let Some(next) = current.preferred_lightweight_variant() {
            assert_eq!(next.provider(), model.provider());
            assert!(!seen.contains(&next), "fallback cycle for {model}");
            seen.push(next.clone());
            current = next;
        }
    }
}

#[test]
fn missing_catalog_routes_have_no_speculative_fallback_or_tier() {
    for model in [
        ModelId::CopilotGPT52Codex,
        ModelId::CopilotGPT54,
        ModelId::MoonshotKimiK31Pro,
        ModelId::MoonshotKimiK3,
    ] {
        assert!(!model.is_pro_variant(), "{model}");
        assert!(model.preferred_lightweight_variant().is_none(), "{model}");
    }
}
