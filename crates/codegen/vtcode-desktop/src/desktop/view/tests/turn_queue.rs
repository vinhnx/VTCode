use super::super::{QueuePanelState, QueuedSubmission, SubmissionDraft};
use super::*;

pub(super) fn queued_draft(prompt: &str) -> SubmissionDraft {
    SubmissionDraft {
        prompt: prompt.to_string(),
        attachments: Vec::new(),
        echo_id: format!("echo-{prompt}"),
        delivery_uncertain: false,
    }
}

pub(super) fn submit_response(method: &str, result: serde_json::Value) -> BackendEvent {
    BackendEvent::Response {
        method: method.to_string(),
        result: Some(result),
        error: None,
    }
}

#[gpui_kit::test]
fn submit_while_running_queues_with_batchable_flag(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".to_string());
            view.running = true;
            view.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("queued prompt", window, cx));
        });
        window.render_frame(cx);
        view.update(cx, |view, cx| {
            view.submit_prompt(window, cx);
        });
        let view = view.read(cx);
        assert_eq!(view.composer_panel.composer.read(cx).value(), "");
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1);
        assert_eq!(view.prompt_queue.queued_submissions[0].prompt, "queued prompt");
        assert!(!view.prompt_queue.queued_submissions[0].acknowledged);
        assert!(view.submissions.pending_submission.is_none(), "queue path leaves the immediate slot alone");
        assert!(!view.transcript.items().any(|item| item.text == "queued prompt"));
    })
    .unwrap();
    let BackendCommand::Request { method, params } = requests.try_recv().unwrap() else {
        panic!("expected turn request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_SUBMIT);
    assert_eq!(params["batchable"], false, "Send and Queue submit standalone turns");
}

#[gpui_kit::test]
fn submit_stays_blocked_without_backend_or_during_transitions(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(2);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("session".to_string());
            view.running = true;
            view.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("held draft", window, cx));
            view.submit_prompt(window, cx);
            assert_eq!(view.composer_panel.composer.read(cx).value(), "held draft", "no backend drops the submit");
        });
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.session_load.session_request = Some("session/load");
            view.submit_prompt(window, cx);
            assert_eq!(view.composer_panel.composer.read(cx).value(), "held draft", "transition drops the submit");
        });
    })
    .unwrap();
    assert!(requests.try_recv().is_err());
}

#[gpui_kit::test]
fn queued_ack_confirms_oldest_first_and_ignores_stale_acks(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".to_string());
        view.running = true;
        view.enqueue_queued_submission(
            queued_draft("first"),
            super::super::QueuedSubmissionIntent::Queue { batchable: false },
            cx,
        )
        .expect("queue first");
        view.enqueue_queued_submission(
            queued_draft("second"),
            super::super::QueuedSubmissionIntent::Queue { batchable: false },
            cx,
        )
        .expect("queue second");

        let ack = || {
            submit_response(
                vtcode_desktop_protocol::method::TURN_SUBMIT,
                serde_json::json!({ "sessionId": "session", "turnId": "", "queued": true, "queueDepth": 2 }),
            )
        };
        view.handle_backend_event(ack(), cx);
        assert!(view.prompt_queue.queued_submissions[0].acknowledged);
        assert!(!view.prompt_queue.queued_submissions[1].acknowledged, "FIFO confirmation");
        view.handle_backend_event(ack(), cx);
        assert!(view.prompt_queue.queued_submissions.iter().all(|entry| entry.acknowledged));
        view.handle_backend_event(ack(), cx);
        assert_eq!(view.prompt_queue.queued_submissions.len(), 2, "stale ack changes nothing");
        assert!(view.submissions.pending_submission.is_none());
    });
}

#[gpui_kit::test]
fn queued_ack_demotes_an_in_flight_immediate_submit(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.running = true;
        view.submissions.pending_submission = Some(queued_draft("gap submit"));
        view.handle_backend_event(
            submit_response(
                vtcode_desktop_protocol::method::TURN_SUBMIT,
                serde_json::json!({ "sessionId": "session", "turnId": "", "queued": true, "queueDepth": 1 }),
            ),
            cx,
        );
        assert!(view.submissions.pending_submission.is_none());
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1);
        assert_eq!(view.prompt_queue.queued_submissions[0].prompt, "gap submit");
        assert!(view.prompt_queue.queued_submissions[0].acknowledged);
        assert!(view.running, "demotion keeps the running state");
    });
}

