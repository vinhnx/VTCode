use super::super::QueuedSubmission;
use super::*;

fn queued_row(echo_id: &str, entry_id: &str, prompt: &str) -> QueuedSubmission {
    QueuedSubmission {
        echo_id: echo_id.to_string(),
        entry_id: Some(entry_id.to_string()),
        prompt: prompt.to_string(),
        user_attachments: Vec::new(),
        acknowledged: true,
        intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
    }
}

fn seed_rejected_steer_banner(
    view: &mut DesktopView,
    cx: &mut gpui_kit::Context<DesktopView>,
    echo_id: &str,
    entry_id: &str,
) {
    view.selected_session_id = Some("session".to_string());
    view.prompt_queue
        .queued_submissions
        .push(queued_row(echo_id, entry_id, "ship it"));
    let _ = view
        .prompt_queue
        .steer_pending
        .insert(echo_id.into(), format!("receipt-{entry_id}"));
    view.handle_backend_event(
        BackendEvent::TurnSteerResult(serde_json::json!({
            "sessionId": "session",
            "turnId": "turn-1",
            "receiptId": format!("receipt-{entry_id}"),
            "entryId": entry_id,
            "accepted": false,
            "reason": "superseded",
            "queueDepth": 1,
        })),
        cx,
    );
    assert!(view.error.as_deref().is_some_and(|error| error.contains("Superseded")));
}

#[gpui_kit::test]
fn a_second_steer_is_suppressed_while_a_receipt_is_pending(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".to_string());
        for (echo, entry, prompt) in [("echo-a", "qe-1", "first"), ("echo-b", "qe-2", "second")] {
            view.prompt_queue.queued_submissions.push(QueuedSubmission {
                echo_id: echo.into(),
                entry_id: Some(entry.into()),
                prompt: prompt.into(),
                user_attachments: Vec::new(),
                acknowledged: true,
                intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
            });
        }
        view.steer_queued_submission("echo-a", cx);
        view.steer_queued_submission("echo-b", cx);
        assert_eq!(view.prompt_queue.steer_pending.len(), 1, "only one steer may be in flight");
    });
    assert!(requests.try_recv().is_ok(), "the first steer request is sent");
    assert!(requests.try_recv().is_err(), "the second steer must be suppressed while pending");
}

#[gpui_kit::test]
fn steer_result_acceptance_removes_only_the_addressed_row(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: "echo-steer".into(),
            entry_id: Some("qe-1".into()),
            prompt: "ship it".into(),
            user_attachments: Vec::new(),
            acknowledged: true,
            intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
        });
        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: "echo-other".into(),
            entry_id: Some("qe-2".into()),
            prompt: "stay queued".into(),
            user_attachments: Vec::new(),
            acknowledged: true,
            intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
        });
        let _ = view.prompt_queue.steer_pending.insert("echo-steer".into(), "receipt-1".into());
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(serde_json::json!({
                "sessionId": "session",
                "turnId": "turn-1",
                "receiptId": "receipt-1",
                "entryId": "qe-1",
                "accepted": true,
                "intentId": "intent-1",
                "queueDepth": 1,
            })),
            cx,
        );
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1, "only the accepted row is removed");
        assert_eq!(view.prompt_queue.queued_submissions[0].echo_id, "echo-other");
        let ids: Vec<_> = view.transcript.items().map(|item| item.id.as_str()).collect();
        assert_eq!(ids.iter().filter(|id| **id == "echo-steer").count(), 1);
        assert!(!ids.contains(&"echo-other"));
        assert!(view.prompt_queue.steer_pending.is_empty());
        assert_eq!(view.prompt_queue.queue_depth, 1);
    });
}

#[gpui_kit::test]
fn steer_result_that_overshoots_its_response_still_claims_the_pending_row(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: "echo-fast".into(),
            entry_id: Some("qe-1".into()),
            prompt: "ship it".into(),
            user_attachments: Vec::new(),
            acknowledged: true,
            intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
        });
        // The response has not arrived yet, so no receipt id is bound.
        let _ = view.prompt_queue.steer_pending.insert("echo-fast".into(), String::new());
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(serde_json::json!({
                "sessionId": "session",
                "turnId": "turn-1",
                "receiptId": "receipt-arrived-first",
                "entryId": "qe-1",
                "accepted": true,
                "intentId": "intent-1",
                "queueDepth": 0,
            })),
            cx,
        );
        assert!(view.prompt_queue.queued_submissions.is_empty(), "the accepted row must leave the queue mirror");
        assert!(view.prompt_queue.steer_pending.is_empty(), "the pending steer must be released");
    });
}

