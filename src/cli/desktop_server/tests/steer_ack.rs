use super::*;
use vtcode_core::core::agent::steering::SteerOutcome;

#[tokio::test]
async fn steer_rejection_keeps_the_addressed_row_available_for_dispatch() {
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
    enqueue_turn(&context.state, &context.notifications, "session", "waiting".into(), Vec::new(), queueable)
        .await
        .expect("queue behind turn");
    for _ in 0..2 {
        notifications.recv().await.expect("drain setup notifications");
    }
    let entry_id = {
        let mut state = context.state.lock().await;
        state.active_turn_id = Some("turn-1".into());
        let stop = &state.runtime.as_ref().expect("runtime").stop;
        stop_requests::publish_steering_sender(stop, &steer_tx);
        state.queue.front().expect("queued entry").entry_id()
    };

    let steer = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(1),
        method: protocol::method::TURN_STEER.into(),
        params: serde_json::json!({ "sessionId": "session", "text": "waiting", "entryId": entry_id }),
    };
    let (result, _) = dispatch::handle_request_inner(&context, &steer).await.expect("steer");
    let steered: protocol::TurnSteerResult = serde_json::from_value(result).expect("steer result");
    assert!(steered.steered && steered.pending);
    let message = steer_rx.try_recv().expect("steering message");
    let vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(steer_msg) = message else {
        panic!("expected follow-up steer");
    };
    steer_msg.reject(vtcode_core::core::agent::steering::SteerRejection::QueueFull);

    let first = notifications.recv().await.expect("steer result notification");
    assert_eq!(first.method(), protocol::method::TURN_STEER_RESULT);
    let outcome: protocol::TurnSteerResultNotification =
        serde_json::from_value(first.params()).expect("steer result DTO");
    assert!(!outcome.accepted);
    assert_eq!(outcome.reason, Some(protocol::TurnSteerRejection::QueueFull));
    assert_eq!(outcome.receipt_id, steered.receipt_id);
    let state = context.state.lock().await;
    assert_eq!(state.queue.len(), 1, "a rejected steer leaves the row for normal dispatch");
    assert_eq!(state.queue.front().expect("queued entry").entry_id(), entry_id);
    drop(state);

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn entryless_accepted_steer_removes_the_matching_queued_row() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, mut notifications) = test_service_context(test_startup_context(&workspace), workspace);
    let (input, mut input_receiver) = mpsc::unbounded_channel();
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
    let Some(InlineEvent::Submit(_)) = input_receiver.recv().await else {
        panic!("the idle prompt crosses the runtime boundary");
    };
    enqueue_turn(&context.state, &context.notifications, "session", "promote me".into(), Vec::new(), queueable)
        .await
        .expect("busy submit queues");
    for _ in 0..2 {
        notifications.recv().await.expect("drain setup notifications");
    }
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
        params: serde_json::json!({ "sessionId": "session", "text": "promote me" }),
    };
    let (result, _) = dispatch::handle_request_inner(&context, &steer).await.expect("steer");
    let steered: protocol::TurnSteerResult = serde_json::from_value(result).expect("steer result");
    assert!(steered.steered && steered.pending);
    let message = steer_rx.recv().await.expect("steering message");
    let vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(steer_msg) = message else {
        panic!("expected follow-up steer");
    };
    steer_msg.resolve(SteerOutcome::Accepted { intent_id: "intent".into() });

    let notification = timeout(Duration::from_secs(1), notifications.recv())
        .await
        .expect("steer result")
        .expect("notification");
    assert_eq!(notification.method(), protocol::method::TURN_STEER_RESULT);
    let outcome: protocol::TurnSteerResultNotification =
        serde_json::from_value(notification.params()).expect("steer result DTO");
    assert!(outcome.accepted);
    {
        let state = context.state.lock().await;
        assert!(
            state.queue.is_empty(),
            "the accepted steer must consume its queued row, not leave it for a second turn"
        );
    }

    use vtcode_core::exec::events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};
    let completed = VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
        final_response_item_id: None,
        completed_at: None,
        usage: Usage::default(),
        in_progress_exec_sessions: Vec::new(),
    }));
    publish_thread_event("session", completed, &context.state, &context.notifications, &context.turn_finished)
        .await
        .expect("terminal publish");
    assert!(
        input_receiver.try_recv().is_err(),
        "no queued turn must dispatch — the prompt already ran as the steered follow-up"
    );

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn steer_admitted_after_lease_expiry_still_consumes_its_queued_row() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, mut notifications) = test_service_context(test_startup_context(&workspace), workspace);
    let (input, mut input_receiver) = mpsc::unbounded_channel();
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
    let Some(InlineEvent::Submit(_)) = input_receiver.recv().await else {
        panic!("the idle prompt crosses the runtime boundary");
    };
    enqueue_turn(&context.state, &context.notifications, "session", "slow steer".into(), Vec::new(), queueable)
        .await
        .expect("busy submit queues");
    for _ in 0..2 {
        notifications.recv().await.expect("drain setup notifications");
    }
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
        params: serde_json::json!({ "sessionId": "session", "text": "slow steer" }),
    };
    let (result, _) = dispatch::handle_request_inner(&context, &steer).await.expect("steer");
    let steered: protocol::TurnSteerResult = serde_json::from_value(result).expect("steer result");
    assert!(steered.steered && steered.pending);
    let message = steer_rx.recv().await.expect("steering message");
    let vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(steer_msg) = message else {
        panic!("expected follow-up steer");
    };

    // The lease expires while the tool is still running.
    let notification = timeout(Duration::from_secs(1), notifications.recv())
        .await
        .expect("lease result")
        .expect("notification");
    assert_eq!(notification.method(), protocol::method::TURN_STEER_RESULT);
    assert!(
        !serde_json::from_value::<protocol::TurnSteerResultNotification>(notification.params())
            .expect("dto")
            .accepted
    );
    assert!(context.state.lock().await.queued_steer_entry_id.is_none());

    // A slow tool finally reaches its steering boundary and admits the steer.
    // Saturate the advisory notification queue first: this terminal removal is
    // the client's only proof that the row ran, so it must wait for capacity
    // rather than use the droppable request-path publisher.
    let mut queued_fillers = 0;
    while context
        .notifications
        .try_send(OutboundNotification::Value(protocol::Notification {
            jsonrpc: "2.0".into(),
            method: "test.fill".into(),
            params: Value::Null,
        }))
        .is_ok()
    {
        queued_fillers += 1;
    }
    assert!(queued_fillers > 0, "the notification channel must start with free capacity");
    steer_msg.resolve(SteerOutcome::Accepted { intent_id: "late-intent".into() });
    let removal = timeout(Duration::from_secs(1), async {
        loop {
            let notification = notifications.recv().await.expect("notification");
            if notification.method() == protocol::method::TURN_QUEUE_STATUS {
                break notification;
            }
        }
    })
    .await
    .expect("late removal snapshot");
    assert_eq!(removal.method(), protocol::method::TURN_QUEUE_STATUS);
    assert!(
        removal.params()["dispatchedEntryIds"]
            .as_array()
            .is_some_and(|ids| !ids.is_empty())
    );
    assert_eq!(context.state.lock().await.queue.len(), 0);

    use vtcode_core::exec::events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};
    let completed = VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
        final_response_item_id: None,
        completed_at: None,
        usage: Usage::default(),
        in_progress_exec_sessions: Vec::new(),
    }));
    publish_thread_event("session", completed, &context.state, &context.notifications, &context.turn_finished)
        .await
        .expect("terminal publish");
    assert!(input_receiver.try_recv().is_err(), "a late-admitted steer must not also run as a queued turn");

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn steer_receipt_timeout_releases_the_queue_handoff() {
    let directory = tempfile::tempdir().expect("workspace");
    let workspace = directory.path().to_path_buf();
    let (context, mut notifications) = test_service_context(test_startup_context(&workspace), workspace);
    let (input, mut input_receiver) = mpsc::unbounded_channel();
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
    let Some(InlineEvent::Submit(_)) = input_receiver.recv().await else {
        panic!("the idle prompt crosses the runtime boundary");
    };
    enqueue_turn(&context.state, &context.notifications, "session", "waiting".into(), Vec::new(), queueable)
        .await
        .expect("queue behind turn");
    for _ in 0..2 {
        notifications.recv().await.expect("drain setup notifications");
    }
    let entry_id = {
        let mut state = context.state.lock().await;
        state.active_turn_id = Some("turn-1".into());
        let stop = &state.runtime.as_ref().expect("runtime").stop;
        stop_requests::publish_steering_sender(stop, &steer_tx);
        state.queue.front().expect("queued entry").entry_id()
    };

    let steer = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(1),
        method: protocol::method::TURN_STEER.into(),
        params: serde_json::json!({ "sessionId": "session", "text": "waiting", "entryId": entry_id }),
    };
    let (result, _) = dispatch::handle_request_inner(&context, &steer).await.expect("steer");
    let steered: protocol::TurnSteerResult = serde_json::from_value(result).expect("steer result");
    assert!(steered.steered && steered.pending);
    let message = steer_rx.recv().await.expect("steering message");
    let vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(_steer) = message else {
        panic!("expected follow-up steer");
    };
    // Intentionally hold the receipt sender unresolved: a hung tool never
    // reaches a steering boundary, so the service must time out on its own.

    let notification = timeout(Duration::from_secs(1), notifications.recv())
        .await
        .expect("steer result must arrive within the bounded lease")
        .expect("notification");
    assert_eq!(notification.method(), protocol::method::TURN_STEER_RESULT);
    let outcome: protocol::TurnSteerResultNotification =
        serde_json::from_value(notification.params()).expect("steer result DTO");
    assert!(!outcome.accepted);
    assert_eq!(outcome.reason, Some(protocol::TurnSteerRejection::Superseded));

    {
        let state = context.state.lock().await;
        assert!(state.queued_steer_entry_id.is_none(), "the timed-out steer must release the FIFO handoff");
        assert_eq!(state.queue.len(), 1, "the unresolved row must stay queued");
    }

    // The queue is no longer blocked: a terminal event dispatches the row.
    use vtcode_core::exec::events::{ThreadEvent, TurnCompletedEvent, Usage, VersionedThreadEvent};
    let completed = VersionedThreadEvent::new(ThreadEvent::TurnCompleted(TurnCompletedEvent {
        final_response_item_id: None,
        completed_at: None,
        usage: Usage::default(),
        in_progress_exec_sessions: Vec::new(),
    }));
    publish_thread_event("session", completed, &context.state, &context.notifications, &context.turn_finished)
        .await
        .expect("terminal publish");
    let Some(InlineEvent::Submit(batch)) = input_receiver.recv().await else {
        panic!("queued batch must dispatch after the steer lease expires");
    };
    assert_eq!(batch.text, "waiting");

    drop(exit_sender);
    runtime_task.abort();
}

