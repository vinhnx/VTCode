use super::exec_launch::MAX_TRACKED_EXEC_LAUNCHES;
use super::*;
use serde_json::json;

fn track_launch(tracker: &mut ExecutionContextTracker, item: &str, session: &str) {
    let args = json!({"cmd":"cargo check --locked"});
    let mut started = super::super::tool_started_event(item.into(), "exec_command", Some(&args), Some(item));
    tracker.annotate(&mut started);
    let pending = tracker
        .exec_session_output_event(item, "exec_command", &args, &json!({"session_id":session}))
        .unwrap();
    // A still-running session reports progress as `item.updated`; only the
    // terminal result is `item.completed`.
    let ThreadEvent::ItemUpdated(updated) = pending else {
        panic!("in-progress output must be item.updated")
    };
    let ThreadItemDetails::ToolOutput(output) = updated.item.details else {
        panic!("tool output expected")
    };
    assert_eq!(output.call_id, item);
    assert_eq!(output.status, crate::exec::events::ToolCallStatus::InProgress);
}

#[test]
fn detached_progress_snapshot_keeps_the_launch_open_and_uses_its_item_id() {
    let mut tracker = ExecutionContextTracker::default();
    tracker.begin("session", "turn", "Verify", InputOrigin::User);
    track_launch(&mut tracker, "launch", "run-detached");

    let event = tracker
        .detached_exec_progress_event("run-detached", "Compiling aws-lc-sys v0.46.0".into())
        .expect("detached snapshot");
    let ThreadEvent::ItemUpdated(updated) = event else {
        panic!("in-progress detached output must be item.updated")
    };
    assert_eq!(updated.item.id, format!("launch{}", crate::exec::events::EXEC_SESSION_OUTPUT_ITEM_SUFFIX));
    let ThreadItemDetails::ToolOutput(output) = updated.item.details else {
        panic!("tool output expected")
    };
    assert_eq!(output.call_id, "launch");
    assert_eq!(output.status, crate::exec::events::ToolCallStatus::InProgress);
    assert!(output.output.contains("Compiling aws-lc-sys"));

    // The launch stays tracked: a later terminal completion still closes it.
    let mut terminal = background("run-detached", "exec:run-detached", Some(0));
    let completed = tracker.background_exec_output_event(&mut terminal).expect("terminal output");
    let ThreadEvent::ItemCompleted(completed) = completed else {
        panic!("terminal output must be item.completed")
    };
    assert_eq!(completed.item.id, format!("launch{}", crate::exec::events::EXEC_SESSION_OUTPUT_ITEM_SUFFIX));
}

fn background(session: &str, task: &str, exit_code: Option<i32>) -> ThreadEvent {
    ThreadEvent::ItemCompleted(crate::exec::events::ItemCompletedEvent { item: crate::exec::events::ThreadItem {
        id: "background".into(), context: None,
        details: ThreadItemDetails::Harness(Box::new(serde_json::from_value(json!({
            "event":crate::exec::events::HarnessEventKind::BackgroundSubprocessCompleted,
            "task_id":task,"session_id":session,"exec_session_id":session,"exit_code":exit_code,"message":"observed exit",
        })).unwrap())),
    }})
}

