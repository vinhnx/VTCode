use serde_json::{Value, json};
use vtcode_core::exec::events::{ThreadEvent, ThreadItem, ThreadItemDetails, ToolCallStatus, ToolOutcome};

use super::SessionUpdateMapper;
use crate::external_acp::test_support::fixture_session_updates;

#[derive(Debug, PartialEq, Eq)]
enum Phase {
    Started,
    Updated,
    Completed,
}

fn phase_item(event: &ThreadEvent) -> (Phase, &ThreadItem) {
    match event {
        ThreadEvent::ItemStarted(event) => (Phase::Started, &event.item),
        ThreadEvent::ItemUpdated(event) => (Phase::Updated, &event.item),
        ThreadEvent::ItemCompleted(event) => (Phase::Completed, &event.item),
        other => panic!("unexpected event {other:?}"),
    }
}

fn feed(mapper: &mut SessionUpdateMapper, updates: Vec<Value>) -> Vec<ThreadEvent> {
    updates.into_iter().flat_map(|update| mapper.apply(update)).collect()
}

fn text_of(item: &ThreadItem) -> &str {
    match &item.details {
        ThreadItemDetails::AgentMessage(message) => &message.text,
        ThreadItemDetails::Reasoning(reasoning) => &reasoning.text,
        other => panic!("not a text item: {other:?}"),
    }
}

#[test]
fn external_acp_antigravity_denied_tool_call_maps_to_failed_invocation_and_output() {
    let mut mapper = SessionUpdateMapper::default();
    let events = feed(&mut mapper, fixture_session_updates("antigravity/prompt_permission_denied.jsonl"));

    // Hand-derived from the transcript: one `tool_call` (in_progress, with
    // rawInput), two status-only updates, then `failed` with denial text.
    assert_eq!(events.len(), 4, "{events:#?}");
    let (phase, started) = phase_item(&events[0]);
    assert_eq!(phase, Phase::Started);
    let ThreadItemDetails::ToolInvocation(invocation) = &started.details else {
        panic!("{started:?}")
    };
    assert_eq!(invocation.tool_name, "run_command");
    assert_eq!(invocation.tool_call_id.as_deref(), Some("call_16113954186307902115"));

    let (phase, updated) = phase_item(&events[1]);
    assert_eq!(phase, Phase::Updated);
    let ThreadItemDetails::ToolInvocation(invocation) = &updated.details else {
        panic!("{updated:?}")
    };
    assert_eq!(invocation.arguments.as_ref().and_then(|args| args["CommandLine"].as_str()), Some("ls -la"));

    let (phase, completed) = phase_item(&events[2]);
    assert_eq!(phase, Phase::Completed);
    assert_eq!(completed.id, started.id);
    let ThreadItemDetails::ToolInvocation(invocation) = &completed.details else {
        panic!("{completed:?}")
    };
    assert_eq!(invocation.status, ToolCallStatus::Failed);
    assert_eq!(invocation.outcome, Some(ToolOutcome::Error));

    let (phase, output) = phase_item(&events[3]);
    assert_eq!(phase, Phase::Completed);
    let ThreadItemDetails::ToolOutput(output) = &output.details else {
        panic!("{output:?}")
    };
    assert_eq!(output.tool_call_id.as_deref(), Some("call_16113954186307902115"));
    assert!(output.output.contains("user denied permission to run command"), "{}", output.output);

    let metadata = mapper.metadata();
    assert_eq!(metadata.title.as_deref(), Some("List Files In Directory"));
    assert_eq!(metadata.context_usage, Some((10_487, 1_048_576)));
    let commands: Vec<_> = metadata
        .available_commands
        .iter()
        .map(|command| command.name.as_str())
        .collect();
    assert_eq!(commands, ["goal", "compact", "schedule"]);
}

