use super::*;
use crate::cli::desktop_server::turn_queue::DrainedTurn;
use vtcode_core::core::agent::steering::SteerOutcome;

pub(super) type RuntimeStateFixture = (
    Mutex<ServerState>,
    mpsc::UnboundedReceiver<InlineEvent>,
    tokio::task::JoinHandle<()>,
    oneshot::Sender<Result<(), String>>,
);

pub(super) fn runtime_state(session: &str) -> RuntimeStateFixture {
    let (input, input_receiver) = mpsc::unbounded_channel();
    let (exit_sender, exit) = oneshot::channel();
    let runtime_task = tokio::spawn(std::future::pending::<()>());
    let state = Mutex::new(ServerState {
        session_id: Some(session.into()),
        runtime: Some(RuntimeSession {
            session_id: session.into(),
            input,
            stop: stop_requests::new_stop_handle_slot(),
            exit,
            abort: runtime_task.abort_handle(),
            command_forwarder: std::thread::spawn(|| {}),
        }),
        ..ServerState::default()
    });
    (state, input_receiver, runtime_task, exit_sender)
}

pub(super) fn completed_turn() -> vtcode_core::exec::events::VersionedThreadEvent {
    use vtcode_core::exec::events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};
    VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
        final_response_item_id: None,
        completed_at: None,
        usage: Usage::default(),
        in_progress_exec_sessions: Vec::new(),
    }))
}