#[gpui_kit::test]
fn immediate_ack_promotes_a_queued_entry_when_idle_first(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: "echo-promoted".to_string(),
            entry_id: None,
            prompt: "promoted".to_string(),
            attachments: Vec::new(),
            acknowledged: false,
            intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
        });
        view.handle_backend_event(
            submit_response(
                vtcode_desktop_protocol::method::TURN_SUBMIT,
                serde_json::json!({ "sessionId": "session", "turnId": "turn-1", "queued": false }),
            ),
            cx,
        );
        // Promotion runs the entry immediately: it leaves the pending
        // list (the service publishes no queue snapshot on immediate
        // dispatch, so keeping it would strand the row), while its
        // transcript echo stays as the running turn's user row.
        assert!(view.prompt_queue.queued_submissions.is_empty(), "promoted entry leaves the pending list");
        assert_eq!(view.queue_panel_state(), QueuePanelState::Hidden);
        assert!(view.transcript.items().any(|item| item.text == "promoted"), "echo stays as history");
        assert_eq!(view.turn_lifecycle.active_turn_id.as_deref(), Some("turn-1"));
        assert!(view.running);
    });
}

#[gpui_kit::test]
fn delayed_immediate_ack_leaves_newer_queue_entries_unconfirmed(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        // TurnStarted already cleared the pending submit and set the turn;
        // the queued entry arrived after and awaits its own ack.
        view.turn_lifecycle.active_turn_id = Some("turn-1".to_string());
        view.running = true;
        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: "echo-newer".to_string(),
            entry_id: None,
            prompt: "newer".to_string(),
            attachments: Vec::new(),
            acknowledged: false,
            intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
        });
        view.handle_backend_event(
            submit_response(
                vtcode_desktop_protocol::method::TURN_SUBMIT,
                serde_json::json!({ "sessionId": "session", "turnId": "turn-1", "queued": false }),
            ),
            cx,
        );
        assert!(!view.prompt_queue.queued_submissions[0].acknowledged, "newer entry keeps awaiting its own ack");
        assert_eq!(view.turn_lifecycle.active_turn_id.as_deref(), Some("turn-1"));
        assert!(view.running);
        view.handle_backend_event(
            submit_response(
                vtcode_desktop_protocol::method::TURN_SUBMIT,
                serde_json::json!({ "sessionId": "session", "turnId": "", "queued": true, "queueDepth": 1 }),
            ),
            cx,
        );
        assert!(view.prompt_queue.queued_submissions[0].acknowledged, "its own ack confirms it");
    });
}

#[gpui_kit::test]
fn immediate_ack_without_pending_or_queue_stays_ignored(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.handle_backend_event(
            submit_response(
                vtcode_desktop_protocol::method::TURN_SUBMIT,
                serde_json::json!({ "sessionId": "session", "turnId": "stale", "queued": false }),
            ),
            cx,
        );
        assert!(view.turn_lifecycle.active_turn_id.is_none());
        assert!(!view.running);
    });
}

#[gpui_kit::test]
fn queue_status_reconciles_dispatched_and_ignores_foreign_sessions(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".to_string());
        view.running = true;
        for prompt in ["dispatched", "waiting", "in-flight"] {
            view.enqueue_queued_submission(
                queued_draft(prompt),
                super::super::QueuedSubmissionIntent::Queue { batchable: false },
                cx,
            )
            .expect("queue");
        }
        assert!(view.confirm_oldest_queued_submission(None));
        assert!(view.confirm_oldest_queued_submission(None));
        let rows_before = view.transcript.len();

        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "other",
                "queueDepth": 0,
                "previews": [],
                "droppedTotal": 9,
            })),
            cx,
        );
        assert_eq!(view.prompt_queue.queued_submissions.len(), 3, "foreign session ignored");
        assert_eq!(view.prompt_queue.queue_dropped_total, 0);

        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 1,
                "previews": ["waiting"],
                "droppedTotal": 0,
            })),
            cx,
        );
        assert_eq!(view.prompt_queue.queue_depth, 1);
        assert_eq!(view.prompt_queue.queue_previews, vec!["waiting".to_string()]);
        assert_eq!(view.prompt_queue.queue_dropped_total, 0);
        let prompts: Vec<&str> = view
            .prompt_queue
            .queued_submissions
            .iter()
            .map(|entry| entry.prompt.as_str())
            .collect();
        assert_eq!(prompts, vec!["waiting", "in-flight"], "dispatched confirmed entry leaves from the front");
        assert!(!view.prompt_queue.queued_submissions[1].acknowledged, "unconfirmed entry is never truncated");
        assert_eq!(view.transcript.len(), rows_before + 1, "dispatch adds the transcript echo");
        assert!(view.transcript.items().any(|item| item.text == "dispatched"));
        assert!(!view.transcript.items().any(|item| item.text == "waiting"));

        view.handle_backend_event(BackendEvent::TurnQueueStatus(serde_json::json!({"bogus": true})), cx);
        assert_eq!(view.prompt_queue.queue_depth, 1, "malformed status ignored");
    });
}

