//! Regressions for queued-turn liveness and steer/stop recovery of a hung turn.

use super::*;
use crate::desktop::view::{QueuedSubmission, SubmissionDraft};

#[gpui_kit::test]
fn running_turn_status_binds_the_turn_id_of_a_drained_turn(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".into());
        view.running = false;
        view.turn_lifecycle.active_turn_id = None;
        view.handle_backend_event(
            BackendEvent::TurnStatus(json!({
                "sessionId": "session",
                "turnId": "drained-turn",
                "status": "running",
            })),
            cx,
        );
        assert!(view.running, "a dispatch without a TURN_SUBMIT ack still starts a turn");
        assert_eq!(view.turn_lifecycle.active_turn_id.as_deref(), Some("drained-turn"));
    });
}

#[gpui_kit::test]
fn queue_submit_never_steers_even_with_a_live_turn(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".into());
        view.running = true;
        view.turn_lifecycle.active_turn_id = Some("turn-1".into());
        let draft = SubmissionDraft {
            prompt: "new instruction".into(),
            attachments: Vec::new(),
            echo_id: "echo-new".into(),
            delivery_uncertain: false,
        };
        assert!(view.enqueue_queued_submission(
            draft,
            super::super::QueuedSubmissionIntent::Queue { batchable: false },
            cx,
        ).is_ok());
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1, "the FIFO row waits for dispatch");
        assert!(view.prompt_queue.steer_pending.is_empty());
    });
    let BackendCommand::Request { method, params } = requests.try_recv().expect("submission request") else {
        panic!("expected a backend request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_SUBMIT);
    assert_eq!(params["prompt"], "new instruction");
    assert!(requests.try_recv().is_err(), "queue-only submission sends exactly one request");
}

#[gpui_kit::test]
fn queued_slash_intent_clears_the_legacy_batchable_marker(cx: &mut TestAppContext) {
    // Tab/Cmd+Enter set the legacy batchable wire marker for busy drafts, but
    // slash commands clear it (TUI parity). Every queued draft dispatches on
    // its own FIFO turn at dequeue time regardless of the marker.
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".into());
        view.running = true;
        view.turn_lifecycle.active_turn_id = Some("turn-1".into());
        let draft = SubmissionDraft {
            prompt: "  /review check the diff".into(),
            attachments: Vec::new(),
            echo_id: "echo-slash".into(),
            delivery_uncertain: false,
        };
        assert!(
            view.enqueue_queued_submission(draft, super::super::QueuedSubmissionIntent::Queue { batchable: true }, cx,)
                .is_ok()
        );
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1, "the slash row waits in FIFO");
        assert_eq!(
            view.prompt_queue.queued_submissions[0].intent,
            super::super::QueuedSubmissionIntent::Queue { batchable: false },
            "slash prompts mirror as standalone turns",
        );
    });
    let BackendCommand::Request { method, params } = requests.try_recv().expect("submission request") else {
        panic!("expected a backend request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_SUBMIT);
    assert_eq!(params["batchable"], false, "slash prompts clear the legacy batchable marker");
    assert!(requests.try_recv().is_err(), "queue-only submission sends exactly one request");
}

#[gpui_kit::test]
fn enter_steers_only_after_ack_and_uses_the_exact_entry_id(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            view.running = true;
            view.turn_lifecycle.active_turn_id = Some("turn-1".into());
            view.prompt_queue.queued_submissions.push(QueuedSubmission {
                echo_id: "echo-older".into(),
                entry_id: Some("qe-older".into()),
                prompt: "same text".into(),
                user_attachments: Vec::new(),
                acknowledged: true,
                intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
            });
            view.composer_panel.composer.update(cx, |state, cx| {
                state.set_value("same text", window, cx);
            });
            view.submit_steered_prompt(window, cx);
            assert_eq!(view.prompt_queue.queued_submissions.len(), 2);
            assert!(view.prompt_queue.steer_pending.is_empty(), "steer waits for the service identity");
        });
        let BackendCommand::Request { method, params } = requests.try_recv().expect("submit") else {
            panic!("expected submit");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_SUBMIT);
        assert_eq!(params["prompt"], "same text");
        assert!(requests.try_recv().is_err(), "no optimistic entryless steer");

        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::Response {
                    method: vtcode_desktop_protocol::method::TURN_SUBMIT.into(),
                    result: Some(json!({
                        "sessionId": "session", "turnId": "", "queued": true,
                        "queueDepth": 2, "entryId": "qe-newer",
                    })),
                    error: None,
                },
                cx,
            );
            let echo_id = view.prompt_queue.queued_submissions[1].echo_id.clone();
            assert!(view.prompt_queue.steer_pending.contains_key(&echo_id));
        });
        let BackendCommand::Request { method, params } = requests.try_recv().expect("steer") else {
            panic!("expected steer");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_STEER);
        assert_eq!(params["text"], "same text");
        assert_eq!(params["entryId"], "qe-newer", "duplicate text must not select the older row");
        assert!(requests.try_recv().is_err());

        view.update(cx, |view, cx| {
            let receipt_id = view.prompt_queue.steer_pending.values().next().cloned().expect("receipt");
            view.handle_backend_event(
                BackendEvent::TurnSteerResult(json!({
                    "sessionId": "session", "turnId": "turn-1", "receiptId": receipt_id,
                    "entryId": "qe-newer", "accepted": true, "queueDepth": 1,
                })),
                cx,
            );
            assert_eq!(view.prompt_queue.queued_submissions.len(), 1);
            assert_eq!(view.prompt_queue.queued_submissions[0].entry_id.as_deref(), Some("qe-older"));
            assert!(view.prompt_queue.steer_pending.is_empty());
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn dispatch_before_submit_ack_does_not_steer_a_stale_entry(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            view.running = true;
            view.turn_lifecycle.active_turn_id = Some("turn-1".into());
            view.composer_panel.composer.update(cx, |state, cx| {
                state.set_value("already dispatched", window, cx);
            });
            view.submit_steered_prompt(window, cx);
        });
        let _ = requests.try_recv().expect("submit");
        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::TurnQueueStatus(json!({
                    "sessionId": "session", "queueDepth": 0, "previews": [], "entryIds": [],
                    "dispatchedEntryIds": ["qe-early"],
                })),
                cx,
            );
            assert_eq!(view.prompt_queue.queued_submissions.len(), 1, "unbound row awaits its ack");
            view.handle_backend_event(
                BackendEvent::Response {
                    method: vtcode_desktop_protocol::method::TURN_SUBMIT.into(),
                    result: Some(json!({
                        "sessionId": "session", "turnId": "", "queued": true,
                        "queueDepth": 0, "entryId": "qe-early",
                    })),
                    error: None,
                },
                cx,
            );
            assert!(view.prompt_queue.queued_submissions.is_empty());
            assert!(view.prompt_queue.unmatched_dispatch_ids.is_empty());
            assert_eq!(view.transcript.items().filter(|item| item.text == "already dispatched").count(), 1);
        });
        assert!(requests.try_recv().is_err(), "a dispatched prompt must not receive a stale steer");
    })
    .unwrap();
}

