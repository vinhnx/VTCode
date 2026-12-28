use super::*;

#[test]
fn chat_splits_dynamic_suffix_to_trailing_system_message() {
    use std::sync::Arc;

    let mut request = request();
    request.model = "custom-chat-model".to_string();
    request.system_prompt = Some(Arc::from(system_with_dynamics()));
    request.messages = vec![provider::Message::user("hello".to_string())].into();

    let payload = build_chat_request(&request, &chat_context()).expect("chat request should build");
    let messages = payload.get("messages").and_then(Value::as_array).expect("messages");

    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].get("role").and_then(Value::as_str), Some("system"));
    assert!(
        messages[0]
            .get("content")
            .and_then(Value::as_str)
            .is_some_and(|text| text.contains("stable instructions"))
    );
    assert!(
        messages[0]
            .get("content")
            .and_then(Value::as_str)
            .is_none_or(|text| !text.contains("[Harness Limits]"))
    );
    assert_eq!(messages[1].get("role").and_then(Value::as_str), Some("user"));
    assert_eq!(messages[2].get("role").and_then(Value::as_str), Some("system"));
    assert!(
        messages[2]
            .get("content")
            .and_then(Value::as_str)
            .is_some_and(|text| text.contains("[Harness Limits]"))
    );
}

#[test]
fn chat_without_dynamics_keeps_single_system_message() {
    use std::sync::Arc;

    let mut request = request();
    request.model = "custom-chat-model".to_string();
    request.system_prompt = Some(Arc::from("stable instructions"));
    request.messages = vec![provider::Message::user("hello".to_string())].into();

    let payload = build_chat_request(&request, &chat_context()).expect("chat request should build");
    let messages = payload.get("messages").and_then(Value::as_array).expect("messages");

    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].get("role").and_then(Value::as_str), Some("system"));
    // Fast path must be byte-identical to the legacy single system message.
    let legacy = augment_openai_instructions("custom-chat-model", "stable instructions".to_string());
    assert_eq!(messages[0].get("content").and_then(Value::as_str), Some(legacy.as_str()));
}

#[test]
fn responses_splits_mid_history_system_and_dynamics_without_panicking() {
    use std::sync::Arc;

    // Regression guard (review H1/M3): a System message positioned after an
    // assistant turn used to trip the prefix-strip heuristic / debug_assert.
    // Provenance-based segmentation must split every case deterministically.
    let mut request = gpt56_request(vec![
        provider::Message::assistant("did it".to_string()),
        provider::Message::system("resume note".to_string()),
        provider::Message::user("continue".to_string()),
    ]);
    request.system_prompt = Some(Arc::from(system_with_dynamics()));

    let payload = build_responses_request(&request, &cache_ctx()).expect("request should build");
    let instructions = payload
        .pointer("/input/0/content/0/text")
        .and_then(Value::as_str)
        .expect("developer instructions");
    assert!(instructions.contains("stable instructions"));
    assert!(!instructions.contains("[Harness Limits]"), "dynamic sections leave instructions");
    assert!(!instructions.contains("resume note"), "mid-history system leaves instructions");

    let input = payload.get("input").and_then(Value::as_array).expect("input");
    let reminder = input.last().expect("trailing reminder");
    let reminder_text = reminder
        .pointer("/content/0/text")
        .and_then(Value::as_str)
        .expect("reminder text");
    assert!(reminder_text.contains("[Harness Limits]"));
    assert!(reminder_text.contains("resume note"));
    // History order before the tail is untouched: assistant then user.
    assert_eq!(input[0].get("role").and_then(Value::as_str), Some("developer"));
    assert_eq!(input[1].get("role").and_then(Value::as_str), Some("assistant"));
    assert_eq!(input[2].get("role").and_then(Value::as_str), Some("user"));
}

#[test]
fn responses_reminder_states_repeated_system_notices_once() {
    // Harness notices are appended per event, and the reminder tail is resent
    // uncached on every request, so identical copies only cost tokens.
    let request = gpt56_request(vec![
        provider::Message::user("fix it".to_string()),
        provider::Message::system("verifier failed".to_string()),
        provider::Message::system("handoff active".to_string()),
        provider::Message::system("verifier failed".to_string()),
        provider::Message::system("verifier failed again".to_string()),
    ]);

    let payload = build_responses_request(&request, &cache_ctx()).expect("request should build");
    let input = payload.get("input").and_then(Value::as_array).expect("input");
    let reminder = input
        .last()
        .and_then(|item| item.pointer("/content/0/text"))
        .and_then(Value::as_str)
        .expect("reminder text");

    // The latest copy keeps its position, so the newest instruction still wins.
    assert!(
        reminder.ends_with("handoff active\n\nverifier failed\n\nverifier failed again"),
        "unexpected reminder: {reminder}"
    );
    assert_eq!(reminder.matches("verifier failed").count(), 2);
}