/// The service publishes the terminal result before the queue snapshot (see
/// `resolve_steer_receipt`). Steering a non-oldest row must therefore leave the
/// client mirror holding the two survivors with their authoritative ids: the
/// addressed row is removed by echo id first, so the snapshot's depth-based
/// front-truncation has nothing left to drop.
#[gpui_kit::test]
fn steering_a_middle_row_then_the_snapshot_keeps_the_other_rows(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        for (echo, entry, prompt) in [
            ("echo-older", "qe-1", "older"),
            ("echo-middle", "qe-2", "middle"),
            ("echo-newer", "qe-3", "newer"),
        ] {
            view.prompt_queue.queued_submissions.push(QueuedSubmission {
                echo_id: echo.into(),
                entry_id: Some(entry.into()),
                prompt: prompt.into(),
                user_attachments: Vec::new(),
                acknowledged: true,
                intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
            });
        }
        let _ = view
            .prompt_queue
            .steer_pending
            .insert("echo-middle".into(), "receipt-middle".into());

        // Result first: the addressed middle row is removed by echo id.
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(serde_json::json!({
                "sessionId": "session",
                "turnId": "turn-1",
                "receiptId": "receipt-middle",
                "entryId": "qe-2",
                "accepted": true,
                "intentId": "intent-middle",
                "queueDepth": 2,
            })),
            cx,
        );
        // Snapshot second: depth 2 already matches the two remaining rows.
        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 2,
                "previews": ["older", "newer"],
                "entryIds": ["qe-1", "qe-3"],
            })),
            cx,
        );

        let prompts: Vec<&str> = view
            .prompt_queue
            .queued_submissions
            .iter()
            .map(|entry| entry.prompt.as_str())
            .collect();
        assert_eq!(prompts, vec!["older", "newer"], "the steered middle row leaves, both others stay");
        let ids: Vec<&str> = view
            .prompt_queue
            .queued_submissions
            .iter()
            .map(|entry| entry.entry_id.as_deref().unwrap_or(""))
            .collect();
        assert_eq!(ids, vec!["qe-1", "qe-3"], "ids are rebound to the authoritative snapshot");
        assert_eq!(view.prompt_queue.queue_depth, 2);
        assert!(view.prompt_queue.steer_pending.is_empty());
    });
}

#[gpui_kit::test]
fn steer_rpc_error_releases_the_gate_and_resumes_pending_intents(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".into());
        for (echo_id, entry_id) in [("echo-failed", "qe-failed"), ("echo-next", "qe-next")] {
            view.prompt_queue.queued_submissions.push(QueuedSubmission {
                echo_id: echo_id.into(),
                entry_id: Some(entry_id.into()),
                prompt: echo_id.into(),
                user_attachments: Vec::new(),
                acknowledged: true,
                intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
            });
        }
        view.steer_queued_submission("echo-failed", cx);
        assert!(view.prompt_queue.steer_response_pending);
        let BackendCommand::Request { method, .. } = requests.try_recv().expect("first steer") else {
            panic!("expected first steer");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_STEER);

        view.handle_backend_event(
            BackendEvent::Response {
                method: vtcode_desktop_protocol::method::TURN_STEER.into(),
                result: None,
                error: Some("steer transport failed".into()),
            },
            cx,
        );
        assert!(!view.prompt_queue.steer_response_pending, "an RPC error must release the response gate");
        assert!(view.prompt_queue.steer_pending.is_empty());
        assert_eq!(view.prompt_queue.queued_submissions.len(), 2, "the failed prompt stays queued");

        view.prompt_queue.queued_submissions[1].intent = super::super::QueuedSubmissionIntent::Steer;
        view.steer_acknowledged_submission(cx);
        let BackendCommand::Request { method, params } = requests.try_recv().expect("next steer") else {
            panic!("expected the next intent to resume");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_STEER);
        assert_eq!(params["entryId"], "qe-next");
    });
}

#[gpui_kit::test]
fn steer_result_rejection_keeps_the_row_and_reports_reason(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: "echo-steer".into(),
            entry_id: Some("qe-1".into()),
            prompt: "ship it".into(),
            user_attachments: Vec::new(),
            acknowledged: true,
            intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
        });
        let _ = view.prompt_queue.steer_pending.insert("echo-steer".into(), "receipt-2".into());
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(serde_json::json!({
                "sessionId": "session",
                "turnId": "turn-1",
                "receiptId": "receipt-2",
                "entryId": "qe-1",
                "accepted": false,
                "reason": "queueFull",
                "queueDepth": 1,
            })),
            cx,
        );
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1, "a rejected steer leaves the row available");
        assert!(view.prompt_queue.steer_pending.is_empty());
        assert!(view.error.as_deref().is_some_and(|error| error.contains("QueueFull")));
    });
}