#[test]
fn native_delegation_status_is_captured_only_for_its_recorded_parent() {
    let mut tracker = ExecutionContextTracker::default();
    let current = tracker.begin("parent", "turn", "Delegate", InputOrigin::User);
    let output = json!({
        "id":"agent-1", "session_id":"child", "parent_thread_id":"parent", "agent_name":"reviewer", "display_label":"Review", "description":"Check storage", "source":"builtin", "status":"running", "background":true, "depth":1, "created_at":"2026-10-03T00:00:00Z", "updated_at":"2026-10-03T00:00:01Z",
    });
    let event = tracker.delegation_status_events("call", "agent", &output).pop().unwrap();
    let ThreadEvent::ItemCompleted(completed) = event else {
        panic!("status event expected")
    };
    let context = completed.item.context.unwrap();
    assert_eq!(context.task_id, current.task_id);
    assert_eq!(context.actor_id, "child");
    assert_eq!(context.parent_actor_id.as_deref(), Some("parent"));
    let ThreadItemDetails::Harness(status) = completed.item.details else {
        panic!("harness status expected")
    };
    assert_eq!(status.status.as_deref(), Some("running"));
    assert!(tracker.delegation_status_events("call", "exec_command", &output).is_empty());
    assert!(
        tracker
            .delegation_status_events("call", "agent", &json!({"session_id":"child"}))
            .is_empty()
    );
    let mut unrelated = output.clone();
    unrelated["parent_thread_id"] = json!("unrelated");
    assert!(tracker.delegation_status_events("call", "agent", &unrelated).is_empty());
    assert!(
        tracker
            .delegation_status_events("wait", "agent", &json!({"completed":true,"entry":output}))
            .len()
            == 1
    );
}

