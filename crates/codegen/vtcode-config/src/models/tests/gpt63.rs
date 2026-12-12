use std::str::FromStr;

use crate::constants::models;
use crate::models::{ModelId, Provider, ProviderModelSupport, model_catalog_entry};

#[test]
fn gpt_63_openai_native_supports_persistent_reasoning() {
    let id = models::openai::GPT_6_3_ASTRA;
    assert_eq!(ModelId::from_str(id).unwrap(), ModelId::GPT63Astra);
    assert_eq!(ModelId::GPT63Astra.as_str(), id);
    assert_eq!(ModelId::GPT63Astra.display_name(), "GPT-6.3 Astra");
    assert!(models::openai::SUPPORTED_MODELS.contains(&id));
    assert!(models::openai::REASONING_MODELS.contains(&id));
    assert!(models::openai::RESPONSES_API_MODELS.contains(&id));
    assert!(models::openai::PERSISTENT_REASONING_MODELS.contains(&id));
    assert!(models::openai::supports_persistent_reasoning(id));
    assert!(!models::openai::STREAMING_REQUIRED_MODELS.contains(&id));
    assert!(Provider::OpenAI.supports_service_tier(id));
    // GPT-6.3 Astra supports Fast mode but not Ultrafast mode.
    assert!(!Provider::OpenAI.supports_service_tier_value(id, crate::core::OpenAIServiceTier::Ultrafast));
    assert!(Provider::OpenAI.supports_persistent_reasoning(id));
    assert!(ModelId::GPT63Astra.is_top_tier());
    assert_eq!(ModelId::GPT63Astra.generation(), "6.3");
    assert!(ModelId::GPT63Astra.generation_at_least("6.2"));
    assert!(crate::core::prompt_cache::supports_openai_explicit_prompt_cache(id));
    assert_eq!(ModelId::GPT63Astra.preferred_lightweight_variant(), Some(ModelId::GPT62Sol));

    let catalog = model_catalog_entry("openai", id).expect("OpenAI 6.3 catalog entry");
    assert!(catalog.reasoning);
    assert!(catalog.vision);
    assert_eq!(catalog.context_window, 1_050_000);
    assert_eq!(catalog.max_output_tokens(), Some(128_000));
    assert!(catalog.input_modalities.contains(&"audio"));
    assert_eq!(catalog.reasoning_efforts, ["low", "medium", "high", "xhigh", "max", "persistent"]);
}

#[test]
fn persistent_reasoning_is_rejected_outside_supported_native_models() {
    for model in [
        models::openai::GPT_6_2_ASTRA,
        models::openai::GPT_6_2_SOL,
        models::openai::GPT_6_ASTRA,
        models::openai::GPT_6_1_SOL,
        models::openai::GPT_5_6_SOL,
        "gpt-unknown",
    ] {
        assert!(
            !Provider::OpenAI.supports_persistent_reasoning(model),
            "native OpenAI must not advertise persistent reasoning for {model}"
        );
        assert!(!models::openai::supports_persistent_reasoning(model));
    }
    for provider in [
        Provider::Anthropic,
        Provider::MergeGateway,
        Provider::OpenRouter,
        Provider::Gemini,
    ] {
        assert!(
            !provider.supports_persistent_reasoning(models::openai::GPT_6_3_ASTRA),
            "{provider} must not advertise persistent reasoning"
        );
    }
}

#[test]
fn gpt_63_merge_gateway_route_does_not_advertise_persistent() {
    let route = models::merge_gateway::OPENAI_GPT_6_3_ASTRA;
    assert_eq!(ModelId::from_str(route).unwrap(), ModelId::MergeGatewayOpenAIGpt63Astra);
    assert_eq!(ModelId::MergeGatewayOpenAIGpt63Astra.as_str(), route);
    assert_eq!(ModelId::MergeGatewayOpenAIGpt63Astra.display_name(), "GPT-6.3 Astra (Merge Gateway)");
    assert!(models::merge_gateway::SUPPORTED_MODELS.contains(&route));
    assert!(models::merge_gateway::REASONING_MODELS.contains(&route));
    assert!(models::merge_gateway::REASONING_EFFORT_ROUTES.contains(&route));
    assert_eq!(ModelId::MergeGatewayOpenAIGpt63Astra.generation(), "6.3");
    assert!(ModelId::MergeGatewayOpenAIGpt63Astra.is_top_tier());
    assert!(!Provider::MergeGateway.supports_persistent_reasoning(route));

    let catalog = model_catalog_entry("merge-gateway", route).expect("Merge Gateway 6.3 catalog entry");
    assert!(catalog.reasoning);
    assert!(catalog.vision);
    assert_eq!(catalog.context_window, 1_050_000);
    assert_eq!(catalog.reasoning_efforts, ["low", "medium", "high", "xhigh", "max"]);
    assert!(!catalog.reasoning_efforts.contains(&"persistent"));
}
