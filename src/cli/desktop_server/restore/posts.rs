//! Recover `message_user` posts from an archived conversation.
//!
//! The archive keeps model messages: a post is an assistant tool call plus its
//! `{"posted":true}` tool result. Restored transcripts show the post text as an
//! agent message in place of that result, so a post keeps its position and a
//! final post closes its turn like a `final_answer` assistant message.

use serde_json::Value;
use vtcode_core::config::constants::tools;
use vtcode_core::core::agent::events::context::validate_message_user_input;
use vtcode_core::exec::events::UserMessageItem;
use vtcode_core::llm::provider::MessageRole;
use vtcode_core::utils::session_archive::SessionMessage;

/// How far back from a tool result the matching assistant call is searched.
/// Results follow their call directly or after sibling results of one batch.
const MAX_CALL_LOOKBACK: usize = 64;

/// The post whose successful tool result sits at `result_index`, if any.
pub(super) fn archived_post(messages: &[SessionMessage], result_index: usize) -> Option<UserMessageItem> {
    let result = messages.get(result_index)?;
    if result.role != MessageRole::Tool || !is_posted_result(&result.content.as_text()) {
        return None;
    }
    let call_id = result.tool_call_id.as_deref()?.as_str();
    let earlier = messages.get(..result_index)?;
    let function = earlier
        .iter()
        .rev()
        .take(MAX_CALL_LOOKBACK)
        .filter(|message| message.role == MessageRole::Assistant)
        .find_map(|message| message.tool_calls.as_deref()?.iter().find(|call| call.id == call_id))?
        .function
        .as_ref()?;
    if function.name != tools::MESSAGE_USER {
        return None;
    }
    let args = serde_json::from_str::<Value>(&function.arguments).ok()?;
    validate_message_user_input(args).ok()
}

fn is_posted_result(content: &str) -> bool {
    serde_json::from_str::<Value>(content)
        .ok()
        .and_then(|value| value.get("posted").and_then(Value::as_bool))
        == Some(true)
}

#[cfg(test)]
mod tests {
    use vtcode_core::llm::provider::{Message, ToolCall};

    use super::*;

    fn call(id: &str, name: &str, args: &str) -> ToolCall {
        ToolCall::function(id.to_string(), name.to_string(), args.to_string())
    }

    fn archive(calls: Vec<ToolCall>, results: &[(&str, &str)]) -> Vec<SessionMessage> {
        let mut messages = vec![
            SessionMessage::from(&Message::user("fix it".into())),
            SessionMessage::from(&Message::assistant_with_tools(String::new(), calls)),
        ];
        for (id, content) in results {
            messages.push(SessionMessage::from(&Message::tool_response((*id).to_string(), (*content).to_string())));
        }
        messages
    }

    #[test]
    fn successful_post_result_recovers_text_and_final_flag() {
        let messages = archive(
            vec![
                call("c1", tools::EXEC_COMMAND, r#"{"cmd":"ls"}"#),
                call("c2", tools::MESSAGE_USER, r#"{"text":"Done.","final":true}"#),
            ],
            &[("c1", "file.txt"), ("c2", r#"{"posted":true,"final":true}"#)],
        );

        let post = archived_post(&messages, 3).expect("post");
        assert_eq!(post.text, "Done.");
        assert!(post.is_final);
        assert_eq!(archived_post(&messages, 2), None, "other tool results stay tool rows");
    }

    #[test]
    fn failed_unmatched_or_invalid_posts_are_not_recovered() {
        let failed =
            archive(vec![call("c1", tools::MESSAGE_USER, r#"{"text":"Done."}"#)], &[("c1", r#"{"error":"denied"}"#)]);
        assert_eq!(archived_post(&failed, 2), None);

        let unmatched =
            archive(vec![call("c1", tools::MESSAGE_USER, r#"{"text":"Done."}"#)], &[("other", r#"{"posted":true}"#)]);
        assert_eq!(archived_post(&unmatched, 2), None);

        let invalid = archive(vec![call("c1", tools::MESSAGE_USER, r#"{"text":""}"#)], &[("c1", r#"{"posted":true}"#)]);
        assert_eq!(archived_post(&invalid, 2), None);

        let impostor =
            archive(vec![call("c1", tools::EXEC_COMMAND, r#"{"text":"x"}"#)], &[("c1", r#"{"posted":true}"#)]);
        assert_eq!(archived_post(&impostor, 2), None, "only message_user calls become posts");
        assert_eq!(archived_post(&impostor, 99), None);
    }
}
