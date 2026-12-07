use super::*;

#[test]
fn chat_payload_omits_assistant_phase_metadata() {
    let provider = native_openai_provider(models::openai::DEFAULT_MODEL);
    let request = provider::LLMRequest {
        messages: vec![
            provider::Message::user("Start".to_owned()),
            provider::Message::assistant("Working".to_owned()).with_phase(Some(provider::AssistantPhase::Commentary)),
        ]
        .into(),
        model: models::openai::DEFAULT_MODEL.to_string(),
        ..Default::default()
    };
    let payload = provider.convert_to_openai_format(&request).expect("conversion should succeed");
    let messages = payload
        .get("messages")
        .and_then(Value::as_array)
        .expect("messages should exist");
    assert!(messages[1].get("phase").is_none());
}

#[test]
fn responses_payload_phase_behavior() {
    // Native: includes phase for assistant, omits for user/tool
    let native = native_openai_provider(models::openai::GPT_5_6_SOL);
    let request = provider::LLMRequest {
        messages: vec![
            provider::Message::user("Start".to_owned()).with_phase(Some(provider::AssistantPhase::Commentary)),
            provider::Message::assistant("Checking.".to_owned()).with_phase(Some(provider::AssistantPhase::Commentary)),
            provider::Message::assistant_with_tools(
                "Looking up.".to_owned(),
                vec![provider::ToolCall::function(
                    "call_1".to_string(),
                    "search_workspace".to_string(),
                    r#"{"query":"x"}"#.to_string(),
                )],
            )
            .with_phase(Some(provider::AssistantPhase::Commentary)),
            provider::Message::tool_response("call_1".to_string(), "{\"ok\":true}".to_string())
                .with_phase(Some(provider::AssistantPhase::FinalAnswer)),
        ]
        .into(),
        model: models::openai::GPT_5_6_SOL.to_string(),
        ..Default::default()
    };
    let payload = native.convert_to_openai_responses_format(&request).expect("should succeed");
    let input = get_input_array(&payload);
    assert!(input[0].get("phase").is_none(), "user omits phase");
    assert_eq!(input[1].get("phase").and_then(Value::as_str), Some("commentary"));
    assert_eq!(input[2].get("phase").and_then(Value::as_str), Some("commentary"));
    assert!(input[3].get("phase").is_none(), "tool response omits phase");

    // Non-native: omits phase entirely
    let non_native = compatible_endpoint_provider(models::openai::GPT_5_6_SOL, "https://example.local/v1");
    let request2 = provider::LLMRequest {
        messages: vec![
            provider::Message::user("Start".to_owned()),
            provider::Message::assistant("Checking.".to_owned()).with_phase(Some(provider::AssistantPhase::Commentary)),
        ]
        .into(),
        model: models::openai::GPT_5_6_SOL.to_string(),
        ..Default::default()
    };
    let payload2 = non_native
        .convert_to_openai_responses_format(&request2)
        .expect("should succeed");
    assert!(get_input_array(&payload2)[1].get("phase").is_none());
}

#[test]
fn parsed_gpt6_responses_retain_encrypted_reasoning_for_replay() {
    let provider = native_openai_provider(models::openai::GPT_6_2_ASTRA);
    let response = provider
        .parse_openai_responses_response(
            json!({
                "output": [
                    {
                        "type": "reasoning",
                        "id": "rs_1",
                        "summary": [{"type": "summary_text", "text": "planning"}],
                        "encrypted_content": "opaque_reasoning"
                    },
                    {
                        "type": "message",
                        "role": "assistant",
                        "status": "completed",
                        "content": [{"type": "output_text", "text": "done"}]
                    }
                ]
            }),
            models::openai::GPT_6_2_ASTRA.to_string(),
        )
        .expect("responses payload should parse");

    assert_eq!(response.content.as_deref(), Some("done"));
    assert_eq!(response.reasoning, None, "summary display stays suppressed for this family");
    let details = response
        .reasoning_details
        .expect("opaque continuity state must survive parsing");
    assert_eq!(details.len(), 1);
    assert!(
        serde_json::from_str::<Value>(&details[0])
            .expect("detail is JSON")
            .get("encrypted_content")
            .and_then(Value::as_str)
            == Some("opaque_reasoning")
    );
}