#[gpui_kit::test]
fn submit_error_drops_oldest_unconfirmed_and_keeps_the_turn(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".to_string());
        view.running = true;
        view.turn_lifecycle.active_turn_id = Some("turn-1".to_string());
        view.enqueue_queued_submission(
            queued_draft("doomed"),
            super::super::QueuedSubmissionIntent::Queue { batchable: false },
            cx,
        )
        .expect("queue first");
        view.enqueue_queued_submission(
            queued_draft("spared"),
            super::super::QueuedSubmissionIntent::Queue { batchable: false },
            cx,
        )
        .expect("queue second");
        assert!(view.confirm_oldest_queued_submission(None));
        let rows_before = view.transcript.len();

        view.handle_backend_event(
            BackendEvent::Response {
                method: vtcode_desktop_protocol::method::TURN_SUBMIT.to_string(),
                result: None,
                error: Some("rejected".to_string()),
            },
            cx,
        );
        let prompts: Vec<&str> = view
            .prompt_queue
            .queued_submissions
            .iter()
            .map(|entry| entry.prompt.as_str())
            .collect();
        assert_eq!(prompts, vec!["doomed"], "only the oldest unconfirmed entry is dropped");
        assert_eq!(view.transcript.len(), rows_before, "rejected draft never enters the transcript");
        assert!(view.running, "running turn is untouched");
        assert_eq!(view.turn_lifecycle.active_turn_id.as_deref(), Some("turn-1"));
        assert!(view.error.is_some());
    });
}

#[gpui_kit::test]
fn remove_button_sends_remove_request_and_drops_the_row(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".to_string());
            view.running = true;
            view.prompt_queue.queued_submissions.push(QueuedSubmission {
                echo_id: "echo-older".into(),
                entry_id: None,
                prompt: "older".into(),
                attachments: Vec::new(),
                acknowledged: true,
                intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
            });
            view.prompt_queue.queued_submissions.push(QueuedSubmission {
                echo_id: "echo-newer".into(),
                entry_id: Some("qe-2".into()),
                prompt: "newer".into(),
                attachments: Vec::new(),
                acknowledged: true,
                intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
            });
            view.push_submission_echo(&SubmissionDraft {
                prompt: "older".into(),
                attachments: Vec::new(),
                echo_id: "echo-older".into(),
                delivery_uncertain: false,
            });
        });
        window.render_frame(cx);
        let view = view.read(cx);
        assert!(view.newest_entry_id_is_bound(), "the snapshot-bound entry addresses itself");
    })
    .unwrap();
    // The bound entry carries a service id, so its removal path exists and is
    // callable; the unbound optimistic one is skipped.
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.remove_queued_submission("echo-newer", cx);
            assert!(
                view.prompt_queue
                    .queued_submissions
                    .iter()
                    .all(|entry| entry.echo_id != "echo-newer"),
                "optimistic row hides"
            );
        });
    })
    .unwrap();
    let BackendCommand::Request { method, params } = requests.try_recv().expect("remove request") else {
        panic!("expected remove request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_QUEUE_REMOVE);
    assert_eq!(params, serde_json::json!({ "sessionId": "session", "entryId": "qe-2" }));
}

#[gpui_kit::test]
fn steer_keeps_the_row_until_the_service_confirms(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            view.running = true;
            view.prompt_queue.queued_submissions.push(QueuedSubmission {
                echo_id: "echo-steer".into(),
                entry_id: Some("qe-1".into()),
                prompt: "ship it".into(),
                attachments: Vec::new(),
                acknowledged: true,
                intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
            });
            cx.notify();
        });
        window.render_frame(cx);
        window.click(super::super::queue::queued_steer_element_id(0, Some("echo-steer")), cx);
        let view = view.read(cx);
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1, "the row waits for confirmation");
        assert!(view.prompt_queue.steer_pending.contains_key("echo-steer"));
        assert!(!view.transcript.items().any(|item| item.text == "ship it"));
    })
    .unwrap();
    let BackendCommand::Request { method, params } = requests.try_recv().expect("steer request") else {
        panic!("expected steer request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_STEER);
    assert_eq!(params, serde_json::json!({ "sessionId": "session", "text": "ship it", "entryId": "qe-1" }));
    // Pin the wire contract: the service parses exactly this DTO, so a key
    // rename here would otherwise pass a literal-only assertion and fail at
    // runtime with "invalid request parameters".
    let decoded: vtcode_desktop_protocol::TurnSteerParams =
        serde_json::from_value(params.clone()).expect("steer params must decode into the protocol DTO");
    assert_eq!(decoded.text, "ship it");
}

#[gpui_kit::test]
fn remove_without_a_bound_entry_id_is_suppressed(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(2);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".to_string());
        view.running = true;
        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: "echo-optimistic".into(),
            entry_id: None,
            prompt: "optimistic".into(),
            attachments: Vec::new(),
            acknowledged: false,
            intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
        });
        view.remove_queued_submission("echo-optimistic", cx);
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1, "unaddressed entry cannot be optimistically removed");
    });
    assert!(requests.try_recv().is_err(), "no remove request without a service id");
}

