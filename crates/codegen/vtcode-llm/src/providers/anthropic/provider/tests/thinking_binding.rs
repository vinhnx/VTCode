use super::*;

fn sonnet_5_5_request() -> LLMRequest {
    LLMRequest {
        model: models::anthropic::CLAUDE_SONNET_5_5.to_string(),
        messages: vec![Message::user("hello".to_string())].into(),
        ..Default::default()
    }
}

#[test]
fn first_party_sonnet_5_5_payload_binds_thinking_with_matching_beta() {
    let provider = first_party_provider(models::anthropic::CLAUDE_SONNET_5_5);
    let request = sonnet_5_5_request();

    let payload = provider.convert_to_anthropic_format(&request).expect("payload conversion");
    assert_eq!(payload["thinking"]["type"], "adaptive");
    assert_eq!(payload["thinking"]["block_binding"], json!({ "prefix_mismatch_behavior": "drop_block" }));
    let betas = split_betas(provider.beta_header_for_request(&request, &payload, false, None));
    assert!(betas.iter().any(|beta| beta == "thinking-binding-controls-2026-08-01"), "{betas:?}");
}

#[test]
fn configured_error_behavior_reaches_the_payload() {
    let mut provider = first_party_provider(models::anthropic::CLAUDE_SONNET_5_5);
    provider.anthropic_config.thinking_prefix_mismatch_behavior = vtcode_config::ThinkingPrefixMismatchBehavior::Error;
    let request = sonnet_5_5_request();

    let payload = provider.convert_to_anthropic_format(&request).expect("payload conversion");
    assert_eq!(payload["thinking"]["block_binding"]["prefix_mismatch_behavior"], "error");
}

#[test]
fn block_binding_and_beta_are_absent_when_off_or_off_first_party() {
    let mut off = first_party_provider(models::anthropic::CLAUDE_SONNET_5_5);
    off.anthropic_config.thinking_prefix_mismatch_behavior = vtcode_config::ThinkingPrefixMismatchBehavior::Off;
    let compatible = AnthropicProvider::new_with_client(
        "test-key".to_string(),
        models::anthropic::CLAUDE_SONNET_5_5.to_string(),
        reqwest::Client::new(),
        "https://anthropic-compatible.example/v1".to_string(),
        vtcode_config::TimeoutsConfig::default(),
    );
    let request = sonnet_5_5_request();

    for (label, provider) in [("off", &off), ("compatible endpoint", &compatible)] {
        let payload = provider.convert_to_anthropic_format(&request).expect("payload conversion");
        assert_eq!(payload["thinking"]["type"], "adaptive", "{label}");
        assert!(payload["thinking"].get("block_binding").is_none(), "{label}: {payload}");
        let betas = split_betas(provider.beta_header_for_request(&request, &payload, false, None));
        assert!(!betas.iter().any(|beta| beta == "thinking-binding-controls-2026-08-01"), "{label}: {betas:?}");
    }
}

#[test]
fn model_without_preserved_thinking_sends_no_block_binding() {
    let model = models::CLAUDE_SONNET_5;
    let provider = first_party_provider(model);
    let request = LLMRequest {
        model: model.to_string(),
        messages: vec![Message::user("hello".to_string())].into(),
        ..Default::default()
    };

    let payload = provider.convert_to_anthropic_format(&request).expect("payload conversion");
    assert!(
        payload
            .get("thinking")
            .is_none_or(|thinking| thinking.get("block_binding").is_none()),
        "{payload}"
    );
}

#[test]
fn message_start_with_input_transformations_still_decodes() {
    let event: crate::providers::anthropic_types::AnthropicStreamEvent = serde_json::from_value(json!({
        "type": "message_start",
        "message": {
            "id": "msg_1",
            "type": "message",
            "role": "assistant",
            "content": [],
            "model": models::anthropic::CLAUDE_SONNET_5_5,
            "stop_reason": null,
            "stop_sequence": null,
            "usage": { "input_tokens": 10, "output_tokens": 1 },
            "input_transformations": [
                { "type": "thinking_dropped", "path": "messages.3.content.0", "reason": "prefix_binding_mismatch" }
            ]
        }
    }))
    .expect("message_start decodes");
    let crate::providers::anthropic_types::AnthropicStreamEvent::MessageStart { message } = event else {
        panic!("expected message_start");
    };
    let entries = message
        .input_transformations
        .as_ref()
        .and_then(serde_json::Value::as_array)
        .expect("entries");
    assert_eq!(entries.len(), 1);
    assert_eq!(message.model, models::anthropic::CLAUDE_SONNET_5_5);
}
