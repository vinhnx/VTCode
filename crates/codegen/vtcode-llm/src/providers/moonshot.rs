use serde_json::{Map, Value};
use vtcode_config::constants::{env_vars, models, urls};

use super::openai_compat::{OpenAiCompatCore, OpenAiCompatSpec, SystemPromptPlacement, impl_openai_compat_provider};
use crate::provider::{LLMError, LLMRequest};

pub struct MoonshotSpec;

fn is_kimi_k3_model(model: &str) -> bool {
    model.contains("kimi-k3")
}

fn is_thinking_model(model: &str) -> bool {
    !models::moonshot::reasoning_efforts_for(model).is_empty()
}

/// Map portable effort levels onto Kimi's native scale.
///
/// K3 and K3.1 Pro accept `low` / `high` / `max`; K3.2 Flash adds `medium` and
/// `xhigh`. Levels the model does not expose collapse onto its nearest native
/// level so legacy configurations keep working.
fn kimi_k3_effort_value(model: &str, effort: vtcode_config::types::ReasoningEffortLevel) -> Option<&'static str> {
    use vtcode_config::types::ReasoningEffortLevel;

    let full_scale = model.contains(models::moonshot::KIMI_K3_2_FLASH);
    let value = match effort {
        ReasoningEffortLevel::None | ReasoningEffortLevel::Unknown | ReasoningEffortLevel::Persistent => return None,
        ReasoningEffortLevel::Minimal | ReasoningEffortLevel::Low => "low",
        ReasoningEffortLevel::Medium => {
            if full_scale {
                "medium"
            } else {
                "high"
            }
        }
        ReasoningEffortLevel::High => "high",
        ReasoningEffortLevel::XHigh => {
            if full_scale {
                "xhigh"
            } else {
                "max"
            }
        }
        ReasoningEffortLevel::Max => "max",
    };
    Some(value)
}

impl OpenAiCompatSpec for MoonshotSpec {
    const NAME: &'static str = "Moonshot";
    const KEY: &'static str = "moonshot";
    const API_KEY_ENV: &'static str = "MOONSHOT_API_KEY";
    const DEFAULT_MODEL: &'static str = models::moonshot::DEFAULT_MODEL;
    const DEFAULT_BASE_URL: &'static str = urls::MOONSHOT_API_BASE;
    const BASE_URL_ENV: Option<&'static str> = Some(env_vars::MOONSHOT_BASE_URL);
    const LISTED_MODELS: &'static [&'static str] = models::moonshot::SUPPORTED_MODELS;
    // Moonshot publishes new official aliases and preview slugs faster than VT Code's
    // curated picker list is refreshed, so let the upstream API be the source of truth
    // for model identifiers and keep local validation focused on request shape.
    const VALIDATION_ALLOWLIST: Option<&'static [&'static str]> = None;

    const SYSTEM_PROMPT: SystemPromptPlacement = SystemPromptPlacement::Omitted;
    const INCLUDE_TOP_P: bool = false;
    const SUPPRESS_SAMPLING_WHEN_REASONING: bool = false;

    fn normalize_model(model: String) -> String {
        model.trim().to_string()
    }

    fn insert_reasoning(
        _core: &OpenAiCompatCore<Self>,
        request: &LLMRequest,
        payload: &mut Map<String, Value>,
    ) -> Result<(), LLMError> {
        // Kimi K3.2 Flash accepts `low` / `medium` / `high` / `xhigh` / `max`;
        // Kimi K3 and K3.1 Pro accept `low` / `high` / `max`. Kimi K2.7 Code
        // omits effort fields (always-on native thinking).
        if let Some(effort) = request.reasoning_effort
            && is_thinking_model(&request.model)
            && let Some(value) = kimi_k3_effort_value(&request.model, effort)
        {
            payload.insert("reasoning_effort".to_string(), Value::String(value.to_string()));
        }
        Ok(())
    }

    fn finish_payload(
        _core: &OpenAiCompatCore<Self>,
        request: &LLMRequest,
        payload: &mut Map<String, Value>,
    ) -> Result<(), LLMError> {
        if !is_kimi_k3_model(&request.model) {
            return Ok(());
        }

        // Kimi K3 family fixes temperature=1.0, top_p=0.95, n=1, and zero
        // penalties server-side and rejects requests that set them.
        for key in ["temperature", "top_p", "presence_penalty", "frequency_penalty", "n"] {
            payload.remove(key);
        }

        // The K3 family expresses its output budget with
        // `max_completion_tokens` (up to 1,048,576), not the legacy
        // `max_tokens` key used by earlier Moonshot models.
        if let Some(max_tokens) = payload.remove("max_tokens") {
            payload.insert("max_completion_tokens".to_owned(), max_tokens);
        }
        Ok(())
    }
}

