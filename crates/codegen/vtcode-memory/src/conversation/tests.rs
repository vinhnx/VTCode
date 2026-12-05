use super::*;
use vtcode_exec_events::*;

fn open_log(temp: &tempfile::TempDir) -> SessionEventLog {
    crate::open(temp.path(), "session", 10000).unwrap()
}

fn start(log: &SessionEventLog, turn: &str, goal: Option<&str>) {
    let mut event = TurnStartedEvent::default();
    event.context = Some(Box::new(ExecutionContext {
        task_id: format!("task-{turn}"),
        turn_id: turn.into(),
        actor_id: "root".into(),
        parent_actor_id: None,
        origin: InputOrigin::User,
        timestamp: "2026-12-05T00:00:00Z".into(),
        goal: goal.map(Into::into),
    }));
    log.append(&ThreadEvent::TurnStarted(event)).unwrap();
}

fn completed(log: &SessionEventLog, id: &str, details: ThreadItemDetails) {
    log.append(&ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: ThreadItem { id: id.into(), context: None, details },
    }))
    .unwrap();
}

fn agent(log: &SessionEventLog, id: &str, text: &str) {
    completed(log, id, ThreadItemDetails::AgentMessage(AgentMessageItem { text: text.into() }));
}

fn post(log: &SessionEventLog, id: &str, text: &str, is_final: bool) {
    completed(log, id, ThreadItemDetails::UserMessage(Box::new(UserMessageItem { text: text.into(), is_final })));
}

fn finish(log: &SessionEventLog, final_response_item_id: Option<&str>) {
    log.append(&ThreadEvent::TurnCompleted(TurnCompletedEvent {
        final_response_item_id: final_response_item_id.map(|id| Box::new(id.to_owned())),
        usage: Usage::default(),
        completed_at: None,
        in_progress_exec_sessions: vec![],
    }))
    .unwrap();
}

/// (role, text, is_final, item_id) for compact assertions.
fn summary(model: &ConversationModel) -> Vec<(ConversationRole, &str, bool, Option<&str>)> {
    model
        .entries
        .iter()
        .map(|entry| (entry.role, entry.text.as_str(), entry.is_final, entry.item_id.as_deref()))
        .collect()
}

use ConversationRole::{Agent, User};

#[test]
fn posts_replace_commentary_and_keep_their_order_and_final_flag() {
    let temp = tempfile::tempdir().unwrap();
    let log = open_log(&temp);
    start(&log, "t1", Some("Fix the build"));
    agent(&log, "c1", "Looking at the error first.");
    post(&log, "p1", "Found a missing import.", false);
    agent(&log, "c2", "Now re-running the check.");
    post(&log, "p2", "Build is green.", true);
    finish(&log, Some("c2"));

    let model = query_conversation(&log).unwrap();
    assert_eq!(
        summary(&model),
        vec![
            (User, "Fix the build", false, None),
            (Agent, "Found a missing import.", false, Some("p1")),
            (Agent, "Build is green.", true, Some("p2")),
        ]
    );
    assert!(model.entries.iter().all(|entry| entry.turn_id.as_deref() == Some("t1")));
}

#[test]
fn turn_without_posts_uses_the_named_final_response_not_the_last_message() {
    let temp = tempfile::tempdir().unwrap();
    let log = open_log(&temp);
    start(&log, "t1", Some("Summarize"));
    agent(&log, "a1", "The summary.");
    agent(&log, "a2", "Trailing commentary.");
    finish(&log, Some("a1"));

    assert_eq!(
        summary(&query_conversation(&log).unwrap()),
        vec![
            (User, "Summarize", false, None),
            (Agent, "The summary.", true, Some("a1"))
        ]
    );
}

#[test]
fn turn_without_a_phase_falls_back_to_its_last_agent_message() {
    let temp = tempfile::tempdir().unwrap();
    let log = open_log(&temp);
    start(&log, "t1", Some("Explain"));
    agent(&log, "a1", "Thinking out loud.");
    agent(&log, "a2", "Here is the answer.");
    // A dangling id behaves like no id at all.
    finish(&log, Some("missing"));
    start(&log, "t2", Some("Again"));
    agent(&log, "b1", "Only message.");
    finish(&log, None);

    assert_eq!(
        summary(&query_conversation(&log).unwrap()),
        vec![
            (User, "Explain", false, None),
            (Agent, "Here is the answer.", true, Some("a2")),
            (User, "Again", false, None),
            (Agent, "Only message.", true, Some("b1")),
        ]
    );
}

#[test]
fn interrupted_and_failed_turns_keep_their_last_message_unmarked() {
    let temp = tempfile::tempdir().unwrap();
    let log = open_log(&temp);
    start(&log, "t1", Some("First"));
    agent(&log, "a1", "Partial progress.");
    log.append(&ThreadEvent::TurnFailed(TurnFailedEvent {
        completed_at: None,
        message: "provider error".into(),
        usage: None,
    }))
    .unwrap();
    // A new turn starting closes an open turn as interrupted.
    start(&log, "t2", Some("Second"));
    agent(&log, "b1", "Cut off here.");
    start(&log, "t3", None);
    // The log ending mid-turn keeps posts as recorded.
    post(&log, "p1", "Still working.", false);

    assert_eq!(
        summary(&query_conversation(&log).unwrap()),
        vec![
            (User, "First", false, None),
            (Agent, "Partial progress.", false, Some("a1")),
            (User, "Second", false, None),
            (Agent, "Cut off here.", false, Some("b1")),
            (Agent, "Still working.", false, Some("p1")),
        ]
    );
}

#[test]
fn revision_tracks_retained_records() {
    let temp = tempfile::tempdir().unwrap();
    let log = open_log(&temp);
    start(&log, "t1", Some("Hello"));
    let before = query_conversation(&log).unwrap();
    assert_eq!(before.revision, query_conversation(&log).unwrap().revision);
    assert_eq!(before.session_id, "session");

    agent(&log, "a1", "Hi.");
    finish(&log, None);
    let after = query_conversation(&log).unwrap();
    assert_ne!(before.revision, after.revision);
    assert_eq!(after.entries.len(), 2);
    assert_eq!(after.malformed_records, 0);
}
