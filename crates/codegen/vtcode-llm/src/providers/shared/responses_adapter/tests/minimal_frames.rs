use super::*;

#[test]
fn response_failed_minimal_gateway_frame_surfaces_backend_message() {
    assert_eq!(
        event_fixture(json!({
            "type": "response.failed",
            "response": {
                "id": "resp_XXX",
                "object": "response",
                "model": "gpt-5.6-luna",
                "status": "failed",
                "output": [],
                "error": {
                    "code": "rate_limit_exceeded",
                    "message": "Concurrency limit exceeded for account, please retry later"
                }
            }
        })),
        ResponsesStreamEvent::Error {
            message: "Concurrency limit exceeded for account, please retry later".to_string()
        }
    );
}

#[test]
fn response_incomplete_minimal_frame_surfaces_backend_message() {
    assert_eq!(
        event_fixture(json!({
            "type": "response.incomplete",
            "response": {
                "id": "resp_incomplete",
                "object": "response",
                "model": "gpt-5.6-luna",
                "status": "incomplete",
                "output": [],
                "error": {
                    "code": "max_output_tokens",
                    "message": "max output tokens reached"
                }
            }
        })),
        ResponsesStreamEvent::Error { message: "max output tokens reached".to_string() }
    );
}

#[test]
fn lifecycle_minimal_frames_surface_lifecycle_events() {
    assert_eq!(
        event_fixture(json!({
            "type": "response.created",
            "response": {
                "id": "resp_created",
                "object": "response",
                "model": "gpt-5.6-luna",
                "status": "in_progress",
                "output": []
            }
        })),
        ResponsesStreamEvent::Lifecycle { kind: ResponsesLifecycleEvent::Created }
    );

    assert_eq!(
        event_fixture(json!({
            "type": "response.in_progress",
            "response": {
                "id": "resp_in_progress",
                "object": "response",
                "model": "gpt-5.6-luna",
                "status": "in_progress",
                "output": []
            }
        })),
        ResponsesStreamEvent::Lifecycle { kind: ResponsesLifecycleEvent::InProgress }
    );
}

#[test]
fn response_failed_without_error_falls_back_to_unknown_message() {
    assert_eq!(
        event_fixture(json!({
            "type": "response.failed",
            "response": {
                "id": "resp_failed",
                "object": "response",
                "model": "gpt-5.6-luna",
                "status": "failed",
                "output": []
            }
        })),
        ResponsesStreamEvent::Error {
            message: "Unknown error from Responses API".to_string()
        }
    );
}

#[test]
fn function_call_stream_preserves_call_id_across_start_delta_and_completion() {
    assert_eq!(
        event_fixture(json!({
            "type": "response.output_item.added",
            "item_id": "fc_1",
            "output_index": 0,
            "sequence_number": 1,
            "item": {
                "type": "function_call",
                "id": "fc_1",
                "call_id": "call_1",
                "name": "search_workspace",
                "arguments": "",
                "status": "in_progress"
            }
        })),
        ResponsesStreamEvent::FunctionCallNameDelta {
            call_id: "call_1".to_string(),
            item_id: Some("fc_1".to_string()),
            name: "search_workspace".to_string(),
            output_index: Some(0)
        }
    );

    assert_eq!(
        event_fixture(json!({
            "type": "response.function_call_arguments.delta",
            "item_id": "fc_1",
            "output_index": 0,
            "content_index": 0,
            "sequence_number": 2,
            "call_id": "call_1",
            "delta": "{\"query\":\"vtcode\"}"
        })),
        ResponsesStreamEvent::FunctionCallArgumentsDelta {
            call_id: "call_1".to_string(),
            item_id: Some("fc_1".to_string()),
            delta: "{\"query\":\"vtcode\"}".to_string(),
            output_index: Some(0)
        }
    );

    assert_eq!(
        event_fixture(json!({
            "type": "response.output_item.done",
            "item_id": "fc_1",
            "output_index": 0,
            "sequence_number": 3,
            "item": {
                "type": "function_call",
                "id": "fc_1",
                "call_id": "call_1",
                "name": "search_workspace",
                "arguments": "{\"query\":\"vtcode\"}",
                "status": "completed"
            }
        })),
        ResponsesStreamEvent::CompletedToolCall {
            call_id: "call_1".to_string(),
            item_id: Some("fc_1".to_string()),
            name: "search_workspace".to_string(),
            arguments: String::new(),
            output_index: Some(0)
        }
    );
}

#[test]
fn unknown_future_event_types_parse_as_unknown_instead_of_failing() {
    // Unrecognized markers (e.g. `response.metadata`) must not fail the response.
    for event_type in ["response.metadata", "response.some_future_event"] {
        let event = event_fixture(json!({"type": event_type, "sequence_number": 0}));
        assert_eq!(event, ResponsesStreamEvent::Unknown, "{event_type} must parse, not fail");
    }
}
