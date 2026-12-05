//! Timeline rows rebuilt from the conversation history when a session has no
//! recorded thread events.

use super::*;

pub(crate) fn timeline_rows_from_messages(messages: &[Value]) -> Vec<TimelineRow> {
    let mut rows = Vec::with_capacity(messages.len());
    let mut sequence = 1_u64;

    for message in messages {
        let role = message.get("role").and_then(Value::as_str).unwrap_or("Unknown");
        let content = message.get("content").and_then(Value::as_str).unwrap_or("");
        let tool_call_id = message.get("tool_call_id").and_then(Value::as_str);
        let role_lower = role.to_ascii_lowercase();

        if tool_call_id.is_some() || role_lower.contains("tool") {
            rows.push(timeline_row(
                sequence,
                TIMELINE_SOURCE_CONVERSATION_FALLBACK,
                "conversation.tool_output",
                Some("tool_output"),
                "tool",
                Some("completed"),
                None,
                None,
                "Tool output".to_string(),
                tool_call_id
                    .map(|value| format!("tool call id: {value}"))
                    .unwrap_or_else(|| truncate_preview(content, SUMMARY_PREVIEW_LIMIT)),
                content.to_string(),
                pretty_json_value(message),
                false,
            ));
            sequence += 1;
        } else {
            rows.push(timeline_row(
                sequence,
                TIMELINE_SOURCE_CONVERSATION_FALLBACK,
                "conversation.message",
                Some("message"),
                "message",
                Some("completed"),
                None,
                None,
                format!("{role} message"),
                truncate_preview(content, SUMMARY_PREVIEW_LIMIT),
                content.to_string(),
                pretty_json_value(message),
                false,
            ));
            sequence += 1;
        }

        if let Some(tool_calls) = message.get("tool_calls").and_then(Value::as_array) {
            for tool_call in tool_calls {
                let tool_name = tool_call
                    .get("function")
                    .and_then(|value| value.get("name"))
                    .and_then(Value::as_str)
                    .map(super::super::super::canonical_tool_name)
                    .unwrap_or_else(|| "unknown".to_string());
                let tool_call_id = tool_call.get("id").and_then(Value::as_str);
                let mut body = String::new();
                if let Some(arguments) = tool_call.get("function").and_then(|value| value.get("arguments")) {
                    append_json_section(&mut body, "Arguments", arguments);
                }
                rows.push(timeline_row(
                    sequence,
                    TIMELINE_SOURCE_CONVERSATION_FALLBACK,
                    "conversation.tool_call",
                    Some("tool_invocation"),
                    "tool",
                    Some("completed"),
                    None,
                    None,
                    tool_name,
                    tool_call_id
                        .map(|value| format!("tool call id: {value}"))
                        .unwrap_or_else(|| "tool invocation".to_string()),
                    body,
                    pretty_json_value(tool_call),
                    false,
                ));
                sequence += 1;
            }
        }
    }

    rows
}