#[test]
fn send_input_broadcast_emits_one_status_per_delivered_child() {
    let mut tracker = ExecutionContextTracker::default();
    tracker.begin("parent", "turn", "Message workers", InputOrigin::User);
    let output = json!({
        "delivered": 2, "failed": 1,
        "results": [
            {"id":"a","session_id":"child-a","display_label":"Server","delivery":"live","status":"running"},
            {"id":"missing","error":"Unknown subagent id missing"},
            {"id":"b","session_id":"child-b","display_label":"Desktop","delivery":"started","status":"queued"},
        ],
    });

    let events = tracker.delegation_status_events("call", "agent", &output);

    let summary = events
        .into_iter()
        .map(|event| {
            let ThreadEvent::ItemCompleted(completed) = event else {
                panic!("status event expected")
            };
            let context = completed.item.context.unwrap();
            let ThreadItemDetails::Harness(status) = completed.item.details else {
                panic!("harness status expected")
            };
            assert_eq!(context.parent_actor_id.as_deref(), Some("parent"));
            (completed.item.id, context.actor_id, status.message, status.status)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        [
            (
                "call:delegated-agent:a".to_string(),
                "child-a".to_string(),
                Some("Messaged Server (live)".to_string()),
                Some("running".to_string())
            ),
            (
                "call:delegated-agent:b".to_string(),
                "child-b".to_string(),
                Some("Messaged Desktop (started)".to_string()),
                Some("queued".to_string())
            ),
        ]
    );
}

#[test]
fn session_message_sends_emit_correlated_harness_status() {
    let mut tracker = ExecutionContextTracker::default();
    let current = tracker.begin("sess-a", "turn", "Ask peer", InputOrigin::User);
    let output = json!({"message_id": "msg-1", "to_session": "sess-b"});

    for tool in ["ask_session", "answer_session"] {
        let event = tracker.session_message_event("call", tool, &output).unwrap();
        let ThreadEvent::ItemCompleted(completed) = event else {
            panic!("status event expected for {tool}")
        };
        assert_eq!(completed.item.id, "call:session-message");
        let context = completed.item.context.unwrap();
        assert_eq!(context.task_id, current.task_id);
        assert_eq!(context.actor_id, "sess-a");
        let ThreadItemDetails::Harness(status) = completed.item.details else {
            panic!("harness status expected for {tool}")
        };
        assert_eq!(status.event, crate::exec::events::HarnessEventKind::SessionMessageSent);
        assert_eq!(status.session_id.as_deref(), Some("sess-b"));
        assert_eq!(status.correlation_id.as_deref(), Some("msg-1"));
    }

    // Discovery and unrelated tools produce no status event.
    assert!(tracker.session_message_event("call", "list_sessions", &output).is_none());
    assert!(tracker.session_message_event("call", "exec_command", &output).is_none());
    // Malformed outputs (missing routing fields) are ignored, not panicked on.
    assert!(
        tracker
            .session_message_event("call", "ask_session", &json!({"to_session": "sess-b"}))
            .is_none()
    );
    assert!(
        tracker
            .session_message_event("call", "ask_session", &json!({"message_id": "msg-1"}))
            .is_none()
    );
}

#[test]
fn tracker_mutations_publish_typed_checklist_snapshots() {
    use crate::exec::events::tracker::{TrackerItemState, TrackerItemStatus};

    let tracker = ExecutionContextTracker::default();
    let output = json!({
        "status": "updated",
        "checklist": {
            "title": "Release",
            "completed": 1,
            "total": 3,
            "items": [
                {"index": 1, "description": "Write code", "status": "completed"},
                {"index_path": "2.1", "description": "Review docs – expand later", "status": "in_progress"},
                {"description": "Ship it", "status": "blocked"},
            ],
        },
    });
    let event = tracker.tracker_status_event("task_tracker", &output).unwrap();
    let ThreadEvent::TrackerUpdated(snapshot) = event else {
        panic!("tracker snapshot expected")
    };
    assert_eq!(snapshot.title, "Release");
    assert_eq!((snapshot.completed, snapshot.total), (1, 3));
    assert_eq!(
        snapshot.items,
        vec![
            TrackerItemState {
                index_path: "1".to_string(),
                description: "Write code".to_string(),
                status: TrackerItemStatus::Completed,
            },
            TrackerItemState {
                index_path: "2.1".to_string(),
                description: "Review docs".to_string(),
                status: TrackerItemStatus::InProgress,
            },
            TrackerItemState {
                index_path: "3".to_string(),
                description: "Ship it".to_string(),
                status: TrackerItemStatus::Blocked,
            },
        ]
    );
}

#[test]
fn tracker_snapshots_prefer_explicit_counts_and_skip_malformed_rows() {
    use crate::exec::events::tracker::TrackerItemStatus;

    let tracker = ExecutionContextTracker::default();
    // Explicit counts win over derived ones.
    let explicit = json!({"checklist": {"title": "T", "completed": 5, "total": 9, "items": [
        {"index": 1, "description": "Only row", "status": "completed"},
    ]}});
    let event = tracker.tracker_status_event("task_tracker", &explicit).unwrap();
    let ThreadEvent::TrackerUpdated(snapshot) = event else {
        panic!("tracker snapshot expected")
    };
    assert_eq!((snapshot.completed, snapshot.total), (5, 9));
    assert_eq!(snapshot.items.len(), 1);

    // Unknown statuses and blank descriptions drop; a missing status
    // defaults to pending; `text` backs `description`.
    let derived = json!({"checklist": {"items": [
        {"index": 1, "description": "Done", "status": "completed"},
        {"index": 2, "description": "Mystery", "status": "archived"},
        {"index": 3, "description": "   "},
        {"index": 4, "text": "Fallback", "status": "pending"},
        {"index": 5, "description": "Defaulted"},
    ]}});
    let event = tracker.tracker_status_event("task_tracker", &derived).unwrap();
    let ThreadEvent::TrackerUpdated(snapshot) = event else {
        panic!("tracker snapshot expected")
    };
    assert_eq!(
        snapshot
            .items
            .iter()
            .map(|item| (item.index_path.as_str(), item.description.as_str(), item.status))
            .collect::<Vec<_>>(),
        vec![
            ("1", "Done", TrackerItemStatus::Completed),
            ("4", "Fallback", TrackerItemStatus::Pending),
            ("5", "Defaulted", TrackerItemStatus::Pending),
        ]
    );
    assert_eq!((snapshot.completed, snapshot.total), (1, 3));

    // Reversed inputs keep input order with equal counts (asymmetric pair).
    let forward = json!({"checklist": {"items": [
        {"index": 1, "description": "Alpha", "status": "completed"},
        {"index": 2, "description": "Beta", "status": "pending"},
    ]}});
    let backward = json!({"checklist": {"items": [
        {"index": 2, "description": "Beta", "status": "pending"},
        {"index": 1, "description": "Alpha", "status": "completed"},
    ]}});
    let forward_items = match tracker.tracker_status_event("task_tracker", &forward) {
        Some(ThreadEvent::TrackerUpdated(snapshot)) => snapshot.items,
        _ => panic!("tracker snapshot expected"),
    };
    let backward_items = match tracker.tracker_status_event("task_tracker", &backward) {
        Some(ThreadEvent::TrackerUpdated(snapshot)) => snapshot.items,
        _ => panic!("tracker snapshot expected"),
    };
    assert_eq!(forward_items.len(), 2);
    assert_eq!(backward_items.len(), 2);
    assert_eq!(forward_items[0].description, "Alpha");
    assert_eq!(backward_items[0].description, "Beta");

    // Unrelated tools, missing checklists, and count-less empty
    // checklists produce no event.
    assert!(tracker.tracker_status_event("exec_command", &derived).is_none());
    assert!(tracker.tracker_status_event("task_tracker", &json!({"status": "ok"})).is_none());
    assert!(
        tracker
            .tracker_status_event("task_tracker", &json!({"checklist": {"title": "Empty", "items": []}}))
            .is_none()
    );
    // Explicit counts keep an empty checklist visible.
    let empty = tracker
        .tracker_status_event(
            "task_tracker",
            &json!({"checklist": {"title": "Empty", "completed": 0, "total": 0, "items": []}}),
        )
        .unwrap();
    let ThreadEvent::TrackerUpdated(snapshot) = empty else {
        panic!("tracker snapshot expected")
    };
    assert!(snapshot.items.is_empty());
    assert_eq!((snapshot.completed, snapshot.total), (0, 0));
}

#[test]
fn non_verification_poll_settles_the_original_command_card() {
    // The detached index was broadened to every launched command, but the
    // authoritative poll/wait result still has to close that command's card.
    // Otherwise a model that waits for the command (rather than relying on the
    // watcher) settles nothing: the watcher notice is suppressed as a
    // duplicate and the UI keeps showing "running" forever.
    let mut tracker = ExecutionContextTracker::default();
    tracker.begin("session", "turn", "Follow", InputOrigin::User);
    let args = json!({"command": "sleep 300"});
    let mut started =
        super::super::tool_started_event("inspect-call".into(), "exec_command", Some(&args), Some("inspect-call"));
    tracker.annotate(&mut started);
    assert!(tracker.exec_launches.is_empty());

    assert!(
        tracker
            .exec_session_output_event(
                "inspect-call",
                "exec_command",
                &args,
                &json!({"session_id":"run-inspect","lifecycle_state":"running"}),
            )
            .is_none(),
        "a yield only links the session"
    );

    let poll_args = json!({"session_id":"run-inspect","action":"wait"});
    let terminal = tracker
        .exec_session_output_event(
            "write-call",
            "write_stdin",
            &poll_args,
            &json!({"session_id":"run-inspect","exit_code":0,"output":"done"}),
        )
        .expect("the awaited result must settle the original card");
    let ThreadEvent::ItemCompleted(completed) = terminal else {
        panic!("terminal result must be item.completed")
    };
    assert_eq!(completed.item.id, format!("inspect-call{}", crate::exec::events::EXEC_SESSION_OUTPUT_ITEM_SUFFIX));
    let ThreadItemDetails::ToolOutput(output) = completed.item.details else {
        panic!("tool output expected")
    };
    assert_eq!(output.status, crate::exec::events::ToolCallStatus::Completed);
    assert_eq!(output.exit_code, Some(0));
    assert!(tracker.detached_launches.is_empty(), "the settled session must leave the detached index");
    assert!(tracker.exec_launches.is_empty(), "ordinary commands must not gain verifier result rows");
}

/// Closing a session ends its watcher, so the close itself has to end the item
/// that says the command runs.
#[test]
fn closing_a_session_ends_the_item_that_reports_it_as_running() {
    use crate::exec::events::ToolCallStatus;
    let close = json!({"session_id":"run-1","action":"close"});
    for (reported, ended_with, expected) in [
        (true, None, Some((ToolCallStatus::Failed, None))),
        (true, Some(0), Some((ToolCallStatus::Completed, Some(0)))),
        (true, Some(3), Some((ToolCallStatus::Failed, Some(3)))),
        // No item says that this one runs.
        (false, None, None),
    ] {
        let mut tracker = ExecutionContextTracker::default();
        tracker.begin("session", "turn", "Serve", InputOrigin::User);
        let args = json!({"command": "make serve"});
        let mut started =
            super::super::tool_started_event("launch".into(), "exec_command", Some(&args), Some("launch"));
        tracker.annotate(&mut started);
        let launched = json!({"session_id":"run-1"});
        assert!(
            tracker
                .exec_session_output_event("launch", "exec_command", &args, &launched)
                .is_none()
        );
        if reported {
            assert!(tracker.detached_exec_progress_event("run-1", "ready".into()).is_some());
        }
        let mut refuse = |output| tracker.exec_session_output_event("close", "write_stdin", &close, &output);
        assert!(refuse(json!({"success":false,"error":"denied"})).is_none());
        let mut closed = json!({"success":true,"session_id":"run-1","backend":"pipe"});
        if let Some(code) = ended_with {
            closed["process_exit_code"] = json!(code);
        }
        let settled = tracker
            .exec_session_output_event("close", "write_stdin", &close, &closed)
            .map(|event| {
                let ThreadEvent::ItemCompleted(completed) = event else {
                    panic!("a closed session is over")
                };
                assert_eq!(completed.item.id, "launch:exec-session-output");
                let ThreadItemDetails::ToolOutput(output) = completed.item.details else {
                    panic!("tool output expected")
                };
                assert_eq!(output.output, "ready", "the end keeps what the command printed");
                (output.status, output.exit_code)
            });
        assert_eq!(settled, expected);
        assert!(tracker.detached_launches.is_empty(), "the session is gone");
    }
}

/// A verifier is followed twice, but its item ends once.
#[test]
fn closing_a_finished_verifier_does_not_end_its_item_again() {
    let mut tracker = ExecutionContextTracker::default();
    tracker.begin("session", "turn", "Verify", InputOrigin::User);
    track_launch(&mut tracker, "check", "run-1");
    assert!(tracker.detached_exec_progress_event("run-1", "compiling".into()).is_some());
    let mut send = |action: &str, output| {
        let args = json!({"session_id":"run-1","action":action});
        tracker.exec_session_output_event("poll", "write_stdin", &args, &output)
    };
    assert!(send("wait", json!({"session_id":"run-1","exit_code":0,"output":"ok"})).is_some());
    let closed = json!({"success":true,"session_id":"run-1","process_exit_code":0});
    assert!(send("close", closed).is_none());
}

#[test]
fn detached_activity_follows_a_non_verification_launch_without_a_poll() {
    // The reported blocked-command shape is a verification command, but every
    // yielded command must follow its own card. An inspection/run command must
    // get live progress and one terminal update without broadening the
    // verification-only result mapping (which would duplicate result rows).
    let mut tracker = ExecutionContextTracker::default();
    tracker.begin("session", "turn", "Follow", InputOrigin::User);
    let args = json!({"command": "sleep 300"});
    let mut started =
        super::super::tool_started_event("inspect-call".into(), "exec_command", Some(&args), Some("inspect-call"));
    tracker.annotate(&mut started);
    assert!(tracker.exec_launches.is_empty(), "inspection must not enter the verifier mapping");
    assert_eq!(tracker.detached_launches.len(), 1);

    // The yield result only links the session: no duplicate result event.
    assert!(
        tracker
            .exec_session_output_event(
                "inspect-call",
                "exec_command",
                &args,
                &json!({"session_id":"run-inspect","lifecycle_state":"running"}),
            )
            .is_none()
    );
    let output_item = format!("inspect-call{}", crate::exec::events::EXEC_SESSION_OUTPUT_ITEM_SUFFIX);
    let progress = tracker
        .detached_exec_progress_event("run-inspect", "while-blocked\n".into())
        .expect("live progress with no poll");
    let ThreadEvent::ItemUpdated(updated) = progress else {
        panic!("still-running progress must be item.updated")
    };
    assert_eq!(updated.item.id, output_item);
    let ThreadItemDetails::ToolOutput(output) = updated.item.details else {
        panic!("tool output expected")
    };
    assert_eq!(output.status, crate::exec::events::ToolCallStatus::InProgress);
    assert!(output.output.contains("while-blocked"), "blocked line missing: {output:?}");

    let terminal = tracker
        .background_exec_output_event(&mut background("run-inspect", "exec:run-inspect", Some(0)))
        .expect("terminal update with no poll");
    let ThreadEvent::ItemCompleted(completed) = terminal else {
        panic!("terminal output must be item.completed")
    };
    assert_eq!(completed.item.id, output_item);
    let ThreadItemDetails::ToolOutput(output) = completed.item.details else {
        panic!("tool output expected")
    };
    assert_eq!(output.exit_code, Some(0));
    assert_eq!(output.status, crate::exec::events::ToolCallStatus::Completed);
    assert!(tracker.detached_launches.is_empty(), "terminal must consume the detached mapping");
    assert!(
        tracker
            .background_exec_output_event(&mut background("run-inspect", "exec:run-inspect", Some(0)))
            .is_none(),
        "a second terminal notice must not replay"
    );
}

#[test]
fn exec_session_mapping_is_bounded_and_isolates_actors_and_unrelated_sessions() {
    let mut tracker = ExecutionContextTracker::default();
    let original = tracker.begin("root", "turn-1", "Verify", InputOrigin::User);
    for index in 0..=MAX_TRACKED_EXEC_LAUNCHES {
        track_launch(&mut tracker, &format!("launch-{index}"), &format!("session-{index}"));
    }
    assert_eq!(tracker.exec_launches.len(), MAX_TRACKED_EXEC_LAUNCHES);
    assert!(
        tracker
            .exec_session_output_event(
                "poll",
                "write_stdin",
                &json!({"session_id":"session-0","chars":""}),
                &json!({"exit_code":0})
            )
            .is_none()
    );
    assert!(
        tracker
            .exec_session_output_event(
                "poll",
                "write_stdin",
                &json!({"session_id":"unknown","chars":""}),
                &json!({"exit_code":0})
            )
            .is_none()
    );
    tracker.begin("other-actor", "turn-2", "Unrelated actor", InputOrigin::User);
    assert!(
        tracker
            .exec_session_output_event(
                "poll",
                "write_stdin",
                &json!({"session_id":"session-1","chars":""}),
                &json!({"exit_code":0})
            )
            .is_none()
    );
    tracker.begin("root", "turn-3", "Another task", InputOrigin::User);
    let completed = tracker
        .exec_session_output_event(
            "poll",
            "write_stdin",
            &json!({"session_id":"session-1","chars":""}),
            &json!({"exit_code":0}),
        )
        .unwrap();
    let ThreadEvent::ItemCompleted(completed) = completed else {
        panic!("completion expected")
    };
    let context = completed.item.context.unwrap();
    assert_eq!(context.task_id, original.task_id);
    assert_eq!(context.turn_id, "turn-1");
    assert_eq!(context.actor_id, "root");
    assert_eq!(tracker.exec_launches.len(), MAX_TRACKED_EXEC_LAUNCHES - 1);
}

#[test]
fn raw_background_exit_correlates_to_the_original_verifier_only() {
    let mut tracker = ExecutionContextTracker::default();
    let original = tracker.begin("root", "turn", "Verify", InputOrigin::User);
    track_launch(&mut tracker, "original-call", "session");
    assert!(
        tracker
            .background_exec_output_event(&mut background("other", "exec:other", Some(0)))
            .is_none()
    );
    assert!(
        tracker
            .background_exec_output_event(&mut background("session", "managed-task", Some(0)))
            .is_none()
    );
    let pending = tracker
        .background_exec_output_event(&mut background("session", "exec:session", None))
        .unwrap();
    let ThreadEvent::ItemUpdated(pending) = pending else {
        panic!("pending output must be item.updated")
    };
    let ThreadItemDetails::ToolOutput(output) = pending.item.details else {
        panic!("tool output expected")
    };
    assert_eq!(output.status, crate::exec::events::ToolCallStatus::InProgress);
    tracker.begin("root", "new-turn", "Another task", InputOrigin::User);
    let mut raw = background("session", "exec:session", Some(7));
    tracker.annotate(&mut raw);
    let terminal = tracker.background_exec_output_event(&mut raw).unwrap();
    tracker.annotate(&mut raw);
    let ThreadEvent::ItemCompleted(raw) = raw else {
        panic!("raw completion expected")
    };
    assert_eq!(raw.item.context.unwrap().task_id, original.task_id);
    assert_eq!(tracker.current.as_ref().unwrap().turn_id, "new-turn");
    let ThreadEvent::ItemCompleted(terminal) = terminal else {
        panic!("terminal output expected")
    };
    assert_eq!(terminal.item.context.unwrap().task_id, original.task_id);
    let ThreadItemDetails::ToolOutput(output) = terminal.item.details else {
        panic!("tool output expected")
    };
    assert_eq!(output.call_id, "original-call");
    assert_eq!(output.status, crate::exec::events::ToolCallStatus::Failed);
    assert_eq!(output.exit_code, Some(7));
    assert!(
        tracker
            .background_exec_output_event(&mut background("session", "exec:session", Some(0)))
            .is_none()
    );
}

#[test]
fn execution_task_identity_survives_corrections_and_handoffs() {
    let mut tracker = ExecutionContextTracker::default();
    let first = tracker.begin("root", "turn-1", "Fix login", InputOrigin::User);
    for (turn, origin) in [
        ("turn-2", InputOrigin::Correction),
        ("turn-3", InputOrigin::PlanApproval),
        ("turn-4", InputOrigin::Continuation),
        ("turn-5", InputOrigin::Retry),
    ] {
        let current = tracker.begin("root", turn, "changed input", origin);
        assert_eq!(current.task_id, first.task_id);
        assert_eq!(current.goal.as_deref(), Some("Fix login"));
        assert_eq!(current.turn_id, turn);
    }
    let next = tracker.begin("root", "turn-6", "Add logging", InputOrigin::User);
    assert_ne!(next.task_id, first.task_id);
    assert_eq!(next.goal.as_deref(), Some("Add logging"));
}

#[test]
fn public_decision_bounds_are_validated_in_characters_and_fail_closed() {
    assert!(validate_decision_input(json!({"summary":"é".repeat(240),"rationale":"r".repeat(1000),"alternatives":["a","b","c"],"evidence_ids":vec!["id";8]})).is_ok());
    for invalid in [
        json!({"summary":"a".repeat(241),"rationale":"why"}),
        json!({"summary":"choice","rationale":"a".repeat(1001)}),
        json!({"summary":"choice","rationale":"why","alternatives":["a","b","c","d"]}),
        json!({"summary":"choice","rationale":"why","evidence_ids":[""]}),
        json!({"summary":"choice","rationale":"why","private_reasoning":"hidden"}),
        json!({"summary":" ","rationale":"why"}),
    ] {
        assert!(validate_decision_input(invalid).is_err());
    }
}

#[test]
fn public_decision_accepts_valid_common_output_metadata() {
    let args = json!({"summary":"Reuse parser","rationale":"Preserve validation","max_output_tokens":100});
    let decision = validate_decision_input(args.clone()).unwrap();
    assert_eq!(decision.summary, "Reuse parser");
    let event = super::super::tool_invocation_completed_event(
        "decision-call".into(),
        "record_decision",
        Some(&args),
        None,
        crate::exec::events::ToolCallStatus::Completed,
        crate::exec::events::ToolOutcome::Success,
    );
    assert!(structured_item_completed_event(&event).is_some());
    for invalid in [json!(0), json!(50_001), json!("100"), json!(1.5)] {
        let mut args = args.clone();
        args["max_output_tokens"] = invalid;
        assert!(validate_decision_input(args).is_err());
    }
}