impl_openai_compat_provider!(MoonshotProvider, MoonshotSpec, {
    fn supports_reasoning(&self, model: &str) -> bool {
        is_thinking_model(model)
    }

    fn supports_reasoning_effort(&self, model: &str) -> bool {
        is_thinking_model(model)
    }

    fn supported_reasoning_efforts(&self, model: &str) -> &'static [&'static str] {
        models::moonshot::reasoning_efforts_for(model)
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{LLMProvider, Message, ToolChoice};
    use std::sync::Arc;
    use vtcode_config::types::ReasoningEffortLevel;

    fn provider() -> MoonshotProvider {
        MoonshotProvider::from_config(
            Some("test-key".to_string()),
            Some("kimi-k2.7".to_string()),
            Some("https://example.test/v1".to_string()),
            None,
            None,
            None,
            None,
        )
    }

    fn base_request(model: &str) -> LLMRequest {
        LLMRequest {
            messages: vec![Message::user("hello".to_string())].into(),
            system_prompt: Some(Arc::from("system guidance")),
            model: model.to_string(),
            max_tokens: Some(512),
            temperature: Some(0.5),
            stream: true,
            tool_choice: Some(ToolChoice::Auto),
            ..Default::default()
        }
    }

    #[test]
    fn golden_payload_basic_shape() {
        let payload = provider().core.convert_request(&base_request("kimi-k2.7")).unwrap();

        assert_eq!(payload["model"], "kimi-k2.7");
        // Moonshot does not inject the system prompt into messages.
        let messages = payload["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["role"], "user");
        assert_eq!(messages[0]["content"], "hello");
        assert_eq!(payload["max_tokens"], 512);
        assert_eq!(payload["temperature"], 0.5);
        assert_eq!(payload["stream"], true);
        assert!(payload.get("stream_options").is_none());
        assert!(payload.get("top_p").is_none());
        assert!(payload.get("reasoning_effort").is_none());
        assert_eq!(payload["tool_choice"], "auto");
    }

    #[test]
    fn golden_payload_reasoning_effort_for_thinking_models() {
        let mut request = base_request("kimi-k2-thinking");
        request.reasoning_effort = Some(ReasoningEffortLevel::Low);
        let payload = provider().core.convert_request(&request).unwrap();
        assert_eq!(payload["reasoning_effort"], "low");
        // Sampling parameters are not suppressed for reasoning requests.
        assert_eq!(payload["temperature"], 0.5);

        let mut request = base_request("kimi-k2.7");
        request.reasoning_effort = Some(ReasoningEffortLevel::Low);
        let payload = provider().core.convert_request(&request).unwrap();
        assert!(payload.get("reasoning_effort").is_none());
    }

    #[test]
    fn kimi_k3_effort_maps_to_native_scale() {
        for (effort, expected) in [
            (ReasoningEffortLevel::Minimal, "low"),
            (ReasoningEffortLevel::Low, "low"),
            (ReasoningEffortLevel::Medium, "high"),
            (ReasoningEffortLevel::High, "high"),
            (ReasoningEffortLevel::XHigh, "max"),
            (ReasoningEffortLevel::Max, "max"),
        ] {
            let mut request = base_request("kimi-k3");
            request.reasoning_effort = Some(effort);
            let payload = provider().core.convert_request(&request).unwrap();
            assert_eq!(payload["reasoning_effort"], expected);
        }

        // Kimi K2.7 Code always uses native thinking; effort fields are omitted.
        let mut request = base_request("kimi-k2.7-code");
        request.reasoning_effort = Some(ReasoningEffortLevel::Max);
        let payload = provider().core.convert_request(&request).unwrap();
        assert!(payload.get("reasoning_effort").is_none());
    }

    #[test]
    fn kimi_k32_flash_effort_maps_to_five_level_scale() {
        for (effort, expected) in [
            (ReasoningEffortLevel::Minimal, "low"),
            (ReasoningEffortLevel::Low, "low"),
            (ReasoningEffortLevel::Medium, "medium"),
            (ReasoningEffortLevel::High, "high"),
            (ReasoningEffortLevel::XHigh, "xhigh"),
            (ReasoningEffortLevel::Max, "max"),
        ] {
            let mut request = base_request("kimi-k3.2-flash");
            request.reasoning_effort = Some(effort);
            let payload = provider().core.convert_request(&request).unwrap();
            assert_eq!(payload["reasoning_effort"], expected, "effort {effort}");
        }

        let mut request = base_request("kimi-k3.2-flash");
        request.reasoning_effort = Some(ReasoningEffortLevel::None);
        let payload = provider().core.convert_request(&request).unwrap();
        assert!(payload.get("reasoning_effort").is_none());
    }

    #[test]
    fn kimi_k3_family_omits_fixed_sampling_and_uses_max_completion_tokens() {
        let mut request = base_request("kimi-k3.2-flash");
        request.temperature = Some(1.0);
        request.top_p = Some(0.95);
        request.max_tokens = Some(4096);
        let payload = provider().core.convert_request(&request).unwrap();

        assert_eq!(payload["max_completion_tokens"], 4096);
        assert!(payload.get("max_tokens").is_none());
        assert!(payload.get("temperature").is_none());
        assert!(payload.get("top_p").is_none());
        assert!(payload.get("presence_penalty").is_none());
        assert!(payload.get("frequency_penalty").is_none());
        assert!(payload.get("n").is_none());

        // Earlier Moonshot models keep the legacy max_tokens and sampling keys.
        let mut legacy = base_request("kimi-k2-thinking");
        legacy.temperature = Some(0.5);
        legacy.max_tokens = Some(4096);
        let payload = provider().core.convert_request(&legacy).unwrap();
        assert_eq!(payload["max_tokens"], 4096);
        assert_eq!(payload["temperature"], 0.5);
        assert!(payload.get("max_completion_tokens").is_none());
    }

    #[test]
    fn moonshot_exposes_native_reasoning_efforts_per_model() {
        let provider = provider();

        assert_eq!(provider.supported_reasoning_efforts("kimi-k3.2-flash"), &["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(provider.supported_reasoning_efforts("kimi-k3"), &["low", "high", "max"]);
        assert_eq!(provider.supported_reasoning_efforts("kimi-k3.1-pro"), &["low", "high", "max"]);
        assert!(provider.supported_reasoning_efforts("kimi-k2-thinking").contains(&"max"));
        assert!(provider.supported_reasoning_efforts("kimi-k2.7-code").is_empty());
        assert!(provider.supported_reasoning_efforts("kimi-k2.5").is_empty());
    }
}
