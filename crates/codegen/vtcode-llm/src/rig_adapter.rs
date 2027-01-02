use rig::providers::gemini::completion::gemini_api_types::ThinkingConfig;
use serde_json::{Value, json};
use vtcode_config::models::Provider;
use vtcode_config::types::ReasoningEffortLevel;

use crate::provider::LLMError;
use crate::reasoning_effort::ReasoningEffortMapper;

/// Check that the route accepts `effort` exactly; nothing is coerced or dropped.
///
/// `supported` comes from the catalog for built-in models and from the
/// provider's advertised levels for custom routes.
pub(crate) fn validate_reasoning_effort(
    provider: Provider,
    model: &str,
    effort: ReasoningEffortLevel,
    supported: &[&str],
) -> Result<(), LLMError> {
    if let Err(error) = ReasoningEffortMapper::map(effort, supported, false) {
        return Err(invalid_request(error.to_string()));
    }
    // Persistent reasoning is not an effort value: only the native OpenAI
    // Responses envelope carries it, so every other provider rejects it even
    // if a route advertised the level.
    if effort.is_persistent() && provider != Provider::OpenAI {
        return Err(invalid_request(format!(
            "Persistent reasoning mode is only supported by native OpenAI models that advertise it, not by {provider} / {model}"
        )));
    }
    Ok(())
}

/// The provider's request fields for `effort`, or `None` when the provider
/// builds them itself.
pub fn reasoning_parameters(
    provider: Provider,
    model: &str,
    effort: ReasoningEffortLevel,
    supported: &[&str],
) -> Result<Option<Value>, LLMError> {
    if effort == ReasoningEffortLevel::None {
        return Ok(None);
    }
    validate_reasoning_effort(provider, model, effort, supported)?;
    Ok(match provider {
        Provider::OpenAI if effort.is_persistent() => Some(persistent_reasoning_payload()),
        Provider::OpenAI | Provider::OpenRouter => Some(json!({ "effort": effort.as_str() })),
        Provider::Gemini => {
            let budget = match effort {
                ReasoningEffortLevel::Minimal => 16,
                ReasoningEffortLevel::Low => 64,
                ReasoningEffortLevel::Medium => 128,
                ReasoningEffortLevel::High => 256,
                _ => return Err(invalid_request(format!("Gemini does not serialize reasoning effort `{effort}`"))),
            };
            let config = ThinkingConfig {
                thinking_budget: Some(budget),
                thinking_level: None,
                include_thoughts: Some(effort == ReasoningEffortLevel::High),
            };
            serde_json::to_value(config)
                .ok()
                .map(|value| json!({ "thinking_config": value }))
        }
        Provider::DeepSeek | Provider::ZAI => {
            Some(json!({ "thinking": { "type": "enabled" }, "reasoning_effort": effort.as_str() }))
        }
        Provider::HuggingFace | Provider::Meta => Some(json!({ "reasoning_effort": effort.as_str() })),
        // StepFun speaks the native Responses envelope.
        Provider::StepFun => Some(json!({ "reasoning": { "effort": effort.as_str() } })),
        _ => None,
    })
}

pub(crate) fn persistent_reasoning_payload() -> Value {
    json!({
        "experimental": {
            "persistent": {
                "deadline": vtcode_config::constants::models::openai::PERSISTENT_REASONING_DEADLINE
            }
        }
    })
}

