//! Regressions for queued-turn liveness and steer/stop recovery of a hung turn.

use super::*;
use crate::desktop::view::SubmissionDraft;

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
fn busy_submit_steers_first_and_keeps_the_fifo_row(cx: &mut TestAppContext) {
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
        assert!(view.enqueue_queued_submission(draft, false, cx).is_ok());
        assert_eq!(view.prompt_queue.queued_submissions.len(), 1, "the FIFO row survives until the steer result");
        assert!(view.prompt_queue.steer_pending.contains_key("echo-new"));
    });
    let BackendCommand::Request { method, .. } = requests.try_recv().expect("submission request") else {
        panic!("expected a backend request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_SUBMIT);
    let BackendCommand::Request { method, params } = requests.try_recv().expect("optimistic steer request") else {
        panic!("expected a backend request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_STEER);
    assert_eq!(params["text"], "new instruction");
    assert!(params.get("entryId").is_none(), "a fresh draft steers without a queue entry id");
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