#[gpui_kit::test]
fn rejected_steer_banner_clears_when_its_row_dispatches(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue
            .queued_submissions
            .push(queued_row("echo-steer", "qe-1", "ship it"));
        let _ = view.prompt_queue.steer_pending.insert("echo-steer".into(), "receipt-2".into());
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(serde_json::json!({
                "sessionId": "session",
                "turnId": "turn-1",
                "receiptId": "receipt-2",
                "entryId": "qe-1",
                "accepted": false,
                "reason": "superseded",
                "queueDepth": 1,
            })),
            cx,
        );
        assert!(view.error.as_deref().is_some_and(|error| error.contains("Superseded")));

        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 0,
                "previews": [],
                "droppedTotal": 0,
                "dispatchedEntryIds": ["qe-1"],
            })),
            cx,
        );

        assert!(view.error.is_none(), "dispatch retires the stale steering banner");
        assert!(view.prompt_queue.queued_submissions.is_empty());
        assert!(view.transcript.items().any(|item| item.text == "ship it"));
    });
}

#[gpui_kit::test]
fn dispatching_another_row_or_after_a_newer_error_keeps_the_banner(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue
            .queued_submissions
            .push(queued_row("echo-older", "qe-1", "older"));
        view.prompt_queue
            .queued_submissions
            .push(queued_row("echo-steer", "qe-2", "ship it"));
        let _ = view.prompt_queue.steer_pending.insert("echo-steer".into(), "receipt-2".into());
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(serde_json::json!({
                "sessionId": "session",
                "turnId": "turn-1",
                "receiptId": "receipt-2",
                "entryId": "qe-2",
                "accepted": false,
                "reason": "superseded",
                "queueDepth": 2,
            })),
            cx,
        );
        let rejection = view.error.clone();

        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 1,
                "previews": ["ship it"],
                "droppedTotal": 0,
                "dispatchedEntryIds": ["qe-1"],
            })),
            cx,
        );
        assert_eq!(view.error, rejection, "another row's dispatch cannot clear the banner");

        view.error = Some("newer error".to_string());
        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 0,
                "previews": [],
                "droppedTotal": 0,
                "dispatchedEntryIds": ["qe-2"],
            })),
            cx,
        );
        assert_eq!(view.error.as_deref(), Some("newer error"), "dispatch cannot clear a newer error");
    });
}

#[gpui_kit::test]
fn late_steer_rejection_after_dispatch_does_not_show_a_stale_banner(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        let _ = view
            .prompt_queue
            .steer_pending
            .insert("echo-steer".into(), "receipt-late".into());
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(serde_json::json!({
                "sessionId": "session",
                "turnId": "turn-1",
                "receiptId": "receipt-late",
                "entryId": "qe-1",
                "accepted": false,
                "reason": "superseded",
                "queueDepth": 0,
            })),
            cx,
        );
        assert!(view.error.is_none(), "an already-dispatched row must not regain a queued warning");
        assert!(view.prompt_queue.steer_pending.is_empty());
    });
}

#[gpui_kit::test]
fn accepted_steer_retry_clears_the_previous_rejection_banner(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue
            .queued_submissions
            .push(queued_row("echo-steer", "qe-1", "ship it"));
        let _ = view.prompt_queue.steer_pending.insert("echo-steer".into(), "receipt-2".into());
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(serde_json::json!({
                "sessionId": "session",
                "turnId": "turn-1",
                "receiptId": "receipt-2",
                "entryId": "qe-1",
                "accepted": false,
                "reason": "superseded",
                "queueDepth": 1,
            })),
            cx,
        );
        assert!(view.error.is_some());

        let _ = view.prompt_queue.steer_pending.insert("echo-steer".into(), "receipt-3".into());
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(serde_json::json!({
                "sessionId": "session",
                "turnId": "turn-1",
                "receiptId": "receipt-3",
                "entryId": "qe-1",
                "accepted": true,
                "intentId": "intent-3",
                "queueDepth": 0,
            })),
            cx,
        );
        assert!(view.error.is_none(), "a successful retry retires the old rejection");
        assert!(view.prompt_queue.queued_submissions.is_empty());
        assert!(view.transcript.items().any(|item| item.text == "ship it"));
    });
}