#[gpui_kit::test]
fn queue_panel_state_tracks_entries_and_depth(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(2);
    view.update(cx, |view, _| {
        assert_eq!(view.queue_panel_state(), QueuePanelState::Hidden);
        view.running = true;
        view.backend = Some(BackendHandle { commands });
        view.session_load.session_request = Some("session/load");
        assert_eq!(view.queue_panel_state(), QueuePanelState::Hidden);
        view.session_load.session_request = None;
        view.submissions.retained_submission = Some(queued_draft("retained"));
        assert_eq!(view.queue_panel_state(), QueuePanelState::Hidden, "running with nothing queued shows nothing");
        view.submissions.retained_submission = None;
        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: "echo-1".to_string(),
            entry_id: None,
            prompt: "queued".to_string(),
            attachments: Vec::new(),
            acknowledged: false,
            intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
        });
        assert_eq!(view.queue_panel_state(), QueuePanelState::Entries);
        view.prompt_queue.queued_submissions.clear();
        view.running = false;
        assert_eq!(view.queue_panel_state(), QueuePanelState::Hidden);
        view.prompt_queue.queue_depth = 2;
        assert_eq!(view.queue_panel_state(), QueuePanelState::Entries, "authoritative depth shows previews");
    });
}

fn bound_queued_entry(prompt: &str) -> QueuedSubmission {
    QueuedSubmission {
        echo_id: format!("echo-{prompt}"),
        entry_id: Some(format!("qe-{prompt}")),
        prompt: prompt.to_string(),
        attachments: Vec::new(),
        acknowledged: true,
        intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
    }
}

