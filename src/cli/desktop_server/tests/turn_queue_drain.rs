//! FIFO drain regressions for the desktop service queue, split from
//! `turn_queue` for the test-file line budget. Fixtures stay single-sourced
//! in `turn_queue`.

use super::turn_queue::{completed_turn, runtime_state};
use super::*;

#[tokio::test]
async fn terminal_event_drains_slash_prompt_alone_in_fifo_order() {
    let (state, mut input_receiver, runtime_task, exit_sender) = runtime_state("session");
    let (notifications, mut received) = mpsc::channel(16);
    let finished = Notify::new();

    enqueue_turn(&state, &notifications, "session", "running".into(), Vec::new(), EnqueueMode::Immediate)
        .await
        .expect("idle submit");
    let _ = input_receiver.recv().await;
    let _ = received.recv().await;
    // A stale desktop client can mark a slash prompt batchable (Tab/Cmd+Enter
    // legacy field); the shared drain ignores the marker and dequeues every
    // prompt alone in FIFO order.
    let mut entry_ids = Vec::new();
    for prompt in ["/review check the diff", "commit"] {
        let accepted = enqueue_turn(
            &state,
            &notifications,
            "session",
            prompt.into(),
            Vec::new(),
            EnqueueMode::Queueable { batchable: true },
        )
        .await
        .expect("queue behind the turn");
        entry_ids.push(accepted.entry_id.expect("service-assigned queue identity"));
        let _ = received.recv().await;
    }

    publish_thread_event("session", completed_turn(), &state, &notifications, &finished)
        .await
        .expect("terminal publish drains");
    let Some(InlineEvent::Submit(dispatched)) = input_receiver.recv().await else {
        panic!("drained entry crosses the runtime boundary");
    };
    assert_eq!(dispatched.text, "/review check the diff", "slash prompt dispatches alone");
    assert_eq!(state.lock().await.queue.len(), 1, "plain prompt waits for the next drain");
    let _ = received.recv().await.expect("thread event");
    let _ = received.recv().await.expect("completed status");
    let _ = received.recv().await.expect("running status");
    let status = received.recv().await.expect("queue status");
    assert_eq!(status.method(), protocol::method::TURN_QUEUE_STATUS);
    assert_eq!(status.params()["queueDepth"], 1);
    assert_eq!(status.params()["previews"], serde_json::json!(["commit"]));
    assert_eq!(status.params()["dispatchedEntryIds"], serde_json::json!(&entry_ids[..1]));

    publish_thread_event("session", completed_turn(), &state, &notifications, &finished)
        .await
        .expect("second terminal publish drains");
    let Some(InlineEvent::Submit(solo)) = input_receiver.recv().await else {
        panic!("plain prompt dispatches on its own turn");
    };
    assert_eq!(solo.text, "commit");
    assert!(state.lock().await.queue.is_empty());

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn a_blocked_turn_reports_one_stop_and_never_ends_the_queued_turn() {
    use vtcode_core::exec::events::{ThreadEvent, TurnBlockedEvent, TurnFailedEvent, VersionedThreadEvent};

    let (state, mut input_receiver, runtime_task, exit_sender) = runtime_state("session");
    let (notifications, mut received) = mpsc::channel(16);
    let finished = Notify::new();
    let blocked_turn =
        enqueue_turn(&state, &notifications, "session", "running".into(), Vec::new(), EnqueueMode::Immediate)
            .await
            .expect("idle submit")
            .turn_id;
    enqueue_turn(
        &state,
        &notifications,
        "session",
        "next".into(),
        Vec::new(),
        EnqueueMode::Queueable { batchable: false },
    )
    .await
    .expect("queue behind the turn");

    // The run loop ends a blocked turn with this pair.
    let failed = ThreadEvent::TurnFailed(TurnFailedEvent {
        completed_at: None,
        message: "Checks are pending".into(),
        usage: None,
    });
    let blocked = ThreadEvent::TurnBlocked(Box::new(TurnBlockedEvent {
        completed_at: None,
        message: "Checks are pending".into(),
        last_tool: None,
        blocked_streak: 0,
        blocked_total: 0,
        consecutive_cap: 0,
        total_cap: 0,
        recovery_active: false,
        usage: None,
    }));
    publish_thread_event("session", VersionedThreadEvent::new(failed), &state, &notifications, &finished)
        .await
        .expect("failure drains the queue");
    let queued_turn = state.lock().await.active_turn_id.clone().expect("queued prompt runs");
    assert_ne!(queued_turn, blocked_turn);
    publish_thread_event("session", VersionedThreadEvent::new(blocked), &state, &notifications, &finished)
        .await
        .expect("reason publishes");

    assert_eq!(state.lock().await.active_turn_id.as_deref(), Some(queued_turn.as_str()));
    let mut stops = Vec::new();
    while let Ok(notification) = received.try_recv() {
        let params = notification.params();
        if notification.method() == protocol::method::THREAD_EVENT {
            stops.push(params["turnId"].as_str().unwrap_or_default().to_owned());
        }
        if notification.method() == protocol::method::TURN_STATUS && params["turnId"] == queued_turn.as_str() {
            assert_eq!(params["status"], "running");
        }
    }
    assert_eq!(stops, [blocked_turn.as_str(), blocked_turn.as_str()]);

    drop(input_receiver.recv().await);
    drop(exit_sender);
    runtime_task.abort();
}
