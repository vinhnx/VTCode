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
    // parity gap); the service drain must still dequeue it alone so the
    // following plain prompt keeps its own FIFO turn instead of merging.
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
    let Some(InlineEvent::Submit(batch)) = input_receiver.recv().await else {
        panic!("drained batch crosses the runtime boundary");
    };
    assert_eq!(batch.text, "/review check the diff", "slash prompt dispatches alone");
    assert_eq!(state.lock().await.queue.len(), 1, "plain prompt waits for the next drain");
    let _ = received.recv().await.expect("thread event");
    let _ = received.recv().await.expect("completed status");
    let _ = received.recv().await.expect("running status");
    let status = received.recv().await.expect("queue status");
    assert_eq!(status.method, protocol::method::TURN_QUEUE_STATUS);
    assert_eq!(status.params["queueDepth"], 1);
    assert_eq!(status.params["previews"], serde_json::json!(["commit"]));
    assert_eq!(status.params["dispatchedEntryIds"], serde_json::json!(&entry_ids[..1]));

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
