use super::*;
use crate::subagents::MAX_SUBAGENT_COLOR_BYTES;
use crate::subagents::MAX_SUBAGENT_ENTRIES;
use crate::subagents::MAX_SUBAGENT_PREVIEW_BYTES;
use crate::subagents::MAX_SUBAGENT_SUMMARY_BYTES;
use serde_json::json;

fn summary(id: &str, preview: String) -> SubagentSummary {
    SubagentSummary {
        id: id.into(),
        session_id: Some(format!("{id}-session")),
        display_label: "Server".into(),
        agent_name: "worker".into(),
        color: Some("cyan".into()),
        kind: SubagentKind::Delegated,
        state: SubagentRunState::Running,
        exit_code: None,
        summary: Some("s".repeat(MAX_SUBAGENT_SUMMARY_BYTES + 10)),
        preview,
        updated_at_ms: 1,
        started_at_ms: None,
    }
}

#[test]
fn subagents_notification_is_bounded_and_keeps_preview_tail_on_char_boundary() {
    // Multi-byte characters straddle the cut so the bound must move to a boundary.
    let preview = format!("{}end", "\u{e9}".repeat(MAX_SUBAGENT_PREVIEW_BYTES));
    let entries = (0..=MAX_SUBAGENT_ENTRIES).map(|index| summary(&format!("agent-{index}"), preview.clone()));

    let changed = SubagentsChanged::bounded("parent".into(), entries);

    assert_eq!(changed.entries.len(), MAX_SUBAGENT_ENTRIES);
    assert!(changed.truncated);
    let first = &changed.entries[0];
    assert!(first.preview.len() <= MAX_SUBAGENT_PREVIEW_BYTES);
    assert!(first.preview.ends_with("end"), "the newest output is kept");
    assert!(first.summary.as_ref().unwrap().len() <= MAX_SUBAGENT_SUMMARY_BYTES);

    let small = SubagentsChanged::bounded("parent".into(), [summary("a", "tail".into())]);
    assert!(!small.truncated);
    assert_eq!(small.entries[0].preview, "tail");
}

#[test]
fn subagents_wire_shape_is_camel_case_and_round_trips() {
    let changed = SubagentsChanged::bounded("parent".into(), [summary("a", "tail".into())]);
    let value = serde_json::to_value(&changed).unwrap();
    assert_eq!(value["entries"][0]["sessionId"], "a-session");
    assert_eq!(value["entries"][0]["state"], "running");
    assert_eq!(value["entries"][0]["kind"], "delegated");
    assert_eq!(value["entries"][0]["color"], "cyan");
    assert_eq!(serde_json::from_value::<SubagentsChanged>(value).unwrap(), changed);
    assert!(SubagentRunState::Waiting.is_live());
    assert!(!SubagentRunState::Exited.is_live());
}

#[test]
fn subagent_history_params_reject_unknown_fields() {
    let params = serde_json::json!({
        "sessionId": "parent", "childSessionId": "child", "requestId": "r", "limit": 10,
    });
    let parsed: SubagentHistoryParams = serde_json::from_value(params.clone()).unwrap();
    assert_eq!(parsed.before_index, None);
    let mut extra = params;
    extra["path"] = serde_json::json!("/etc/passwd");
    assert!(serde_json::from_value::<SubagentHistoryParams>(extra).is_err());
    assert_eq!(method::SUBAGENTS_CHANGED, "session/subagents");
    assert_eq!(method::SUBAGENT_HISTORY, "session/subagent/history");
}

#[test]
fn subagent_color_is_optional_and_oversized_tokens_are_dropped() {
    let mut legacy = serde_json::to_value(summary("a", "tail".into())).unwrap();
    assert!(legacy.as_object_mut().unwrap().remove("color").is_some(), "the fixture sets a color");
    let parsed: SubagentSummary = serde_json::from_value(legacy).unwrap();
    assert_eq!(parsed.color, None, "pre-1.51 services send no color");
    assert!(serde_json::to_value(&parsed).unwrap().get("color").is_none(), "absent color is omitted");

    let mut long = summary("b", "tail".into());
    long.color = Some("x".repeat(MAX_SUBAGENT_COLOR_BYTES + 1));
    assert_eq!(long.bounded().color, None, "an oversized token is dropped, never cut");
    let mut hex = summary("c", "tail".into());
    hex.color = Some("#73a18e".into());
    assert_eq!(hex.bounded().color.as_deref(), Some("#73a18e"));
}

#[test]
fn task_requests_use_camel_case_and_reject_unknown_fields() {
    let stop = json!({ "sessionId": "s", "taskId": "run-1", "kind": "exec_session" });
    let params: TaskStopParams = serde_json::from_value(stop.clone()).unwrap();
    assert_eq!((params.task_id.as_str(), params.kind), ("run-1", SubagentKind::ExecSession));
    assert_eq!(serde_json::to_value(&params).unwrap(), stop);
    assert!(
        serde_json::from_value::<TaskStopParams>(json!({
            "sessionId": "s", "taskId": "run-1", "kind": "exec_session", "all": true
        }))
        .is_err()
    );

    let message = json!({ "sessionId": "s", "agentId": "agent-1", "message": "go on" });
    let params: SubagentMessageParams = serde_json::from_value(message.clone()).unwrap();
    assert_eq!(serde_json::to_value(&params).unwrap(), message);

    let result = ExecBackgroundResult {
        session_id: "s".into(),
        outcome: ExecBackgroundOutcome::AtCapacity,
    };
    assert_eq!(serde_json::to_value(result).unwrap(), json!({ "sessionId": "s", "outcome": "atCapacity" }));
}