#[gpui_kit::test]
fn enter_with_attachments_queues_instead_of_steering(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".into());
        view.running = true;
        view.turn_lifecycle.active_turn_id = Some("turn-1".into());
        let draft = SubmissionDraft {
            prompt: "inspect this".into(),
            attachments: vec![vtcode_desktop_protocol::TurnAttachment {
                path: "notes.txt".into(),
                text: "attachment body".into(),
            }],
            echo_id: "echo-attachment".into(),
            delivery_uncertain: false,
        };
        view.enqueue_queued_submission(draft, super::super::QueuedSubmissionIntent::Steer, cx)
            .expect("queue attachment");
        let _ = requests.try_recv().expect("submit");
        view.handle_backend_event(
            BackendEvent::Response {
                method: vtcode_desktop_protocol::method::TURN_SUBMIT.into(),
                result: Some(json!({
                    "sessionId": "session", "turnId": "", "queued": true,
                    "queueDepth": 1, "entryId": "qe-attachment",
                })),
                error: None,
            },
            cx,
        );
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1);
        assert!(view.prompt_queue.steer_pending.is_empty());
    });
    assert!(requests.try_recv().is_err(), "attachments must retain their full payload in FIFO");
}

#[gpui_kit::test]
fn sequential_enter_steers_wait_for_the_previous_response_and_result(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".into());
        view.running = true;
        view.turn_lifecycle.active_turn_id = Some("turn-1".into());
        let submissions = [("echo-first", "qe-first"), ("echo-second", "qe-second")];
        for (echo_id, _) in submissions {
            let draft = SubmissionDraft {
                prompt: echo_id.into(),
                attachments: Vec::new(),
                echo_id: echo_id.into(),
                delivery_uncertain: false,
            };
            view.enqueue_queued_submission(draft, super::super::QueuedSubmissionIntent::Steer, cx)
                .expect("queue");
            let _ = requests.try_recv().expect("submit");
        }
        for (_, entry_id) in submissions {
            view.handle_backend_event(
                BackendEvent::Response {
                    method: vtcode_desktop_protocol::method::TURN_SUBMIT.into(),
                    result: Some(json!({
                        "sessionId": "session", "turnId": "", "queued": true,
                        "queueDepth": 2, "entryId": entry_id,
                    })),
                    error: None,
                },
                cx,
            );
        }
        let BackendCommand::Request { method, params } = requests.try_recv().expect("first steer") else {
            panic!("expected first steer");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_STEER);
        assert_eq!(params["entryId"], "qe-first");
        assert!(requests.try_recv().is_err(), "single-flight suppresses the second steer");

        let first_echo = view.prompt_queue.steer_pending.keys().next().cloned().expect("first pending");
        view.handle_backend_event(
            BackendEvent::TurnSteerResult(json!({
                "sessionId": "session", "turnId": "turn-1", "receiptId": "receipt-first",
                "entryId": "qe-first", "accepted": true, "queueDepth": 1,
            })),
            cx,
        );
        assert!(!view.prompt_queue.steer_pending.contains_key(&first_echo));
        assert!(requests.try_recv().is_err(), "result-first still waits for its RPC response");

        view.handle_backend_event(
            BackendEvent::Response {
                method: vtcode_desktop_protocol::method::TURN_STEER.into(),
                result: Some(json!({
                    "sessionId": "session", "steered": true, "pending": true,
                    "receiptId": "receipt-first", "queueDepth": 1,
                })),
                error: None,
            },
            cx,
        );
        let BackendCommand::Request { method, params } = requests.try_recv().expect("second steer") else {
            panic!("expected second steer after the first response");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_STEER);
        assert_eq!(params["entryId"], "qe-second");
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1);
        assert_eq!(view.prompt_queue.queued_submissions[0].echo_id, "echo-second");
        assert!(requests.try_recv().is_err());
    });
}

