//! Bounded exhaustive properties for the request-history normalizer.
//!
//! The normalizer repairs the provider-facing tool protocol (orphaned, causally
//! early, and duplicate results, reused or empty call ids, split batches). Its
//! example tests pin known bug shapes; this module additionally checks the
//! normalizer's contract over every stream up to a small bound, in the spirit
//! of a small model check. The alphabet deliberately mixes the shapes that
//! interact, and the structural check is independent of the normalizer's own
//! analysis so a shared bug cannot make the properties vacuous.

use super::{normalize_history_for_request, request_history_needs_normalization};
use crate::llm::provider::{Message, MessageRole, ToolCall};

const STREAM_LEN: usize = 5;

fn tool_call(id: &str, tool_name: &str) -> Message {
    Message::assistant_with_tools(
        String::new(),
        vec![ToolCall::function(
            id.to_string(),
            tool_name.to_string(),
            "{}".to_string(),
        )],
    )
}

fn tool_response(id: &str, content: &str) -> Message {
    Message::tool_response(id.to_string(), content.to_string())
}

/// Independent structural check of the provider-facing tool protocol. Every
/// assistant tool-call batch must be immediately followed by exactly one result
/// per call, call ids must be non-empty and globally unique, and no result may
/// appear on its own.
fn assert_request_protocol_well_formed(messages: &[Message]) {
    let mut seen_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut index = 0;
    while index < messages.len() {
        let message = &messages[index];
        let Some(calls) = message.tool_calls.as_ref().filter(|calls| !calls.is_empty()) else {
            assert!(
                message.tool_call_id.is_none(),
                "stray tool result at {index} without a preceding call batch: {message:?}"
            );
            index += 1;
            continue;
        };
        assert_eq!(message.role, MessageRole::Assistant, "tool calls outside an assistant message at {index}");
        let mut expected: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for call in calls {
            assert!(!call.id.is_empty(), "empty call id in the batch at {index}: {messages:?}");
            assert!(expected.insert(call.id.as_str()), "duplicate call id {} in the batch at {index}", call.id);
            assert!(seen_ids.insert(call.id.as_str()), "call id {} reused at {index}", call.id);
        }
        for offset in 0..calls.len() {
            let result = messages
                .get(index + 1 + offset)
                .unwrap_or_else(|| panic!("batch at {index} is missing result {offset}: {messages:?}"));
            assert_eq!(
                result.role,
                MessageRole::Tool,
                "batch at {index} is not immediately followed by its results: {messages:?}"
            );
            let id = result
                .tool_call_id
                .as_deref()
                .unwrap_or_else(|| panic!("result at {} has no call id: {messages:?}", index + 1 + offset));
            assert!(expected.remove(id), "result id {id} does not belong to the batch at {index}: {messages:?}");
        }
        assert!(expected.is_empty(), "batch at {index} is missing results for {expected:?}: {messages:?}");
        index += calls.len() + 1;
    }
}

fn alphabet() -> Vec<Message> {
    vec![
        tool_call("a", "read_file"),
        Message::assistant_with_tools(
            String::new(),
            vec![
                ToolCall::function("a".to_string(), "read_file".to_string(), "{}".to_string()),
                ToolCall::function("b".to_string(), "read_file".to_string(), "{}".to_string()),
            ],
        ),
        Message::assistant("plain answer".to_string()),
        Message::user("continue".to_string()),
        tool_response("a", "result a"),
        tool_response("b", "result b"),
        tool_response("orphan", "result orphan"),
        tool_call("", "read_file"),
    ]
}

/// Three properties must hold for every produced stream:
///
/// - P1 (protocol): the normalized view is structurally well formed (checked
///   independently of the normalizer's own analysis).
/// - P2 (fixed point): one pass is enough — the view reports no repair needed
///   and normalizing it again is a no-op.
/// - P3 (durable history): the source stream is never mutated.
#[test]
fn request_normalization_holds_its_properties_for_every_bounded_stream() {
    let alphabet = alphabet();
    let mut checked = 0_usize;
    let mut indices = [0_usize; STREAM_LEN];
    loop {
        let stream: Vec<Message> = indices.iter().map(|&index| alphabet[index].clone()).collect();
        let durable_before = stream.clone();

        let normalized = normalize_history_for_request(&stream);

        assert_request_protocol_well_formed(&normalized);
        assert!(
            !request_history_needs_normalization(&normalized),
            "one pass left repair work\ninput: {stream:?}\nnormalized: {normalized:?}"
        );
        assert_eq!(
            normalize_history_for_request(&normalized),
            normalized,
            "normalization is not idempotent\ninput: {stream:?}"
        );
        assert_eq!(stream, durable_before, "normalization mutated durable history\ninput: {durable_before:?}");

        checked += 1;
        let mut position = indices.len();
        loop {
            if position == 0 {
                assert_eq!(checked, alphabet.len().pow(STREAM_LEN as u32));
                return;
            }
            position -= 1;
            indices[position] += 1;
            if indices[position] < alphabet.len() {
                break;
            }
            indices[position] = 0;
        }
    }
}
