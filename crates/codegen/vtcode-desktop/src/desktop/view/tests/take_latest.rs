//! Take-latest (Alt+Up) queue pop into the composer.

use super::turn_queue::{queued_draft, submit_response};
use super::*;

#[gpui_kit::test]
fn take_latest_restores_newest_text_into_composer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".to_string());
            view.running = true;
            view.enqueue_queued_submission(
                queued_draft("older"),
                super::super::QueuedSubmissionIntent::Queue { batchable: false },
                cx,
            )
            .expect("queue older");
            view.enqueue_queued_submission(
                queued_draft("newer"),
                super::super::QueuedSubmissionIntent::Queue { batchable: false },
                cx,
            )
            .expect("queue newer");
            assert!(view.confirm_oldest_queued_submission(None));
            assert!(view.confirm_oldest_queued_submission(None));
            view.take_latest_queued(cx);
            assert!(view.prompt_queue.take_latest_pending);
            view.take_latest_queued(cx);
        });
        // Two queued submits first, then exactly one take-latest (the duplicate
        // take is suppressed).
        for _ in 0..2 {
            let BackendCommand::Request { method, .. } = requests.try_recv().unwrap() else {
                panic!("expected queued submit");
            };
            assert_eq!(method, vtcode_desktop_protocol::method::TURN_SUBMIT);
        }
        let BackendCommand::Request { method, params } = requests.try_recv().unwrap() else {
            panic!("expected take-latest request");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_QUEUE_TAKE_LATEST);
        assert_eq!(params, serde_json::json!({ "sessionId": "session" }));
        assert!(requests.try_recv().is_err());
        view.update(cx, |view, cx| {
            view.event_tx
                .try_send(submit_response(
                    vtcode_desktop_protocol::method::TURN_QUEUE_TAKE_LATEST,
                    serde_json::json!({ "sessionId": "session", "text": "newer", "queueDepth": 1 }),
                ))
                .unwrap();
            let _batch_full = view.drain_events(window, cx);
            assert!(!view.prompt_queue.take_latest_pending);
            assert_eq!(view.prompt_queue.queue_depth, 1);
            let prompts: Vec<&str> = view
                .prompt_queue
                .queued_submissions
                .iter()
                .map(|entry| entry.prompt.as_str())
                .collect();
            assert_eq!(prompts, vec!["older"]);
            assert_eq!(
                view.composer_panel.composer.read(cx).value(),
                "newer",
                "popped text restores into the composer"
            );
            assert!(!view.transcript.items().any(|item| item.text == "newer"), "popped echo row is removed");
            assert!(!view.transcript.items().any(|item| item.text == "older"));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn alt_up_keypress_pops_newest_queued_into_composer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".to_string());
            view.running = true;
            view.enqueue_queued_submission(
                queued_draft("older"),
                super::super::QueuedSubmissionIntent::Queue { batchable: false },
                cx,
            )
            .expect("queue older");
            view.enqueue_queued_submission(
                queued_draft("newer"),
                super::super::QueuedSubmissionIntent::Queue { batchable: false },
                cx,
            )
            .expect("queue newer");
            assert!(view.confirm_oldest_queued_submission(None));
            assert!(view.confirm_oldest_queued_submission(None));
            view.composer_panel.composer.update(cx, |state, cx| {
                state.set_value("wip", window, cx);
                state.focus(window, cx);
            });
        });
        window.render_frame(cx);
        window.press("alt-up", cx);
        assert!(!view.read(cx).prompt_queue.take_latest_pending, "non-empty draft blocks the pop");
        view.update(cx, |view, cx| {
            view.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("", window, cx));
        });
        window.press("alt-up", cx);
        assert!(view.read(cx).prompt_queue.take_latest_pending);
    })
    .unwrap();
    for _ in 0..2 {
        let BackendCommand::Request { method, .. } = requests.try_recv().unwrap() else {
            panic!("expected queued submit");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_SUBMIT);
    }
    let BackendCommand::Request { method, params } = requests.try_recv().unwrap() else {
        panic!("expected take-latest request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_QUEUE_TAKE_LATEST);
    assert_eq!(params, serde_json::json!({ "sessionId": "session" }));
    assert!(requests.try_recv().is_err(), "one keypress sends exactly one take-latest");
}

#[gpui_kit::test]
fn take_latest_keeps_draft_and_retains_popped_text(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".to_string());
            view.running = true;
            view.enqueue_queued_submission(
                queued_draft("queued"),
                super::super::QueuedSubmissionIntent::Queue { batchable: false },
                cx,
            )
            .expect("queue");
            assert!(view.confirm_oldest_queued_submission(None));
            view.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("fresh draft", window, cx));
            view.take_latest_queued(cx);
            assert!(!view.prompt_queue.take_latest_pending, "non-empty composer blocks take-latest");
        });
        assert!(requests.try_recv().is_ok(), "queued submit");
        assert!(requests.try_recv().is_err(), "no take-latest request sent");
        view.update(cx, |view, cx| {
            // A draft typed during the round trip retains the popped text instead.
            view.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("", window, cx));
            view.take_latest_queued(cx);
            assert!(view.prompt_queue.take_latest_pending);
            view.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("typed meanwhile", window, cx));
            view.handle_backend_event(
                submit_response(
                    vtcode_desktop_protocol::method::TURN_QUEUE_TAKE_LATEST,
                    serde_json::json!({ "sessionId": "session", "text": "queued", "queueDepth": 0 }),
                ),
                cx,
            );
            assert!(!view.prompt_queue.take_latest_pending);
            assert!(view.prompt_queue.queued_submissions.is_empty());
            assert_eq!(
                view.composer_panel.composer.read(cx).value(),
                "typed meanwhile",
                "live draft is never clobbered"
            );
            assert_eq!(
                view.submissions.retained_submission.as_ref().map(|draft| draft.prompt.as_str()),
                Some("queued")
            );
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn take_latest_empty_and_error_responses_clear_pending(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(2);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue.queue_depth = 1;
        view.take_latest_queued(cx);
        assert!(view.prompt_queue.take_latest_pending);
        view.handle_backend_event(
            submit_response(
                vtcode_desktop_protocol::method::TURN_QUEUE_TAKE_LATEST,
                serde_json::json!({ "sessionId": "session", "text": null, "queueDepth": 0 }),
            ),
            cx,
        );
        assert!(!view.prompt_queue.take_latest_pending);
        assert_eq!(view.prompt_queue.queue_depth, 0);
        assert!(view.composer_panel.pending_composer_restore.is_none());

        view.prompt_queue.take_latest_pending = true;
        view.handle_backend_event(
            BackendEvent::Response {
                method: vtcode_desktop_protocol::method::TURN_QUEUE_TAKE_LATEST.to_string(),
                result: None,
                error: Some("gone".to_string()),
            },
            cx,
        );
        assert!(!view.prompt_queue.take_latest_pending, "error releases the in-flight guard");
    });
}

#[gpui_kit::test]
fn take_latest_skips_empty_queue_without_a_request(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(2);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".to_string());
        view.take_latest_queued(cx);
        assert!(!view.prompt_queue.take_latest_pending);
        view.prompt_queue.queue_depth = 1;
        view.backend = None;
        view.take_latest_queued(cx);
        assert!(!view.prompt_queue.take_latest_pending, "no backend sends nothing and reports no error");
        assert!(view.error.is_none());
    });
    assert!(requests.try_recv().is_err());
}