#[test]
fn responses_folded_transcript_keeps_repeated_entries() {
    // Folded assistant and tool text is conversation evidence, not a notice.
    let request = gpt56_request(vec![
        provider::Message::user("go".to_string()),
        provider::Message::assistant("same text".to_string()),
        provider::Message::assistant("same text".to_string()),
    ]);
    let mut context = cache_ctx();
    context.include_structured_history_in_input = false;

    let payload = build_responses_request(&request, &context).expect("request should build");
    let input = payload.get("input").and_then(Value::as_array).expect("input");
    let reminder = input
        .last()
        .and_then(|item| item.pointer("/content/0/text"))
        .and_then(Value::as_str)
        .expect("reminder text");
    assert_eq!(reminder.matches("same text").count(), 2);
}

#[test]
fn responses_all_dynamic_system_prompt_keeps_contract_addendum() {
    use std::sync::Arc;

    // Regression guard (review L1): when the system prompt is entirely
    // dynamic, the GPT-5.6 contract addendum must still be emitted rather
    // than silently dropped.
    let mut request = gpt56_request(vec![provider::Message::user("hi".to_string())]);
    request.system_prompt = Some(Arc::from("[Harness Limits]\n- max_tool_wall_clock_secs: 60"));

    let payload = build_responses_request(&request, &cache_ctx()).expect("request should build");
    let instructions = payload
        .pointer("/input/0/content/0/text")
        .and_then(Value::as_str)
        .expect("developer instructions");
    assert!(
        instructions.contains("GPT-5.6"),
        "contract addendum must survive an all-dynamic prompt; got: {instructions:?}"
    );
    assert!(!instructions.contains("[Harness Limits]"), "got: {instructions:?}");
}

#[test]
fn reminder_only_input_receives_no_explicit_breakpoint() {
    // Regression guard (review L2): a history of only System messages leaves
    // the reminder as the sole input item; marking it would churn every turn.
    let request = gpt56_request(vec![provider::Message::system("resume note".to_string())]);

    let payload = build_responses_request(&request, &cache_ctx()).expect("request should build");

    assert_eq!(count_explicit_breakpoints(&payload), 0, "varying reminder must stay unmarked");
}

#[test]
fn ultrafast_service_tier_checks_models_for_explicit_and_provider_defaults() {
    for (model, allowed) in [
        ("gpt-6-astra", true),
        ("gpt-6.1-sol", true),
        ("gpt-5.6-sol", false),
        ("gpt-5", false),
        ("gpt-6-astra-pro", false),
    ] {
        for explicit in [false, true] {
            let mut request = request();
            request.model = model.to_string();
            let mut chat = chat_context();
            let mut responses = base_context(None);
            if explicit {
                request.service_tier = Some("ultrafast".to_string());
            } else {
                chat.default_service_tier = Some("ultrafast");
                responses.default_service_tier = Some("ultrafast");
            }
            for payload in [
                build_chat_request(&request, &chat).unwrap(),
                build_responses_request(&request, &responses).unwrap(),
            ] {
                assert_eq!(
                    payload.get("service_tier").and_then(Value::as_str),
                    allowed.then_some("ultrafast"),
                    "{model} explicit={explicit}"
                );
            }
        }
    }
}

fn computer_turn_request(messages: Vec<provider::Message>) -> provider::LLMRequest {
    provider::LLMRequest {
        messages: messages.into(),
        model: models::openai::GPT_5.to_string(),
        stream: true,
        ..Default::default()
    }
}

#[test]
fn resumed_computer_turn_replays_ordinary_items_without_native_artifacts() {
    use crate::providers::shared::{completed_computer_turn_history, leaked_native_artifacts};

    let request = computer_turn_request(completed_computer_turn_history());
    let payload = build_responses_request(&request, &base_context(None)).expect("payload builds");
    let serialized = serde_json::to_string(&payload).expect("serialize payload");

    assert!(serialized.contains("\"function_call\""), "assistant call replays as an ordinary function_call item");
    assert!(serialized.contains("computer_use"), "tool name survives replay");
    assert!(serialized.contains("Computer turn completed"), "redacted summary replays as the tool output");
    assert_eq!(
        leaked_native_artifacts(&serialized),
        Vec::<&str>::new(),
        "no native items or screenshot bytes may leak into a durable request"
    );
}

#[test]
fn interrupted_computer_turn_synthesizes_aborted_output() {
    use crate::providers::shared::{TOOL_CALL_ID, interrupted_computer_turn_history, leaked_native_artifacts};

    let request = computer_turn_request(interrupted_computer_turn_history());
    let payload = build_responses_request(&request, &base_context(None)).expect("payload builds");
    let input = payload["input"].as_array().expect("input items");

    let outputs: Vec<&Value> = input.iter().filter(|item| item["type"] == "function_call_output").collect();
    assert_eq!(outputs.len(), 1, "the interrupted call must be answered by one synthesized output");
    assert_eq!(outputs[0]["call_id"], TOOL_CALL_ID);
    assert_eq!(outputs[0]["output"], json!("aborted"));

    let serialized = serde_json::to_string(&payload).expect("serialize payload");
    assert_eq!(
        leaked_native_artifacts(&serialized),
        Vec::<&str>::new(),
        "no native items or screenshot bytes may leak into a durable request"
    );
}