#[tokio::test]
async fn busy_desktop_submits_queue_behind_the_running_turn() {
    let (state, mut input_receiver, runtime_task, exit_sender) = runtime_state("session");
    let (notifications, mut received) = mpsc::channel(8);

    let immediate = enqueue_turn(
        &state,
        &notifications,
        "session",
        "first".into(),
        Vec::new(),
        EnqueueMode::Queueable { batchable: false },
    )
    .await
    .expect("idle submit starts a turn");
    assert!(!immediate.queued);
    assert!(!immediate.turn_id.is_empty());
    let Some(InlineEvent::Submit(submission)) = input_receiver.recv().await else {
        panic!("idle prompt crosses the runtime boundary");
    };
    assert_eq!(submission.text, "first");
    assert_eq!(received.recv().await.expect("turn status").method(), protocol::method::TURN_STATUS);

    for (prompt, depth) in [("second", 1), ("third", 2)] {
        let accepted = enqueue_turn(
            &state,
            &notifications,
            "session",
            prompt.into(),
            Vec::new(),
            EnqueueMode::Queueable { batchable: false },
        )
        .await
        .expect("busy submit queues");
        assert!(accepted.queued, "{prompt}");
        assert!(accepted.turn_id.is_empty(), "queued prompt owns no turn yet: {prompt}");
        assert_eq!(accepted.queue_depth, depth, "{prompt}");
        assert_eq!(accepted.dropped, 0, "{prompt}");
        let status = received.recv().await.expect("queue status");
        assert_eq!(status.method(), protocol::method::TURN_QUEUE_STATUS);
        assert_eq!(status.params()["queueDepth"], depth);
    }
    assert!(input_receiver.try_recv().is_err(), "queued prompts wait for the turn to end");
    assert_eq!(state.lock().await.queue.len(), 2);

    let error = enqueue_turn(&state, &notifications, "session", "web".into(), Vec::new(), EnqueueMode::Immediate)
        .await
        .expect_err("immediate mode still rejects a busy session");
    assert!(error.to_string().contains("another turn is already running"));

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn terminal_event_drains_one_entry_per_turn_in_fifo_order() {
    let (state, mut input_receiver, runtime_task, exit_sender) = runtime_state("session");
    let (notifications, mut received) = mpsc::channel(32);
    let finished = Notify::new();

    enqueue_turn(&state, &notifications, "session", "running".into(), Vec::new(), EnqueueMode::Immediate)
        .await
        .expect("idle submit");
    let _ = input_receiver.recv().await;
    let _ = received.recv().await;
    const PROMPTS: [&str; 3] = ["a", "b", "c"];
    let mut entry_ids = Vec::new();
    for (prompt, batchable) in [(PROMPTS[0], true), (PROMPTS[1], true), (PROMPTS[2], false)] {
        let accepted = enqueue_turn(
            &state,
            &notifications,
            "session",
            prompt.into(),
            Vec::new(),
            EnqueueMode::Queueable { batchable },
        )
        .await
        .expect("queue behind the turn");
        entry_ids.push(accepted.entry_id.expect("service-assigned queue identity"));
        let _ = received.recv().await;
    }

    for (index, prompt) in PROMPTS.iter().enumerate() {
        publish_thread_event("session", completed_turn(), &state, &notifications, &finished)
            .await
            .expect("terminal publish drains");
        let Some(InlineEvent::Submit(dispatched)) = input_receiver.recv().await else {
            panic!("drained entry crosses the runtime boundary");
        };
        assert_eq!(dispatched.text, *prompt, "each queued entry dispatches alone in FIFO order");
        assert_eq!(received.recv().await.expect("thread event").method(), protocol::method::THREAD_EVENT);
        let completed = received.recv().await.expect("completed status");
        assert_eq!(completed.params()["status"], "completed");
        let running = received.recv().await.expect("running status");
        assert_eq!(running.params()["status"], "running");
        assert!(!running.params()["turnId"].as_str().unwrap_or_default().is_empty());
        let status = received.recv().await.expect("queue status");
        assert_eq!(status.method(), protocol::method::TURN_QUEUE_STATUS);
        let remaining = &entry_ids[index + 1..];
        assert_eq!(status.params()["queueDepth"], serde_json::json!(remaining.len()));
        assert_eq!(status.params()["previews"], serde_json::json!(&PROMPTS[index + 1..]));
        assert_eq!(status.params()["dispatchedEntryIds"], serde_json::json!(&entry_ids[index..=index]));
        assert_eq!(status.params()["entryIds"], serde_json::json!(remaining));
    }
    assert!(state.lock().await.queue.is_empty());

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn terminal_event_dispatches_queued_entry_when_client_disconnects() {
    let (state, mut input_receiver, runtime_task, exit_sender) = runtime_state("session");
    let (notifications, mut received) = mpsc::channel(8);

    enqueue_turn(&state, &notifications, "session", "running".into(), Vec::new(), EnqueueMode::Immediate)
        .await
        .expect("idle submit");
    let Some(InlineEvent::Submit(_)) = input_receiver.recv().await else {
        panic!("immediate prompt crosses the runtime boundary");
    };
    let _ = received.recv().await.expect("turn status");
    enqueue_turn(
        &state,
        &notifications,
        "session",
        "queued".into(),
        Vec::new(),
        EnqueueMode::Queueable { batchable: false },
    )
    .await
    .expect("busy submit queues");
    let _ = received.recv().await.expect("queue status");

    // Simulate a disconnected client: every notification send now fails.
    // The terminal path used to propagate that failure and drop the popped
    // entry, leaving the prompt displayed but never executed.
    drop(received);
    publish_thread_event("session", completed_turn(), &state, &notifications, &Notify::new())
        .await
        .expect("notification failure must not fail terminal publication");

    let Some(InlineEvent::Submit(batch)) = input_receiver.recv().await else {
        panic!("the queued entry must still cross the runtime boundary");
    };
    assert_eq!(batch.text, "queued");
    assert!(state.lock().await.queue.is_empty(), "the queued entry must leave the queue exactly once");

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn terminal_event_keeps_queued_prompts_during_session_transition() {
    let (state, mut input_receiver, runtime_task, exit_sender) = runtime_state("session");
    {
        let mut state = state.lock().await;
        state.active_turn_id = Some("old-turn".into());
        state.session_transitioning = true;
        state.queue = VecDeque::from([
            QueuedInput::new("first queued".into(), None),
            QueuedInput::new("second queued".into(), None),
        ]);
    }
    let (notifications, _received) = mpsc::channel(4);
    publish_thread_event("session", completed_turn(), &state, &notifications, &Notify::new())
        .await
        .expect("terminal event");
    let mut state = state.lock().await;
    assert!(state.active_turn_id.is_none());
    assert_eq!(state.queue.len(), 2);
    assert!(input_receiver.try_recv().is_err(), "the old runtime must not receive a queued prompt");
    state.session_transitioning = false;
    let drained = state.pop_next_queued_turn().expect("queue resumes after transition");
    assert_eq!(drained.batch.input.text, "first queued");
    assert_eq!(state.queue.front().unwrap().input.text, "second queued");
    drop(state);
    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn installed_runtime_resumes_queue_only_after_readiness_and_transition() {
    use crate::agent::runloop::unified::state::CtrlCState;
    let workspace = hermetic_workspace();
    let (context, _notifications) =
        test_service_context(test_startup_context(workspace.path()), workspace.path().to_path_buf());
    {
        let mut state = context.state.lock().await;
        state.session_transitioning = true;
        state.queue = VecDeque::from([
            QueuedInput::new("first queued".into(), None),
            QueuedInput::new("second queued".into(), None),
        ]);
    }
    let (input, mut input_receiver) = mpsc::unbounded_channel();
    let (exit_sender, exit) = oneshot::channel();
    let runtime_task = tokio::spawn(std::future::pending::<()>());
    let stop = stop_requests::new_stop_handle_slot();
    let (_commands, command_receiver) = mpsc::channel(1);
    let (_events, event_receiver) = protocol::live_event_channel(1);
    install_session_runtime(
        &context,
        RuntimeSession {
            session_id: "session".into(),
            input,
            stop: stop.clone(),
            exit,
            abort: runtime_task.abort_handle(),
            command_forwarder: std::thread::spawn(|| {}),
        },
        command_receiver,
        event_receiver,
    )
    .await;
    tokio::task::yield_now().await;
    assert!(input_receiver.try_recv().is_err(), "startup has not made the runtime ready");
    stop_requests::publish_stop_handles(
        &stop,
        &std::sync::Arc::new(CtrlCState::new()),
        &std::sync::Arc::new(Notify::new()),
    );
    stop_requests::mark_host_turns_ready(&stop);
    tokio::task::yield_now().await;
    assert!(input_receiver.try_recv().is_err(), "the session transition is still active");
    context.state.lock().await.session_transitioning = false;
    context.turn_finished.notify_waiters();
    let event = timeout(Duration::from_secs(1), input_receiver.recv()).await.unwrap();
    assert!(matches!(event, Some(InlineEvent::Submit(input)) if input.text == "first queued"));
    assert_eq!(context.state.lock().await.queue.front().unwrap().input.text, "second queued");
    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn take_latest_request_pops_newest_for_editing() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, mut notifications) = test_service_context(test_startup_context(&workspace), workspace);
    let (input, _input_receiver) = mpsc::unbounded_channel();
    let (exit_sender, exit) = oneshot::channel();
    let runtime_task = tokio::spawn(std::future::pending::<()>());
    {
        let mut state = context.state.lock().await;
        state.initialized = true;
        state.session_id = Some("session".into());
        state.runtime = Some(RuntimeSession {
            session_id: "session".into(),
            input,
            stop: stop_requests::new_stop_handle_slot(),
            exit,
            abort: runtime_task.abort_handle(),
            command_forwarder: std::thread::spawn(|| {}),
        });
    }
    let queueable = EnqueueMode::Queueable { batchable: false };
    enqueue_turn(&context.state, &context.notifications, "session", "running".into(), Vec::new(), queueable)
        .await
        .expect("idle submit");
    for prompt in ["older", "newer"] {
        enqueue_turn(&context.state, &context.notifications, "session", prompt.into(), Vec::new(), queueable)
            .await
            .expect("queue behind the turn");
    }
    for _ in 0..3 {
        notifications.recv().await.expect("drain setup notifications");
    }

    let take_request = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(1),
        method: protocol::method::TURN_QUEUE_TAKE_LATEST.into(),
        params: serde_json::json!({ "sessionId": "session" }),
    };
    for (expected_text, expected_depth) in [(Some("newer"), 1), (Some("older"), 0)] {
        let (result, stop) = dispatch::handle_request_inner(&context, &take_request)
            .await
            .expect("take-latest");
        assert!(!stop);
        let taken: protocol::TurnQueueTakeLatestResult = serde_json::from_value(result).expect("result");
        assert_eq!(taken.text.as_deref(), expected_text);
        assert_eq!(taken.queue_depth, expected_depth);
        let status = notifications.recv().await.expect("queue status on pop");
        assert_eq!(status.method(), protocol::method::TURN_QUEUE_STATUS);
        assert_eq!(status.params()["queueDepth"], expected_depth);
    }
    let (result, _) = dispatch::handle_request_inner(&context, &take_request)
        .await
        .expect("empty take-latest");
    let taken: protocol::TurnQueueTakeLatestResult = serde_json::from_value(result).expect("result");
    assert_eq!(taken.text, None);
    assert_eq!(taken.queue_depth, 0);
    assert!(notifications.try_recv().is_err(), "empty pop publishes no status");

    let foreign = Request {
        params: serde_json::json!({ "sessionId": "other" }),
        ..take_request
    };
    assert!(dispatch::handle_request_inner(&context, &foreign).await.is_err(), "wrong session rejected");

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn remove_request_deletes_one_queued_message_by_entry_id() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, mut notifications) = test_service_context(test_startup_context(&workspace), workspace);
    let (input, _input_receiver) = mpsc::unbounded_channel();
    let (exit_sender, exit) = oneshot::channel();
    let runtime_task = tokio::spawn(std::future::pending::<()>());
    {
        let mut state = context.state.lock().await;
        state.initialized = true;
        state.session_id = Some("session".into());
        state.runtime = Some(RuntimeSession {
            session_id: "session".into(),
            input,
            stop: stop_requests::new_stop_handle_slot(),
            exit,
            abort: runtime_task.abort_handle(),
            command_forwarder: std::thread::spawn(|| {}),
        });
    }
    let queueable = EnqueueMode::Queueable { batchable: false };
    enqueue_turn(&context.state, &context.notifications, "session", "running".into(), Vec::new(), queueable)
        .await
        .expect("idle submit");
    for prompt in ["older", "middle", "newer"] {
        enqueue_turn(&context.state, &context.notifications, "session", prompt.into(), Vec::new(), queueable)
            .await
            .expect("queue behind the turn");
    }
    // Turn status from the immediate submit plus one queue status per queued entry.
    for _ in 0..4 {
        notifications.recv().await.expect("drain setup notifications");
    }
    let entry_ids: Vec<String> = {
        let state = context.state.lock().await;
        state.queue.iter().map(|entry| entry.entry_id()).collect()
    };
    assert_eq!(entry_ids.len(), 3, "every queue entry carries a service-minted id");

    // Removing the middle entry keeps FIFO order for the rest.
    let remove = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(1),
        method: protocol::method::TURN_QUEUE_REMOVE.into(),
        params: serde_json::json!({ "sessionId": "session", "entryId": entry_ids[1] }),
    };
    let (result, stop) = dispatch::handle_request_inner(&context, &remove).await.expect("remove");
    assert!(!stop);
    let removed: protocol::TurnQueueRemoveResult = serde_json::from_value(result).expect("result");
    assert!(removed.removed);
    assert_eq!(removed.queue_depth, 2);
    let status = notifications.recv().await.expect("queue status on remove");
    assert_eq!(status.method(), protocol::method::TURN_QUEUE_STATUS);
    assert_eq!(status.params()["queueDepth"], 2);
    let previews: Vec<String> = status.params()["previews"]
        .as_array()
        .expect("previews")
        .iter()
        .map(|value| value.as_str().expect("string preview").to_string())
        .collect();
    assert_eq!(previews, vec!["older".to_string(), "newer".to_string()], "removal preserves FIFO order");
    // The remove mutates through a fresh id lookup, so the remaining ids match
    // the published snapshot one-to-one.
    let published_ids: Vec<String> = status.params()["entryIds"]
        .as_array()
        .expect("entry ids")
        .iter()
        .map(|value| value.as_str().expect("string entry id").to_string())
        .collect();
    assert_eq!(published_ids, vec![entry_ids[0].clone(), entry_ids[2].clone()]);

    // Clearing takes everything except a prompt that waits for its steer.
    context.state.lock().await.queued_steer_entry_id = Some(entry_ids[0].clone());
    let clear = Request {
        method: protocol::method::TURN_QUEUE_CLEAR.into(),
        params: serde_json::json!({ "sessionId": "session" }),
        ..remove
    };
    let (result, _) = dispatch::handle_request_inner(&context, &clear).await.expect("clear");
    let cleared: protocol::TurnQueueStatus = serde_json::from_value(result).expect("status");
    assert_eq!(cleared.discarded_entry_ids, vec![entry_ids[2].clone()]);
    assert_eq!(cleared.entry_ids, vec![entry_ids[0].clone()]);
    let status = notifications.recv().await.expect("queue status on clear");
    assert_eq!(status.params()["queueDepth"], 1);
    let foreign = Request {
        params: serde_json::json!({ "sessionId": "other" }),
        ..clear
    };
    assert!(dispatch::handle_request_inner(&context, &foreign).await.is_err(), "wrong session rejected");

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn remove_request_with_a_stale_id_reports_not_removed_without_an_error() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, mut notifications) = test_service_context(test_startup_context(&workspace), workspace);
    let (input, _input_receiver) = mpsc::unbounded_channel();
    let (exit_sender, exit) = oneshot::channel();
    let runtime_task = tokio::spawn(std::future::pending::<()>());
    {
        let mut state = context.state.lock().await;
        state.initialized = true;
        state.session_id = Some("session".into());
        state.runtime = Some(RuntimeSession {
            session_id: "session".into(),
            input,
            stop: stop_requests::new_stop_handle_slot(),
            exit,
            abort: runtime_task.abort_handle(),
            command_forwarder: std::thread::spawn(|| {}),
        });
    }
    let queueable = EnqueueMode::Queueable { batchable: false };
    enqueue_turn(&context.state, &context.notifications, "session", "running".into(), Vec::new(), queueable)
        .await
        .expect("idle submit");
    enqueue_turn(&context.state, &context.notifications, "session", "queued".into(), Vec::new(), queueable)
        .await
        .expect("queue behind the turn");
    for _ in 0..2 {
        notifications.recv().await.expect("drain setup notifications");
    }

    let remove = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(1),
        method: protocol::method::TURN_QUEUE_REMOVE.into(),
        params: serde_json::json!({ "sessionId": "session", "entryId": "qe-gone" }),
    };
    let (result, stop) = dispatch::handle_request_inner(&context, &remove).await.expect("stale remove");
    assert!(!stop);
    let removed: protocol::TurnQueueRemoveResult = serde_json::from_value(result).expect("result");
    assert!(!removed.removed, "stale id reports a clean miss");
    assert_eq!(removed.queue_depth, 1, "the live entry stays queued");
    assert!(notifications.try_recv().is_err(), "a miss publishes no status");

    // Foreign session ids still fail closed.
    let foreign = Request {
        params: serde_json::json!({ "sessionId": "other", "entryId": "qe-gone" }),
        ..remove
    };
    assert!(dispatch::handle_request_inner(&context, &foreign).await.is_err(), "wrong session rejected");

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn soft_cap_drops_oldest_and_counts_the_gap() {
    let (state, _input_receiver, runtime_task, exit_sender) = runtime_state("session");
    let (notifications, _received) = mpsc::channel(512);
    enqueue_turn(&state, &notifications, "session", "running".into(), Vec::new(), EnqueueMode::Immediate)
        .await
        .expect("idle submit");

    let queueable = EnqueueMode::Queueable { batchable: false };
    let mut last = None;
    for index in 0..258 {
        last = Some(
            enqueue_turn(&state, &notifications, "session", format!("msg-{index}"), Vec::new(), queueable)
                .await
                .expect("queue accepts under and over the cap"),
        );
    }
    let last = last.expect("acceptance");
    assert_eq!(last.queue_depth, 256);
    assert_eq!(last.dropped, 1, "258th prompt displaces exactly one oldest message");
    let state = state.lock().await;
    assert_eq!(state.queue.len(), 256);
    assert_eq!(state.queue_dropped_total, 2);
    assert_eq!(state.queue.front().expect("oldest kept").input.text, "msg-2", "oldest is dropped first");
    assert_eq!(state.queue.back().expect("newest kept").input.text, "msg-257", "newest is always kept");

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn dead_runtime_keeps_queued_prompts_instead_of_dispatching() {
    let (state, input_receiver, runtime_task, exit_sender) = runtime_state("session");
    let (notifications, mut received) = mpsc::channel(8);
    let finished = Notify::new();
    enqueue_turn(&state, &notifications, "session", "running".into(), Vec::new(), EnqueueMode::Immediate)
        .await
        .expect("idle submit");
    enqueue_turn(
        &state,
        &notifications,
        "session",
        "waiting".into(),
        Vec::new(),
        EnqueueMode::Queueable { batchable: false },
    )
    .await
    .expect("queue behind the turn");
    drop(input_receiver);
    let _ = received.recv().await;
    let _ = received.recv().await;

    publish_thread_event("session", completed_turn(), &state, &notifications, &finished)
        .await
        .expect("terminal publish with dead runtime");
    let state = state.lock().await;
    assert!(state.active_turn_id.is_none());
    assert_eq!(state.queue.len(), 1, "undispatchable entry stays queued");
    assert_eq!(state.queue.front().expect("kept prompt").input.text, "waiting");
    assert_eq!(received.recv().await.expect("thread event").method(), protocol::method::THREAD_EVENT);
    let completed = received.recv().await.expect("completed status");
    assert_eq!(completed.params()["status"], "completed");
    assert!(received.try_recv().is_err(), "no phantom running turn is published");

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn failed_drain_dispatch_restores_the_entry_at_the_front() {
    let (input, input_receiver) = mpsc::unbounded_channel::<InlineEvent>();
    drop(input_receiver);
    let (notifications, mut received) = mpsc::channel(4);
    let state = Mutex::new(ServerState {
        session_id: Some("session".into()),
        active_turn_id: Some("turn".into()),
        queue: VecDeque::from([QueuedInput::new("rest".into(), None)]),
        ..ServerState::default()
    });
    let batch = QueuedInput::new("drained".into(), None);

    dispatch_drained_turn(
        &state,
        &notifications,
        &Notify::new(),
        "session",
        DrainedTurn { turn_id: "turn".into(), batch, input },
    )
    .await
    .expect_err("closed runtime fails delivery");
    let state = state.lock().await;
    assert!(state.active_turn_id.is_none());
    assert_eq!(state.queue.len(), 2);
    assert_eq!(state.queue.front().expect("restored entry").input.text, "drained");
    assert_eq!(state.queue.back().expect("untouched rest").input.text, "rest");
    let status = received.try_recv().expect("queue status resync");
    assert_eq!(status.method(), protocol::method::TURN_QUEUE_STATUS);
    assert_eq!(status.params()["queueDepth"], 2);
}

#[tokio::test]
async fn failed_drain_dispatch_restores_without_touching_a_newer_turn() {
    let (input, input_receiver) = mpsc::unbounded_channel::<InlineEvent>();
    drop(input_receiver);
    let (notifications, mut received) = mpsc::channel(4);
    let state = Mutex::new(ServerState {
        session_id: Some("session".into()),
        active_turn_id: Some("newer-turn".into()),
        ..ServerState::default()
    });
    let batch = QueuedInput::new("drained".into(), None);

    dispatch_drained_turn(
        &state,
        &notifications,
        &Notify::new(),
        "session",
        DrainedTurn { turn_id: "stale-turn".into(), batch, input },
    )
    .await
    .expect_err("closed runtime fails delivery");
    let state = state.lock().await;
    assert_eq!(state.active_turn_id.as_deref(), Some("newer-turn"), "newer turn slot is untouched");
    assert_eq!(state.queue.len(), 1);
    assert_eq!(state.queue.front().expect("restored entry").input.text, "drained");
    let status = received.try_recv().expect("queue status resync");
    assert_eq!(status.params()["queueDepth"], 1);
}

#[tokio::test]
async fn stale_open_runtime_cannot_receive_a_drained_prompt() {
    let (state, mut current_input, runtime_task, exit_sender) = runtime_state("session");
    let (old_input, mut old_receiver) = mpsc::unbounded_channel();
    let (notifications, _received) = mpsc::channel(8);
    let finished = Notify::new();
    state.lock().await.active_turn_id = Some("old-turn".into());
    dispatch_drained_turn(
        &state,
        &notifications,
        &finished,
        "session",
        DrainedTurn {
            turn_id: "old-turn".into(),
            batch: QueuedInput::new("preserved prompt".into(), None),
            input: old_input,
        },
    )
    .await
    .expect_err("an open but replaced runtime is stale");
    assert!(old_receiver.try_recv().is_err());
    let drained = state.lock().await.pop_next_queued_turn().expect("prompt is restored");
    dispatch_drained_turn(&state, &notifications, &finished, "session", drained)
        .await
        .expect("current runtime receives the restored prompt");
    assert!(matches!(current_input.recv().await, Some(InlineEvent::Submit(input)) if input.text == "preserved prompt"));
    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn session_teardown_clears_ephemeral_queue_state() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, _notifications) = test_service_context(test_startup_context(&workspace), workspace);
    let (input, _input_receiver) = mpsc::unbounded_channel();
    let (exit_sender, exit) = oneshot::channel();
    let runtime_task = tokio::spawn(std::future::pending::<()>());
    {
        let mut state = context.state.lock().await;
        state.session_id = Some("session".into());
        state.runtime = Some(RuntimeSession {
            session_id: "session".into(),
            input,
            stop: stop_requests::new_stop_handle_slot(),
            exit,
            abort: runtime_task.abort_handle(),
            command_forwarder: std::thread::spawn(|| {}),
        });
        state.queue = VecDeque::from([QueuedInput::new("stale".into(), None)]);
        state.queue_dropped_total = 7;
    }
    shutdown_current_session(&context, false).await.expect("teardown");
    let state = context.state.lock().await;
    assert!(state.queue.is_empty());
    assert_eq!(state.queue_dropped_total, 0);

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn steer_request_injects_into_the_live_turn_and_drops_only_the_addressed_row() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, mut notifications) = test_service_context(test_startup_context(&workspace), workspace);
    let (input, _input_receiver) = mpsc::unbounded_channel();
    let (exit_sender, exit) = oneshot::channel();
    let runtime_task = tokio::spawn(std::future::pending::<()>());
    let (steer_tx, mut steer_rx) = mpsc::unbounded_channel();
    {
        let mut state = context.state.lock().await;
        state.initialized = true;
        state.session_id = Some("session".into());
        state.runtime = Some(RuntimeSession {
            session_id: "session".into(),
            input,
            stop: stop_requests::new_stop_handle_slot(),
            exit,
            abort: runtime_task.abort_handle(),
            command_forwarder: std::thread::spawn(|| {}),
        });
    }
    let queueable = EnqueueMode::Queueable { batchable: false };
    enqueue_turn(&context.state, &context.notifications, "session", "running".into(), Vec::new(), queueable)
        .await
        .expect("idle submit");
    for prompt in ["older", "newer"] {
        enqueue_turn(&context.state, &context.notifications, "session", prompt.into(), Vec::new(), queueable)
            .await
            .expect("queue behind the turn");
    }
    for _ in 0..3 {
        notifications.recv().await.expect("drain setup notifications");
    }
    let entry_ids: Vec<String> = {
        let state = context.state.lock().await;
        state.queue.iter().map(|entry| entry.entry_id()).collect()
    };
    // The turn becomes active after the queue was built, as in real usage.
    {
        let mut state = context.state.lock().await;
        state.active_turn_id = Some("turn-1".into());
        let stop = &state.runtime.as_ref().expect("runtime").stop;
        stop_requests::publish_steering_sender(stop, &steer_tx);
    }

    let steer = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(1),
        method: protocol::method::TURN_STEER.into(),
        params: serde_json::json!({ "sessionId": "session", "text": "older", "entryId": entry_ids[0] }),
    };
    let (result, stop) = dispatch::handle_request_inner(&context, &steer).await.expect("steer");
    assert!(!stop);
    let steered: protocol::TurnSteerResult = serde_json::from_value(result).expect("steer result");
    assert!(steered.steered);
    assert!(steered.pending, "the handoff waits for the runtime acknowledgment");
    assert!(!steered.receipt_id.is_empty());
    // The addressed row is still owned by the client while delivery is pending.
    assert_eq!(steered.queue_depth, 2);
    let message = steer_rx.try_recv().expect("steering message");
    let vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(steer) = message else {
        panic!("expected a follow-up steer");
    };
    assert_eq!(steer.text, "older", "the queued prompt must reach the live turn verbatim");
    // The runtime admits the steer. Only now may the addressed row be removed.
    steer.resolve(SteerOutcome::Accepted { intent_id: "intent-older".into() });

    // The terminal result must precede the snapshot: the client drops the
    // addressed row on the result before the snapshot's depth reconciliation,
    // otherwise a non-oldest steered row makes it truncate a different row.
    let first = notifications.recv().await.expect("steer result on ack");
    assert_eq!(first.method(), protocol::method::TURN_STEER_RESULT);
    assert_eq!(first.params()["receiptId"], steered.receipt_id);
    assert_eq!(first.params()["accepted"], true);
    assert_eq!(first.params()["intentId"], "intent-older");
    let second = notifications.recv().await.expect("queue status on steer");
    assert_eq!(second.method(), protocol::method::TURN_QUEUE_STATUS);
    assert_eq!(second.params()["queueDepth"], 1);
    let remaining: Vec<String> = {
        let state = context.state.lock().await;
        state.queue.iter().map(|entry| entry.entry_id()).collect()
    };
    assert_eq!(remaining, vec![entry_ids[1].clone()], "only the addressed row is removed");
    assert!(notifications.try_recv().is_err(), "one status plus one result per successful steer");

    for (entry_id, text) in [(&entry_ids[0], "older"), (&entry_ids[1], "stale text")] {
        let request = Request {
            jsonrpc: "2.0".into(),
            id: RequestId::Number(2),
            method: protocol::method::TURN_STEER.into(),
            params: serde_json::json!({ "sessionId": "session", "text": text, "entryId": entry_id }),
        };
        let (result, _) = dispatch::handle_request_inner(&context, &request).await.expect("steer request");
        let result: protocol::TurnSteerResult = serde_json::from_value(result).expect("steer result");
        assert!(!result.steered);
        assert_eq!(result.queue_depth, 1);
        assert!(steer_rx.try_recv().is_err(), "stale requests must not inject input");
    }

    {
        let mut state = context.state.lock().await;
        state
            .queue
            .front_mut()
            .expect("remaining entry")
            .input
            .attachments
            .push(ContentPart::Text { text: "attachment content".into() });
    }
    let request = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(3),
        method: protocol::method::TURN_STEER.into(),
        params: serde_json::json!({ "sessionId": "session", "text": "newer", "entryId": entry_ids[1] }),
    };
    let (result, _) = dispatch::handle_request_inner(&context, &request).await.expect("steer request");
    let result: protocol::TurnSteerResult = serde_json::from_value(result).expect("steer result");
    assert!(!result.steered);
    assert_eq!(result.queue_depth, 1);
    assert!(steer_rx.try_recv().is_err(), "attachments must not be silently dropped");
    let state = context.state.lock().await;
    let queued = state.queue.front().expect("attachment remains queued");
    assert_eq!(queued.entry_id(), entry_ids[1]);
    assert_eq!(queued.input.attachments.len(), 1);
    drop(state);

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn steer_request_without_a_live_turn_keeps_the_row_queued() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, _notifications) = test_service_context(test_startup_context(&workspace), workspace);
    let (input, _input_receiver) = mpsc::unbounded_channel();
    let (exit_sender, exit) = oneshot::channel();
    let runtime_task = tokio::spawn(std::future::pending::<()>());
    {
        let mut state = context.state.lock().await;
        state.initialized = true;
        state.session_id = Some("session".into());
        state.runtime = Some(RuntimeSession {
            session_id: "session".into(),
            input,
            stop: stop_requests::new_stop_handle_slot(),
            exit,
            abort: runtime_task.abort_handle(),
            command_forwarder: std::thread::spawn(|| {}),
        });
    }
    let queueable = EnqueueMode::Queueable { batchable: false };
    enqueue_turn(&context.state, &context.notifications, "session", "running".into(), Vec::new(), queueable)
        .await
        .expect("idle submit");
    enqueue_turn(&context.state, &context.notifications, "session", "waiting".into(), Vec::new(), queueable)
        .await
        .expect("queue behind the turn");
    let entry_id: String = {
        let state = context.state.lock().await;
        state.queue.front().expect("queued entry").entry_id()
    };

    // No active turn id and no steering channel: the request must stay inert.
    let steer = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(1),
        method: protocol::method::TURN_STEER.into(),
        params: serde_json::json!({ "sessionId": "session", "text": "change of plan", "entryId": entry_id }),
    };
    let (result, stop) = dispatch::handle_request_inner(&context, &steer).await.expect("steer");
    assert!(!stop);
    let steered: protocol::TurnSteerResult = serde_json::from_value(result).expect("steer result");
    assert!(!steered.steered);
    assert_eq!(steered.queue_depth, 1);
    let state = context.state.lock().await;
    assert_eq!(state.queue.len(), 1, "the prompt stays queued for an ordinary submit");
    assert_eq!(state.queue.front().expect("queued entry").entry_id(), entry_id);
    drop(state);

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn edit_request_replaces_one_queued_prompt_in_place() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, mut notifications) = test_service_context(test_startup_context(&workspace), workspace);
    let (input, _input_receiver) = mpsc::unbounded_channel();
    let (exit_sender, exit) = oneshot::channel();
    let runtime_task = tokio::spawn(std::future::pending::<()>());
    {
        let mut state = context.state.lock().await;
        state.initialized = true;
        state.session_id = Some("session".into());
        state.runtime = Some(RuntimeSession {
            session_id: "session".into(),
            input,
            stop: stop_requests::new_stop_handle_slot(),
            exit,
            abort: runtime_task.abort_handle(),
            command_forwarder: std::thread::spawn(|| {}),
        });
    }
    let queueable = EnqueueMode::Queueable { batchable: false };
    enqueue_turn(&context.state, &context.notifications, "session", "running".into(), Vec::new(), queueable)
        .await
        .expect("idle submit");
    for prompt in ["oldest", "newest"] {
        enqueue_turn(&context.state, &context.notifications, "session", prompt.into(), Vec::new(), queueable)
            .await
            .expect("queue behind the turn");
    }
    for _ in 0..3 {
        notifications.recv().await.expect("drain setup notifications");
    }
    let entry_ids: Vec<String> = {
        let state = context.state.lock().await;
        state.queue.iter().map(|entry| entry.entry_id()).collect()
    };

    let edit = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(1),
        method: protocol::method::TURN_QUEUE_EDIT.into(),
        params: serde_json::json!({
            "sessionId": "session",
            "entryId": entry_ids[0],
            "text": "revised oldest",
        }),
    };
    let (result, stop) = dispatch::handle_request_inner(&context, &edit).await.expect("edit");
    assert!(!stop);
    let edited: protocol::TurnQueueEditResult = serde_json::from_value(result).expect("edit result");
    assert!(edited.edited);
    assert_eq!(edited.queue_depth, 2);
    let status = notifications.recv().await.expect("queue status on edit");
    assert_eq!(status.method(), protocol::method::TURN_QUEUE_STATUS);
    assert_eq!(status.params()["previews"][0], serde_json::json!("revised oldest"));
    assert_eq!(status.params()["previews"][1], serde_json::json!("newest"));
    let published_ids: Vec<String> = status.params()["entryIds"]
        .as_array()
        .expect("entry ids")
        .iter()
        .map(|value| value.as_str().expect("string").to_string())
        .collect();
    assert_eq!(published_ids, entry_ids, "editing keeps FIFO positions and wire ids");
    let texts: Vec<String> = {
        let state = context.state.lock().await;
        state.queue.iter().map(|entry| entry.input.text.clone()).collect()
    };
    assert_eq!(texts, vec!["revised oldest", "newest"]);

    // A stale id fails softly without publishing another status.
    let stale = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(2),
        method: protocol::method::TURN_QUEUE_EDIT.into(),
        params: serde_json::json!({ "sessionId": "session", "entryId": "qe-stale", "text": "ignored" }),
    };
    let (result, _) = dispatch::handle_request_inner(&context, &stale).await.expect("stale edit");
    let stale_result: protocol::TurnQueueEditResult = serde_json::from_value(result).expect("stale result");
    assert!(!stale_result.edited);
    assert!(notifications.try_recv().is_err(), "a rejected edit publishes no status");

    drop(exit_sender);
    runtime_task.abort();
}