#[test]
fn external_acp_copilot_error_reply_is_rendered_as_agent_text() {
    let mut mapper = SessionUpdateMapper::default();
    let mut events = feed(&mut mapper, fixture_session_updates("copilot-cli/prompt_model_unavailable.jsonl"));
    events.extend(mapper.finish_turn(true));

    let expected = "Error: Execution failed: Model \"gpt-5.6-sol\" is not available.";
    assert_eq!(events.len(), 2, "{events:#?}");
    let (phase, started) = phase_item(&events[0]);
    assert_eq!((phase, text_of(started)), (Phase::Started, expected));
    let (phase, completed) = phase_item(&events[1]);
    assert_eq!((phase, text_of(completed)), (Phase::Completed, expected));
    assert_eq!(completed.id, started.id);

    let config_ids: Vec<_> = mapper
        .metadata()
        .config_options
        .iter()
        .map(|option| option.id.to_string())
        .collect();
    assert_eq!(config_ids, ["mode", "allow_all"]);
}

fn chunk(kind: &str, text: &str) -> Value {
    json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}})
}

#[test]
fn external_acp_thought_then_message_closes_reasoning_before_text() {
    let mut mapper = SessionUpdateMapper::default();
    let events = feed(
        &mut mapper,
        vec![
            chunk("agent_thought_chunk", "plan"),
            chunk("agent_message_chunk", "hi"),
            chunk("agent_message_chunk", " there"),
        ],
    );
    let summary: Vec<_> = events
        .iter()
        .map(|event| {
            let (phase, item) = phase_item(event);
            let kind = match item.details {
                ThreadItemDetails::Reasoning(_) => "reasoning",
                ThreadItemDetails::AgentMessage(_) => "message",
                _ => "other",
            };
            (phase, kind, text_of(item).to_string())
        })
        .collect();
    assert_eq!(
        summary,
        [
            (Phase::Started, "reasoning", "plan".to_string()),
            (Phase::Completed, "reasoning", "plan".to_string()),
            (Phase::Started, "message", "hi".to_string()),
            (Phase::Updated, "message", "hi there".to_string()),
        ]
    );
}

#[test]
fn external_acp_unknown_and_malformed_updates_are_skipped_without_state_change() {
    let mut mapper = SessionUpdateMapper::default();
    assert!(mapper.apply(json!({"sessionUpdate": "future_widget", "payload": 1})).is_empty());
    assert!(
        mapper
            .apply(json!({"sessionUpdate": "tool_call", "title": "missing id"}))
            .is_empty()
    );
    assert!(mapper.apply(json!({"no": "tag"})).is_empty());
    assert_eq!(*mapper.metadata(), super::SessionMetadata::default());
}

#[test]
fn external_acp_suppressed_replay_keeps_metadata_but_drops_transcript() {
    let mut mapper = SessionUpdateMapper::default();
    mapper.set_suppress_transcript(true);
    let events = feed(
        &mut mapper,
        vec![
            chunk("agent_message_chunk", "old reply"),
            json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "old tool"}),
            json!({"sessionUpdate": "session_info_update", "title": "Restored"}),
        ],
    );
    assert!(events.is_empty(), "{events:#?}");
    assert_eq!(mapper.metadata().title.as_deref(), Some("Restored"));

    mapper.set_suppress_transcript(false);
    assert_eq!(mapper.apply(chunk("agent_message_chunk", "new")).len(), 1);
}

#[test]
fn external_acp_cancelled_turn_fails_open_tool_calls() {
    let mut mapper = SessionUpdateMapper::default();
    let started =
        mapper.apply(json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "ls", "status": "pending"}));
    assert_eq!(started.len(), 1);
    let finished = mapper.finish_turn(false);
    assert_eq!(finished.len(), 1, "{finished:#?}");
    let (phase, item) = phase_item(&finished[0]);
    assert_eq!(phase, Phase::Completed);
    let ThreadItemDetails::ToolInvocation(invocation) = &item.details else {
        panic!("{item:?}")
    };
    assert_eq!((invocation.tool_name.as_str(), invocation.status.clone()), ("ls", ToolCallStatus::Failed));
}