#[tokio::test]
async fn steer_ack_after_turn_replacement_keeps_the_row_queued() {
    steer_receipt_after_turn_changes(true).await;
}

#[tokio::test]
async fn steer_acceptance_after_terminal_prevents_duplicate_dispatch() {
    steer_receipt_after_turn_changes(false).await;
}

async fn steer_receipt_after_turn_changes(replaced: bool) {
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
    enqueue_turn(&context.state, &context.notifications, "session", "waiting".into(), Vec::new(), queueable)
        .await
        .expect("queue behind turn");
    for _ in 0..2 {
        notifications.recv().await.expect("drain setup notifications");
    }
    let entry_id = {
        let mut state = context.state.lock().await;
        state.active_turn_id = Some("turn-1".into());
        let stop = &state.runtime.as_ref().expect("runtime").stop;
        stop_requests::publish_steering_sender(stop, &steer_tx);
        state.queue.front().expect("queued entry").entry_id()
    };

    let steer = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(1),
        method: protocol::method::TURN_STEER.into(),
        params: serde_json::json!({ "sessionId": "session", "text": "waiting", "entryId": entry_id }),
    };
    let (result, _) = dispatch::handle_request_inner(&context, &steer).await.expect("steer");
    let steered: protocol::TurnSteerResult = serde_json::from_value(result).expect("steer result");
    let message = steer_rx.try_recv().expect("steering message");
    let vtcode_core::core::agent::steering::SteeringMessage::FollowUpInput(steer_msg) = message else {
        panic!("expected follow-up steer");
    };

    {
        let mut state = context.state.lock().await;
        assert_eq!(state.take_active_turn("session").as_deref(), Some("turn-1"));
        assert!(state.pop_next_queued_turn().is_none(), "receipt owns the queue handoff");
        if replaced {
            state.active_turn_id = Some("turn-2".into());
        }
    }
    steer_msg.resolve(SteerOutcome::Accepted { intent_id: "stale-intent".into() });

    let notification = notifications.recv().await.expect("steer result notification");
    assert_eq!(notification.method(), protocol::method::TURN_STEER_RESULT);
    let outcome: protocol::TurnSteerResultNotification =
        serde_json::from_value(notification.params()).expect("steer result DTO");
    assert_eq!(outcome.accepted, !replaced);
    assert_eq!(outcome.reason, replaced.then_some(protocol::TurnSteerRejection::Superseded));
    assert_eq!(steered.receipt_id, outcome.receipt_id);
    let state = context.state.lock().await;
    assert!(state.queued_steer_entry_id.is_none());
    assert_eq!(state.queue.len(), usize::from(replaced));
    if replaced {
        assert_eq!(state.queue.front().expect("queued entry").entry_id(), entry_id);
    } else {
        assert!(state.active_turn_id.is_none(), "accepted text never starts a second turn");
    }
    drop(state);

    drop(exit_sender);
    runtime_task.abort();
}