#[gpui_kit::test]
fn inline_edit_commits_a_queued_prompt_in_place(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".to_string());
            view.running = true;
            view.prompt_queue.queued_submissions.push(bound_queued_entry("old"));
            view.start_queue_edit("echo-old", window, cx);
            assert_eq!(view.prompt_queue.editing_queue_echo_id.as_deref(), Some("echo-old"));
        });
        window.render_frame(cx);
        view.update(cx, |view, cx| {
            view.prompt_queue
                .queue_edit_input
                .update(cx, |input, cx| input.set_value("revised", window, cx));
        });
        view.update(cx, |view, cx| view.commit_queue_edit(window, cx));
    })
    .unwrap();
    let BackendCommand::Request { method, params } = requests.try_recv().expect("edit request") else {
        panic!("expected queue edit request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_QUEUE_EDIT);
    assert_eq!(params, serde_json::json!({ "sessionId": "session", "entryId": "qe-old", "text": "revised" }));
    let decoded: vtcode_desktop_protocol::TurnQueueEditParams =
        serde_json::from_value(params.clone()).expect("edit params must decode into the protocol DTO");
    assert_eq!(decoded.text, "revised");
    view.update(cx, |view, _| {
        assert_eq!(view.prompt_queue.queued_submissions[0].prompt, "revised", "mirror updates optimistically");
        assert!(view.prompt_queue.editing_queue_echo_id.is_none(), "editor closes after commit");
        assert!(view.prompt_queue.queue_edit_pending.is_some(), "pre-edit text retained for error rollback");
        assert!(requests.try_recv().is_err());
    });
}

#[gpui_kit::test]
fn inline_edit_cancel_leaves_the_prompt_untouched(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".to_string());
            view.running = true;
            view.prompt_queue.queued_submissions.push(bound_queued_entry("old"));
            view.start_queue_edit("echo-old", window, cx);
        });
        window.render_frame(cx);
        view.update(cx, |view, cx| {
            view.prompt_queue
                .queue_edit_input
                .update(cx, |input, cx| input.set_value("discarded", window, cx));
        });
        view.update(cx, |view, cx| view.cancel_queue_edit(window, cx));
    })
    .unwrap();
    view.update(cx, |view, _| {
        assert_eq!(view.prompt_queue.queued_submissions[0].prompt, "old");
        assert!(view.prompt_queue.editing_queue_echo_id.is_none());
        assert!(view.prompt_queue.queue_edit_pending.is_none());
    });
    assert!(requests.try_recv().is_err(), "cancel sends no request");
}

#[gpui_kit::test]
fn inline_edit_is_unavailable_for_unbound_rows(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.prompt_queue.queued_submissions.push(QueuedSubmission {
                echo_id: "echo-optimistic".into(),
                entry_id: None,
                prompt: "new".into(),
                attachments: Vec::new(),
                acknowledged: false,
                intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
            });
            view.start_queue_edit("echo-optimistic", window, cx);
            assert!(view.prompt_queue.editing_queue_echo_id.is_none(), "no wire id means no service address");
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn queue_drops_surface_a_cumulative_error_once_per_increase(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 256,
                "previews": [],
                "droppedTotal": 3,
            })),
            cx,
        );
        let error = view.error.clone().expect("drop error");
        assert!(error.contains('3'), "{error}");
        assert_eq!(view.prompt_queue.queue_dropped_total, 3);
        view.handle_backend_event(
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 255,
                "previews": [],
                "droppedTotal": 3,
            })),
            cx,
        );
        assert_eq!(view.error.as_deref(), Some(error.as_str()), "unchanged total does not re-report");
    });
}

#[gpui_kit::test]
fn batched_submit_marks_queued_but_never_immediate(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".to_string());
            view.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("idle prompt", window, cx));
            view.submit_batched_prompt(window, cx);
        });
    })
    .unwrap();
    let BackendCommand::Request { method, params } = requests.try_recv().unwrap() else {
        panic!("expected turn request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_SUBMIT);
    assert!(params.get("batchable").is_none(), "immediate submits carry no batchable flag");

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.running = true;
            view.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("batched prompt", window, cx));
            view.submit_batched_prompt(window, cx);
            assert_eq!(view.prompt_queue.queued_submissions.len(), 1);
        });
    })
    .unwrap();
    let BackendCommand::Request { params, .. } = requests.try_recv().unwrap() else {
        panic!("expected queued request");
    };
    assert_eq!(params["batchable"], true);
}

#[gpui_kit::test]
fn busy_tab_and_enter_submit_queue_intents_without_a_transcript_echo(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    for (index, (key, prompt, batchable)) in [
        ("tab", "batch from tab", true),
        ("enter", "standalone from enter", false),
        ("cmd-enter", "batch from command enter", true),
    ]
    .into_iter()
    .enumerate()
    {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.backend = Some(BackendHandle { commands: commands.clone() });
                view.selected_session_id = Some("session".into());
                view.running = true;
                view.turn_lifecycle.active_turn_id = Some("turn-live".into());
                view.composer_panel.composer.update(cx, |state, cx| {
                    state.set_value(prompt, window, cx);
                    state.focus(window, cx);
                });
            });
            window.render_frame(cx);
            window.press(key, cx);
            let view = view.read(cx);
            assert_eq!(view.composer_panel.composer.read(cx).value(), "");
            assert_eq!(view.prompt_queue.queued_submissions.len(), index + 1);
            assert_eq!(view.prompt_queue.queued_submissions[index].prompt, prompt);
            assert!(!view.transcript.items().any(|item| item.text == prompt));
        })
        .unwrap();
        let BackendCommand::Request { method, params } = requests.try_recv().unwrap() else {
            panic!("expected turn request");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_SUBMIT);
        assert_eq!(params["batchable"], batchable);
        assert!(requests.try_recv().is_err(), "one request per gesture");
    }
}

