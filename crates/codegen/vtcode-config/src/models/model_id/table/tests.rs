use std::str::FromStr;

use crate::constants::models;
use crate::models::Provider;

use super::ModelId;

/// Providers whose model ids intentionally do not round-trip through
/// `from_str`: their `as_str()` values are bare ids that collide with (and
/// resolve to) native provider variants. They are reachable only through
/// picker selection or provider prefixes (`opencode*/`).
fn round_trip_exempt(model: &ModelId) -> bool {
    matches!(model.provider(), Provider::OpenCodeZen | Provider::OpenCodeGo | Provider::Qwen)
        || *model == ModelId::LlamaCppGptOss20b
        // HF GPT-OSS rows keep synthetic `:huggingface` identities because bare
        // ids resolve to OpenRouter first; bare ids parse via parse aliases.
        || matches!(model, ModelId::HuggingFaceOpenAIGptOss20b | ModelId::HuggingFaceOpenAIGptOss120b)
        || matches!(
            model,
            ModelId::MergeGatewayAnthropicClaudeOpus5
                | ModelId::MergeGatewayAnthropicClaudeOpus55
                | ModelId::MergeGatewayAnthropicClaudeOpus56
                | ModelId::MergeGatewayAnthropicClaudeSonnet5
                | ModelId::MergeGatewayAnthropicClaudeSonnet55
                | ModelId::MergeGatewayAnthropicClaudeSonnet56
                | ModelId::MergeGatewayGoogleGemini38Flash
                | ModelId::MergeGatewayOpenAIGpt62Astra
                | ModelId::MergeGatewayOpenAIGpt62Sol
                | ModelId::MergeGatewayOpenAIGpt6Astra
                | ModelId::MergeGatewayOpenAIGpt6Sol
                | ModelId::MergeGatewayOpenAIGpt61Sol
                | ModelId::MergeGatewayOpenAIGpt6Luna
                | ModelId::MergeGatewayDeepseekFlash
                | ModelId::MergeGatewayMetaMuseSparkOpen
        )
        || matches!(
            model,
            ModelId::VercelAnthropicClaudeSonnet5
                | ModelId::VercelAnthropicClaudeOpus5
                | ModelId::VercelAnthropicClaudeOpus55
                | ModelId::VercelAnthropicClaudeSonnet56
                | ModelId::VercelAnthropicClaudeOpus56
                | ModelId::VercelOpenAiGpt6Astra
                | ModelId::VercelOpenAiGpt56Sol
                | ModelId::VercelOpenAiGpt56Luna
                | ModelId::VercelOpenAiGpt6Sol
                | ModelId::VercelOpenAiGpt6Luna
                | ModelId::VercelGoogleGemini38Flash
                | ModelId::VercelDeepseekFlash
                | ModelId::VercelMoonshotaiKimiK3
        )
}

#[test]
fn all_models_round_trip_through_from_str() {
    for model in ModelId::all_models() {
        if round_trip_exempt(&model) {
            continue;
        }
        let id = model.as_str();
        let parsed =
            ModelId::from_str(&id).unwrap_or_else(|err| panic!("failed to parse {id} back into {model:?}: {err}"));
        assert_eq!(parsed, model, "round-trip mismatch for id {id}");
    }
}

#[test]
fn every_non_openrouter_model_is_in_the_table() {
    for model in ModelId::all_models() {
        if model.provider() == Provider::OpenRouter {
            continue;
        }
        assert!(model.table_id().is_some(), "{model:?} is missing from the model_id_table! invocation");
    }
}

#[test]
fn parse_aliases_resolve_to_canonical_variants() {
    let cases: &[(&str, ModelId)] = &[
        (models::GPT, ModelId::GPT56Sol),
        (models::openai::GPT_5_6_SOL, ModelId::GPT56Sol),
        (models::CLAUDE_SONNET_5, ModelId::ClaudeSonnet5),
        (models::mistral::MISTRAL_LARGE_4, ModelId::MistralLarge4),
        ("mistral-large-2610", ModelId::MistralLarge4),
        ("mistral-large-4-0", ModelId::MistralLarge4),
        // Retired 1017 snapshot id resolves to the 1214 variant with the
        // pre-roll precedence (OpenRouter before the Merge Gateway table).
        ("deepseek/deepseek-v4.1-flash-1017", ModelId::OpenRouterDeepSeekFlash),
    ];
    for (alias, expected) in cases {
        let parsed = ModelId::from_str(alias).unwrap_or_else(|err| panic!("alias {alias} failed to parse: {err}"));
        assert_eq!(&parsed, expected, "alias {alias} resolved incorrectly");
    }
}

