use super::*;

#[test]
fn native_tool_rejects_reserved_extension_keys() {
    let mut options = serde_json::Map::new();
    options.insert("type".to_string(), json!("unexpected"));
    let tool = AnthropicTool::Native {
        tool_type: "web_search_20250305".to_string(),
        name: "web_search".to_string(),
        options,
    };

    let error = serde_json::to_value(tool).expect_err("reserved extension keys must be rejected");
    assert!(error.to_string().contains("collides with a reserved wire field"));
}

#[test]
fn disabling_parallel_tool_use_reaches_providers_without_the_anthropic_field() {
    let converted = |tool_choice: Value| {
        let request: AnthropicMessagesRequest = serde_json::from_value(json!({
            "model": "gpt-test",
            "max_tokens": 1024,
            "messages": [{ "role": "user", "content": "hello" }],
            "tool_choice": tool_choice,
        }))
        .expect("compat request");
        convert_anthropic_to_llm_request(request).expect("converted request")
    };

    let disabled = converted(json!({ "type": "auto", "disable_parallel_tool_use": true }));
    assert_eq!(disabled.parallel_tool_calls, Some(false));
    assert!(
        disabled
            .parallel_tool_config
            .is_some_and(|config| config.disable_parallel_tool_use)
    );
    assert_eq!(converted(json!({ "type": "auto" })).parallel_tool_calls, None);
}

#[test]
fn updates_display_is_only_forwarded_to_models_that_accept_it() {
    use crate::providers::anthropic::request_builder::{RequestBuilderContext, convert_to_anthropic_format};
    use vtcode_config::core::{AnthropicConfig, AnthropicPromptCacheSettings};

    let payload_thinking = |model: &str| {
        let request: AnthropicMessagesRequest = serde_json::from_value(json!({
            "model": model,
            "max_tokens": 1024,
            "messages": [{ "role": "user", "content": "hello" }],
            "thinking": { "type": "adaptive", "display": "updates" },
        }))
        .expect("compat request");
        let llm_request = convert_anthropic_to_llm_request(request).expect("converted request");
        let anthropic_config = AnthropicConfig::default();
        let prompt_cache_settings = AnthropicPromptCacheSettings::default();
        let ctx = RequestBuilderContext {
            prompt_cache_enabled: false,
            prompt_cache_settings: &prompt_cache_settings,
            anthropic_config: &anthropic_config,
            model,
            server_side_fallbacks_available: false,
        };
        convert_to_anthropic_format(&llm_request, &ctx).expect("payload conversion")["thinking"].clone()
    };

    assert_eq!(payload_thinking("claude-opus-5-5"), json!({ "type": "adaptive", "display": "updates" }));
    for model in ["claude-opus-4-8", "claude-sonnet-5", "claude-opus-5"] {
        assert_eq!(payload_thinking(model), json!({ "type": "adaptive" }), "{model}");
    }
}