#[test]
fn queue_batched_shortcut_registers_with_default_binding() {
    let command = super::super::shortcuts::COMMANDS
        .iter()
        .find(|command| command.id == super::super::shortcuts::CommandId::QueueBatched)
        .expect("queue-batched command");
    assert_eq!(command.label_key, "app.shortcuts.queue_batched_label");
    assert_eq!(command.description_key, "app.shortcuts.queue_batched_description");
    assert_eq!(command.default_binding, "cmd-enter");
}

#[gpui_kit::test]
fn queue_state_clears_on_session_reset_and_service_exit(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: "echo-1".to_string(),
            entry_id: None,
            prompt: "queued".to_string(),
            attachments: Vec::new(),
            acknowledged: true,
            intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
        });
        view.prompt_queue.queue_depth = 1;
        view.prompt_queue.queue_previews = vec!["queued".to_string()];
        view.prompt_queue.queue_dropped_total = 3;
        view.prompt_queue.take_latest_pending = true;
        view.composer_panel.pending_composer_restore = Some("restoring".to_string());
        view.reset_session_state();
        assert!(view.prompt_queue.queued_submissions.is_empty());
        assert_eq!(view.prompt_queue.queue_depth, 0);
        assert!(view.prompt_queue.queue_previews.is_empty());
        assert_eq!(view.prompt_queue.queue_dropped_total, 0);
        assert!(!view.prompt_queue.take_latest_pending);
        assert!(view.composer_panel.pending_composer_restore.is_none());

        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: "echo-2".to_string(),
            entry_id: None,
            prompt: "queued".to_string(),
            attachments: Vec::new(),
            acknowledged: false,
            intent: super::super::QueuedSubmissionIntent::Queue { batchable: false },
        });
        view.prompt_queue.take_latest_pending = true;
        view.handle_backend_event(BackendEvent::Exited { status: None, authentication_required: false }, cx);
        assert!(view.prompt_queue.queued_submissions.is_empty());
        assert!(!view.prompt_queue.take_latest_pending);
    });
}

fn draft_with_image(prompt: &str, path: &str) -> SubmissionDraft {
    let mut draft = queued_draft(prompt);
    draft.attachments = vec![vtcode_desktop_protocol::TurnAttachment { path: path.to_string(), text: String::new() }];
    draft
}

#[gpui_kit::test]
fn immediate_ack_releases_the_consumed_draft_thumbnails(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.submissions.pending_submission = Some(draft_with_image("with image", "shot.png"));
        assert!(
            view.attachment_panel
                .attachment_thumbnails
                .insert("shot.png".to_string(), test_thumbnail_image())
                .is_none(),
            "fixture thumbnail seeded"
        );
        view.handle_backend_event(
            submit_response(
                vtcode_desktop_protocol::method::TURN_SUBMIT,
                serde_json::json!({ "sessionId": "session", "turnId": "turn-1", "queued": false }),
            ),
            cx,
        );
        assert!(view.submissions.pending_submission.is_none());
        assert_eq!(view.turn_lifecycle.active_turn_id.as_deref(), Some("turn-1"));
        assert!(
            view.attachment_panel.attachment_thumbnails.is_empty(),
            "an accepted turn consumes its draft, so its thumbnails must go with it"
        );
    });
}

#[gpui_kit::test]
fn demoted_submit_releases_thumbnails_with_its_attachments(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.selected_session_id = Some("session".to_string());
        view.running = true;
        view.submissions.pending_submission = Some(draft_with_image("gap submit", "shot.png"));
        assert!(
            view.attachment_panel
                .attachment_thumbnails
                .insert("shot.png".to_string(), test_thumbnail_image())
                .is_none(),
            "fixture thumbnail seeded"
        );
        view.handle_backend_event(
            submit_response(
                vtcode_desktop_protocol::method::TURN_SUBMIT,
                serde_json::json!({ "sessionId": "session", "turnId": "", "queued": true, "queueDepth": 1 }),
            ),
            cx,
        );
        assert!(view.submissions.pending_submission.is_none());
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1, "the ack demotes the in-flight submit");
        assert!(
            view.attachment_panel.attachment_thumbnails.is_empty(),
            "queue entries keep no attachments, so demotion must release the thumbnails"
        );
    });
}

