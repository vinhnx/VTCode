//! Layout and actions of the queued-prompt row on the composer.

use super::super::{QueuePanelState, QueuedSubmission, QueuedSubmissionIntent};
use super::*;
use vtcode_exec_events::goal::GoalState;

fn queue_two_prompts(view: &mut DesktopView) {
    view.selected_session_id = Some("session".into());
    for (echo_id, entry_id, prompt) in [("echo-1", "qe-1", "First prompt"), ("echo-2", "qe-2", "Second prompt")] {
        view.prompt_queue.queued_submissions.push(QueuedSubmission {
            echo_id: echo_id.into(),
            entry_id: Some(entry_id.into()),
            prompt: prompt.into(),
            attachments: Vec::new(),
            acknowledged: true,
            intent: QueuedSubmissionIntent::Queue { batchable: false },
        });
    }
    view.prompt_queue.queue_depth = 2;
}

/// The goal and the queue read as one stack: same edges, icon column, and
/// action column, directly on the composer.
#[gpui_kit::test]
fn the_queue_stacks_with_the_goal(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            queue_two_prompts(view);
            view.set_goal_snapshot(Some(goal_bar::snapshot("Ship it", GoalState::Active)));
        });
        window.render_frame(cx);
        let goal = window.find("goal-bar").bounds();
        let queue = window.find("queued-messages").bounds();
        let composer = window.find("composer-focus-region").bounds();
        assert!(goal.bottom() <= queue.top() && queue.bottom() <= composer.top());
        assert_eq!((goal.left(), goal.right()), (queue.left(), queue.right()));
        let label = window.find("goal-state-label").bounds();
        let title = window.find("queued-messages-title").bounds();
        assert_eq!(label.left(), title.left(), "the labels share a column");
        assert_eq!(window.find("goal-expand").bounds().right(), window.find("queued-collapse").bounds().right());
        assert_eq!(label.size.height, title.size.height);
    })
    .unwrap();
}

/// An entry is one line whatever its prompt holds, its order number sits under
/// the header's icon, and its text starts where the count does.
#[gpui_kit::test]
fn a_long_prompt_stays_on_one_line_under_the_count(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| queue_two_prompts(view));
        window.render_frame(cx);
        let short = window.find("queued-messages").bounds();
        view.update(cx, |view, cx| {
            view.prompt_queue.queued_submissions[0].prompt = "A long line of the prompt\n".repeat(40);
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("queued-messages").bounds(), short);
        let title = window.find("queued-messages-title").bounds();
        let row = super::super::queue::queued_prompt_element_id(0, Some("echo-1"));
        assert_eq!(window.find(row).bounds().left(), title.left());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_collapsed_queue_names_the_next_prompt(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| queue_two_prompts(view));
        window.render_frame(cx);
        let open = window.find("queued-messages").bounds().size.height;
        window.click("queued-collapse", cx);
        window.render_frame(cx);
        let folded = window.find("queued-messages").bounds().size.height;
        assert!(folded < open, "{folded:?} vs {open:?}");
        assert!(window.find("queued-messages-next").bounds().size.height > px(0.));
        window.click("queued-collapse", cx);
        window.render_frame(cx);
        assert_eq!(window.find("queued-messages").bounds().size.height, open);
    })
    .unwrap();
}

#[gpui_kit::test]
fn clearing_the_queue_waits_for_the_service_answer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, mut requests) = tokio::sync::mpsc::channel(8);
    let mut sent = move || {
        let BackendCommand::Request { method, params } = requests.try_recv().expect("request") else {
            panic!("expected a request");
        };
        (method, params)
    };
    let respond = |result: Option<serde_json::Value>, error: Option<String>| BackendEvent::Response {
        method: vtcode_desktop_protocol::method::TURN_QUEUE_CLEAR.into(),
        result,
        error,
    };
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            queue_two_prompts(view);
            view.backend = Some(BackendHandle { commands });
            view.running = true;
        });
        window.render_frame(cx);
        window.click("queued-clear", cx);
        let (method, params) = sent();
        assert_eq!(method, vtcode_desktop_protocol::method::TURN_QUEUE_CLEAR);
        assert_eq!(params["sessionId"], "session");

        view.update(cx, |view, cx| {
            // A service without the method gets one request per row, newest first.
            view.handle_backend_event(respond(None, Some("unknown desktop method".into())), cx);
            for entry_id in ["qe-2", "qe-1"] {
                let (method, params) = sent();
                assert_eq!(method, vtcode_desktop_protocol::method::TURN_QUEUE_REMOVE);
                assert_eq!(params["entryId"], entry_id);
            }
            assert!(view.error.is_none());

            view.handle_backend_event(
                respond(
                    Some(serde_json::json!({
                        "sessionId": "session", "queueDepth": 0, "previews": [], "entryIds": [],
                        "queuedForSecs": [], "droppedTotal": 0, "dispatchedEntryIds": [],
                        "discardedEntryIds": ["qe-1", "qe-2"],
                    })),
                    None,
                ),
                cx,
            );
            assert_eq!(view.queue_panel_state(), QueuePanelState::Hidden);
        });
    })
    .unwrap();
}