#[test]
fn derived_parse_resolves_rows_that_omit_parse() {
    // Rows without a `parse` field derive their resolve arm from `id`; rows
    // with an explicit list resolve only those strings; `parse: []` is
    // picker-only and must not resolve from the table.
    for model in [ModelId::ClaudeFable52, ModelId::MergeGatewayAnthropicClaudeFable52] {
        let id = model.as_str();
        assert_eq!(ModelId::from_str(&id).expect("derived parse"), model, "{id}");
    }

    // Picker-only: the OpenCode Go bare id is not in the table's parse arms,
    // so it resolves to the native Moonshot variant instead of OpenCode Go.
    // Only the `opencode-go/` prefix reaches the OpenCode Go row.
    assert_eq!(
        ModelId::from_str(models::opencode_go::KIMI_K3).unwrap(),
        ModelId::MoonshotKimiK3,
        "a bare picker-only id must not resolve to the OpenCode Go row"
    );
    assert_eq!(
        ModelId::from_str(&format!("opencode-go/{}", models::opencode_go::KIMI_K3)).unwrap(),
        ModelId::OpenCodeGoKimiK3
    );
}

#[test]
fn shared_gpt_oss_20b_id_resolves_to_openai() {
    assert_eq!(models::openai::GPT_OSS_20B, models::llamacpp::GPT_OSS_20B);
    assert_eq!(ModelId::from_str(models::llamacpp::GPT_OSS_20B).unwrap(), ModelId::OpenAIGptOss20b);
}

#[test]
fn latest_flagship_selects_newest_top_tier_first_in_catalog() {
    // Pinned values document intent; when a newer generation ships, update
    // these alongside the DEFAULT_MODEL constants below (deliberate review).
    assert_eq!(
        ModelId::latest_flagship(Provider::OpenAI).map(|model| model.as_str().into_owned()),
        Some(models::openai::GPT_6_3_ASTRA.to_string())
    );
    assert_eq!(
        ModelId::latest_flagship(Provider::Anthropic).map(|model| model.as_str().into_owned()),
        Some(models::anthropic::CLAUDE_OPUS_5_6.to_string()),
        "the Anthropic flagship is the newest Opus tier, not a same-generation Sonnet sibling"
    );
    for provider in [Provider::OpenAI, Provider::Anthropic] {
        let flagship = ModelId::latest_flagship(provider).expect("flagship exists");
        if provider == Provider::Anthropic {
            assert!(
                flagship.as_str().starts_with("claude-opus-"),
                "Anthropic flagship {} must stay on the Opus tier line (update flagship_tier_rank when a new tier ships)",
                flagship.as_str()
            );
        }
        assert!(flagship.is_top_tier());
        assert_eq!(flagship.provider(), provider);
        for model in ModelId::all_models() {
            if model.provider() == provider && model.is_top_tier() {
                assert!(
                    model.generation_sort_key() >= flagship.generation_sort_key(),
                    "{provider:?} flagship {} is not the newest generation",
                    flagship.as_str()
                );
            }
        }
    }
}

#[test]
fn provider_default_models_track_latest_flagship() {
    // Anti-rot: curated defaults must equal the dynamic flagship. A catalog
    // advance turns this red until a human reviews cost/behavior impact and
    // bumps the constants deliberately.
    assert_eq!(
        models::openai::DEFAULT_MODEL.to_string(),
        ModelId::latest_flagship(Provider::OpenAI)
            .expect("openai flagship")
            .as_str()
            .into_owned()
    );
    assert_eq!(
        models::anthropic::DEFAULT_MODEL.to_string(),
        ModelId::latest_flagship(Provider::Anthropic)
            .expect("anthropic flagship")
            .as_str()
            .into_owned()
    );
}

#[test]
fn local_providers_have_no_flagship_fallback() {
    assert_eq!(ModelId::latest_flagship(Provider::Ollama), None);
    assert_eq!(ModelId::latest_flagship(Provider::LmStudio), None);
}