#[gpui_kit::test]
fn immediate_steer_refusal_banner_clears_when_its_row_dispatches(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue
            .queued_submissions
            .push(queued_row("echo-steer", "qe-1", "ship it"));
        let _ = view.prompt_queue.steer_pending.insert("echo-steer".into(), String::new());
        view.handle_backend_event(
            BackendEvent::Response {
                method: vtcode_desktop_protocol::method::TURN_STEER.into(),
                result: Some(serde_json::json!({
                    "sessionId": "session",
                    "steered": false,
                    "queueDepth": 1,
                    "pending": false,
                    "receiptId": "receipt-immediate",
                })),
                error: None,
            },
            cx,
        );
        assert!(view.error.as_deref().is_some_and(|error| error.contains("It stays queued")));

        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 0,
                "previews": [],
                "droppedTotal": 0,
                "dispatchedEntryIds": ["qe-1"],
            })),
            cx,
        );
        assert!(view.error.is_none(), "dispatch retires an immediate steering refusal too");
    });
}

#[gpui_kit::test]
fn legacy_depth_dispatch_clears_the_steer_banner(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue
            .queued_submissions
            .push(queued_row("echo-steer", "qe-1", "ship it"));
        view.prompt_queue.queue_depth = 1;
        let _ = view.prompt_queue.steer_pending.insert("echo-steer".into(), "receipt-2".into());
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(serde_json::json!({
                "sessionId": "session",
                "turnId": "turn-1",
                "receiptId": "receipt-2",
                "entryId": "qe-1",
                "accepted": false,
                "reason": "superseded",
                "queueDepth": 1,
            })),
            cx,
        );
        assert!(view.error.is_some());

        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 0,
                "previews": [],
                "droppedTotal": 0,
            })),
            cx,
        );
        assert!(view.error.is_none(), "legacy depth-based dispatch retires the banner");
        assert!(view.prompt_queue.queued_submissions.is_empty());
    });
}

#[gpui_kit::test]
fn discarded_steer_banner_clears_with_its_row(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        seed_rejected_steer_banner(view, cx, "echo-steer", "qe-1");
        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 0,
                "previews": [],
                "droppedTotal": 0,
                "dispatchedEntryIds": [],
                "discardedEntryIds": ["qe-1"],
            })),
            cx,
        );
        assert!(view.error.is_none(), "a discarded row must not leave a stale warning");
        assert!(view.prompt_queue.pending_dispatch_error.is_none());
        assert!(view.prompt_queue.queued_submissions.is_empty());
    });
}

#[gpui_kit::test]
fn evicted_steer_banner_clears_with_its_row(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        seed_rejected_steer_banner(view, cx, "echo-steer", "qe-1");
        view.prompt_queue.queue_depth = 1;
        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 0,
                "previews": [],
                "droppedTotal": 1,
            })),
            cx,
        );
        assert!(
            view.error.as_deref().is_some_and(|error| error.contains("dropped 1")),
            "eviction replaces the steering warning with the drop notice"
        );
        assert!(view.prompt_queue.pending_dispatch_error.is_none());
        assert!(view.prompt_queue.queued_submissions.is_empty());
    });
}

#[gpui_kit::test]
fn take_latest_retires_the_steer_banner(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        seed_rejected_steer_banner(view, cx, "echo-steer", "qe-1");
        view.backend = Some(BackendHandle { commands });
        view.take_latest_queued(cx);
        let BackendCommand::Request { method, .. } = requests.try_recv().expect("take latest") else {
            panic!("expected take latest");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_QUEUE_TAKE_LATEST);
        view.handle_backend_event(
            BackendEvent::Response {
                method: vtcode_desktop_protocol::method::TURN_QUEUE_TAKE_LATEST.into(),
                result: Some(serde_json::json!({
                    "sessionId": "session",
                    "queueDepth": 0,
                    "entryId": "qe-1",
                    "text": "ship it",
                })),
                error: None,
            },
            cx,
        );
        assert!(view.error.is_none(), "returning a rejected row to the composer retires its banner");
        assert!(view.prompt_queue.queued_submissions.is_empty());
        assert_eq!(view.composer_panel.pending_composer_restore.as_deref(), Some("ship it"));
    });
}

#[gpui_kit::test]
fn removing_a_steer_row_retires_its_banner(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        seed_rejected_steer_banner(view, cx, "echo-steer", "qe-1");
        view.backend = Some(BackendHandle { commands });
        view.remove_queued_submission("echo-steer", cx);
        assert!(view.error.is_none(), "removing a rejected row retires its stale warning");
        assert!(view.prompt_queue.queued_submissions.is_empty());
    });
}

#[gpui_kit::test]
fn clearing_queue_state_retires_the_steer_banner(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        seed_rejected_steer_banner(view, cx, "echo-steer", "qe-1");
        view.clear_queue_state();
        assert!(view.error.is_none(), "session teardown must not leak the old queue warning");
        assert!(view.prompt_queue.pending_dispatch_error.is_none());
    });
}