#[gpui_kit::test]
fn take_latest_overwrite_releases_the_replaced_draft_thumbnails(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("session".to_string());
            view.submissions.retained_submission = Some(draft_with_image("uncertain", "shot.png"));
            assert!(
                view.attachment_panel
                    .attachment_thumbnails
                    .insert("shot.png".to_string(), test_thumbnail_image())
                    .is_none(),
                "fixture thumbnail seeded"
            );
            view.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("typed during round trip", window, cx));
            view.handle_backend_event(
                submit_response(
                    vtcode_desktop_protocol::method::TURN_QUEUE_TAKE_LATEST,
                    serde_json::json!({ "sessionId": "session", "text": "popped", "queueDepth": 0 }),
                ),
                cx,
            );
            assert_eq!(
                view.submissions.retained_submission.as_ref().map(|draft| draft.prompt.as_str()),
                Some("popped")
            );
            assert!(
                view.attachment_panel.attachment_thumbnails.is_empty(),
                "replacing the retained draft must release the previous draft's thumbnails"
            );
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn paused_queue_resumes_from_the_panel_and_queues_the_next_prompt(cx: &mut TestAppContext) {
    let (_window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.selected_session_id = Some("session".to_string());
        view.running = true;
        view.enqueue_queued_submission(
            queued_draft("preserved"),
            super::super::QueuedSubmissionIntent::Queue { batchable: false },
            cx,
        )
        .expect("queue");
        assert!(view.confirm_oldest_queued_submission(Some("qe-1".into())));
        assert!(!view.queue_is_paused());
        let snapshot = |paused: bool| {
            BackendEvent::TurnQueueStatus(serde_json::json!({
                "sessionId": "session",
                "queueDepth": 1,
                "previews": ["preserved"],
                "entryIds": ["qe-1"],
                "dispatchedEntryIds": [],
                "paused": paused,
            }))
        };
        view.handle_backend_event(snapshot(true), cx);
        view.running = false;
        assert!(view.queue_is_paused());
        view.resume_queue(cx);
        view.handle_backend_event(snapshot(false), cx);
        assert!(!view.queue_is_paused());
    });
    let methods: Vec<_> = std::iter::from_fn(|| requests.try_recv().ok())
        .filter_map(|command| match command {
            BackendCommand::Request { method, .. } => Some(method),
            _ => None,
        })
        .collect();
    assert_eq!(
        methods,
        [
            vtcode_desktop_protocol::method::TURN_SUBMIT,
            vtcode_desktop_protocol::method::TURN_QUEUE_RESUME
        ]
    );
}

#[gpui_kit::test]
fn a_slash_command_runs_past_a_paused_queue(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".to_string());
            view.running = true;
            view.enqueue_queued_submission(
                queued_draft("preserved"),
                super::super::QueuedSubmissionIntent::Queue { batchable: false },
                cx,
            )
            .expect("queue");
            assert!(view.confirm_oldest_queued_submission(Some("qe-1".into())));
            view.prompt_queue.queue_paused = true;
            view.running = false;
            assert!(view.queue_is_paused());

            view.composer_panel
                .composer
                .update(cx, |input, cx| input.set_value("/compact", window, cx));
            view.submit_prompt(window, cx);
            assert_eq!(view.prompt_queue.queued_submissions.len(), 1, "only the preserved prompt waits");
            assert_eq!(
                view.submissions.pending_submission.as_ref().map(|draft| draft.prompt.as_str()),
                Some("/compact")
            );
            assert!(view.queue_is_paused());
        });
    })
    .unwrap();
    let submits = std::iter::from_fn(|| requests.try_recv().ok())
        .filter(|command| {
            matches!(command, BackendCommand::Request { method, .. }
                if *method == vtcode_desktop_protocol::method::TURN_SUBMIT)
        })
        .count();
    assert_eq!(submits, 2);
}