#[gpui_kit::test]
fn enter_that_starts_immediately_does_not_steer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            view.running = true;
            view.composer_panel.composer.update(cx, |state, cx| {
                state.set_value("idle race", window, cx);
            });
            view.submit_steered_prompt(window, cx);
        });
        let _ = requests.try_recv().expect("submit");
        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::Response {
                    method: vtcode_desktop_protocol::method::TURN_SUBMIT.into(),
                    result: Some(json!({
                        "sessionId": "session", "turnId": "turn-new", "queued": false,
                    })),
                    error: None,
                },
                cx,
            );
            assert_eq!(view.turn_lifecycle.active_turn_id.as_deref(), Some("turn-new"));
        });
        assert!(requests.try_recv().is_err(), "an immediate turn must not also receive a steer");
    })
    .unwrap();
}

#[gpui_kit::test]
fn stop_without_a_turn_id_sends_no_session_wide_kill(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".into());
        view.running = true;
        view.turn_lifecycle.active_turn_id = None;
        view.turn_lifecycle.cancel_requested = true;
        view.try_send_pending_cancel(false);
        assert!(!view.turn_lifecycle.cancel_request_sent, "a turn-scoped cancel must be retried once the id arrives");
    });
    assert!(
        requests.try_recv().is_err(),
        "no live turn means no addressable cancel and no forced stop that could kill unrelated exec sessions"
    );
}
