use super::*;

#[test]
fn test_failed_response_ignores_late_completion() {
    let mut builder = ResponseBuilder::new("gpt-5");
    let mut emitter = VecStreamEmitter::new();

    builder.process_event(
        &ThreadEvent::ThreadStarted(ThreadStartedEvent { thread_id: "thread_1".to_string() }),
        &mut emitter,
    );
    builder.process_event(
        &ThreadEvent::TurnFailed(vtcode_exec_events::TurnFailedEvent {
            completed_at: None,
            message: "boom".to_string(),
            usage: None,
        }),
        &mut emitter,
    );
    builder.process_event(
        &ThreadEvent::TurnCompleted(TurnCompletedEvent {
            final_response_item_id: None,
            completed_at: None,
            usage: Usage::default(),
            in_progress_exec_sessions: Vec::new(),
        }),
        &mut emitter,
    );

    assert_eq!(builder.response().status, ResponseStatus::Failed);
    let events = emitter.into_events();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ResponseStreamEvent::ResponseFailed { .. }))
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ResponseStreamEvent::ResponseCompleted { .. }))
    );
}

#[test]
fn test_response_builder_consumes_normalized_stream_events() {
    let mut builder = ResponseBuilder::new("gpt-5");
    let mut emitter = VecStreamEmitter::new();

    for event in [
        NormalizedStreamEvent::TextDelta { delta: "Hello ".to_string() },
        NormalizedStreamEvent::ReasoningDelta {
            delta: "Thinking".to_string(),
            source: ReasoningSource::ProviderSummary,
        },
        NormalizedStreamEvent::ToolCallStart {
            call_id: "call_1".to_string(),
            name: Some("code_search".to_string()),
        },
        NormalizedStreamEvent::ToolCallDelta {
            call_id: "call_1".to_string(),
            delta: "{\"query\":\"phase\"}".to_string(),
        },
        NormalizedStreamEvent::Usage {
            usage: crate::provider::Usage {
                prompt_tokens: 10,
                completion_tokens: 4,
                total_tokens: 14,
                cached_prompt_tokens: None,
                cache_creation_tokens: None,
                cache_read_tokens: None,
                iterations: None,
            },
        },
        NormalizedStreamEvent::Done {
            response: Box::new(LLMResponse {
                content: Some("Hello world".to_string()),
                model: "gpt-5".to_string(),
                tool_calls: Some(vec![ToolCall::function(
                    "call_1".to_string(),
                    "code_search".to_string(),
                    "{\"query\":\"phase\"}".to_string(),
                )]),
                usage: None,
                finish_reason: FinishReason::ToolCalls,
                reasoning: Some("Thinking".to_string()),
                reasoning_details: None,
                organization_id: None,
                request_id: None,
                tool_references: Vec::new(),
                compaction: None,
            }),
        },
    ] {
        builder.process_normalized_event(&event, &mut emitter);
    }

    assert_eq!(builder.response().status, ResponseStatus::Completed);
    assert_eq!(builder.response().usage.as_ref().map(|usage| usage.total_tokens), Some(14));
    assert_eq!(builder.response().output.len(), 3);

    let events = emitter.into_events();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ResponseStreamEvent::ResponseCreated { .. }))
    );
    assert!(events.iter().any(|event| matches!(
        event,
        ResponseStreamEvent::OutputTextDelta { delta, .. } if delta == "Hello "
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        ResponseStreamEvent::ReasoningDelta { delta, .. } if delta == "Thinking"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        ResponseStreamEvent::FunctionCallArgumentsDelta { delta, .. } if delta == "{\"query\":\"phase\"}"
    )));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ResponseStreamEvent::ResponseCompleted { .. }))
    );
}

#[test]
fn normalized_bridge_does_not_expose_completed_raw_reasoning() {
    let mut builder = ResponseBuilder::new("gpt-5");
    let mut emitter = VecStreamEmitter::new();

    builder.process_normalized_event(
        &NormalizedStreamEvent::ReasoningDelta {
            delta: "private continuation".to_string(),
            source: ReasoningSource::Continuation,
        },
        &mut emitter,
    );
    builder.process_normalized_event(
        &NormalizedStreamEvent::Done {
            response: Box::new(LLMResponse {
                model: "gpt-5".to_string(),
                finish_reason: FinishReason::Stop,
                reasoning: Some("private continuation".to_string()),
                ..Default::default()
            }),
        },
        &mut emitter,
    );

    assert!(
        !builder
            .response()
            .output
            .iter()
            .any(|item| matches!(item, OutputItem::Reasoning(_)))
    );
    assert!(
        !emitter
            .into_events()
            .iter()
            .any(|event| matches!(event, ResponseStreamEvent::ReasoningDelta { .. }))
    );
}

#[test]
fn test_response_builder_marks_length_finish_as_incomplete() {
    let mut builder = ResponseBuilder::new("gpt-5");
    let mut emitter = VecStreamEmitter::new();

    builder.process_normalized_event(
        &NormalizedStreamEvent::Done {
            response: Box::new(LLMResponse {
                content: Some("truncated".to_string()),
                model: "gpt-5".to_string(),
                tool_calls: None,
                usage: None,
                finish_reason: FinishReason::Length,
                reasoning: None,
                reasoning_details: None,
                organization_id: None,
                request_id: None,
                tool_references: Vec::new(),
                compaction: None,
            }),
        },
        &mut emitter,
    );

    assert_eq!(builder.response().status, ResponseStatus::Incomplete);
    assert!(
        emitter
            .into_events()
            .iter()
            .any(|event| matches!(event, ResponseStreamEvent::ResponseIncomplete { .. }))
    );
}