fn invalid_request(message: String) -> LLMError {
    LLMError::InvalidRequest { message, metadata: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog_parameters(
        provider: Provider,
        model: &str,
        effort: ReasoningEffortLevel,
    ) -> Result<Option<Value>, LLMError> {
        let supported = crate::provider::catalog_reasoning_efforts(provider.as_ref(), model).unwrap_or(&[]);
        reasoning_parameters(provider, model, effort, supported)
    }

    #[test]
    fn rig_serialization_preserves_exact_catalog_effort() {
        for (provider, model, key) in [
            (Provider::OpenAI, "gpt-6-astra", "effort"),
            (Provider::ZAI, "glm-5.3", "reasoning_effort"),
        ] {
            for effort in [
                ReasoningEffortLevel::Low,
                ReasoningEffortLevel::High,
                ReasoningEffortLevel::Max,
            ] {
                let payload = catalog_parameters(provider, model, effort)
                    .expect("reasoning serialization should not fail")
                    .expect("catalog-supported effort");
                assert_eq!(payload[key], effort.as_str());
            }
        }
    }

    #[test]
    fn rig_serialization_persistent_is_native_openai_only() {
        let payload = catalog_parameters(Provider::OpenAI, "gpt-6.3-astra", ReasoningEffortLevel::Persistent)
            .expect("native persistent serialization should not fail")
            .expect("persistent payload");
        assert_eq!(payload.pointer("/experimental/persistent/deadline").and_then(Value::as_str), Some("24h"));
        assert!(payload.get("effort").is_none(), "persistent must not serialize as an effort");

        for provider in [
            Provider::Anthropic,
            Provider::Gemini,
            Provider::MergeGateway,
            Provider::OpenRouter,
        ] {
            let result = reasoning_parameters(
                provider,
                "gpt-6.3-astra",
                ReasoningEffortLevel::Persistent,
                &["low", "medium", "high", "persistent"],
            );
            assert!(result.is_err(), "persistent must fail closed for {provider}");
        }
    }

    #[test]
    fn rig_serialization_rejects_unsupported_effort_without_aliasing() {
        for (provider, model, effort) in [
            (Provider::OpenAI, "gpt-6-astra", ReasoningEffortLevel::Minimal),
            (Provider::ZAI, "glm-5.3", ReasoningEffortLevel::XHigh),
            (Provider::Gemini, "gemini-3.7-flash", ReasoningEffortLevel::Max),
            (Provider::OpenAI, "unknown-model", ReasoningEffortLevel::High),
            (Provider::OpenRouter, "meta/muse-spark-1.3", ReasoningEffortLevel::High),
        ] {
            assert!(catalog_parameters(provider, model, effort).is_err());
        }
    }

    #[test]
    fn rig_serialization_accepts_explicit_custom_capability_levels() {
        let payload = reasoning_parameters(
            Provider::OpenAI,
            "custom-route",
            ReasoningEffortLevel::High,
            &["low", "medium", "high"],
        )
        .expect("explicit provider capability should validate")
        .expect("OpenRouter should serialize reasoning effort");
        assert_eq!(payload["effort"], "high");
    }

    #[test]
    fn native_providers_do_not_fail_rig_serialization() {
        for (provider, model) in [
            (Provider::MergeGateway, "openai/gpt-5.5"),
            (Provider::OllamaCloud, "gpt-oss:120b-cloud"),
        ] {
            let payload = reasoning_parameters(provider, model, ReasoningEffortLevel::High, &["low", "medium", "high"])
                .expect("native provider should not error on supported effort");
            assert!(payload.is_none(), "native provider handles reasoning effort on its own");
        }
    }

    #[test]
    fn all_providers_handle_reasoning_parameters_gracefully() {
        let supported_efforts = &["low", "medium", "high", "xhigh", "max"];
        for (provider, model) in [
            (Provider::OpenAI, "gpt-5.1-mini"),
            (Provider::Anthropic, "claude-sonnet-5"),
            (Provider::Gemini, "gemini-3.7-flash"),
            (Provider::DeepSeek, "deepseek-flash"),
            (Provider::ZAI, "glm-5.3-flash"),
            (Provider::Meta, "muse-spark-1.3"),
            (Provider::OpenRouter, "openrouter/auto"),
            (Provider::Ollama, "gpt-oss:20b"),
            (Provider::OllamaCloud, "gpt-oss:20b-cloud"),
            (Provider::LmStudio, "gpt-oss-20b"),
            (Provider::LlamaCpp, "gpt-oss-20b"),
            (Provider::Moonshot, "kimi-k3"),
            (Provider::Minimax, "minimax-m2.7"),
            (Provider::MiMo, "mimo-v2.6-pro"),
            (Provider::Mistral, "ministral-3-3b-2512"),
            (Provider::HuggingFace, "openai/gpt-oss-20b"),
            (Provider::Qwen, "qwen3.6-plus"),
            (Provider::StepFun, "step-5"),
            (Provider::XAI, "grok-4-6"),
            (Provider::NVIDIA, "nvidia/nemotron-3-nano-30b-a3b"),
            (Provider::MergeGateway, "openai/gpt-5.5"),
            (Provider::Vercel, "claude-sonnet-5"),
        ] {
            let result = reasoning_parameters(provider, model, ReasoningEffortLevel::High, supported_efforts);
            assert!(result.is_ok(), "provider {provider:?} with model {model} should not error on supported effort");
        }
    }
}
