use super::super::dispatch::signal_runloop_stop_with_timeout;
use super::*;
use crate::agent::runloop::unified::state::CtrlCState;
use std::sync::Arc;

/// An active desktop session ("session"/"turn-1") whose runloop stop handles
/// the test controls directly.
struct StopHarness {
    context: ServiceContext,
    input: mpsc::UnboundedReceiver<InlineEvent>,
    notifications: mpsc::Receiver<OutboundNotification>,
    ctrl_c: Arc<CtrlCState>,
    notify: Arc<Notify>,
    stop: StopHandleSlot,
    exit_sender: Option<oneshot::Sender<std::result::Result<(), String>>>,
    _runtime_task: tokio::task::JoinHandle<()>,
}

impl StopHarness {
    async fn new() -> Self {
        // The harness path is stored, never resolved: these tests never touch
        // the filesystem, so no tempdir guard is needed.
        let workspace = std::env::temp_dir().join("vtcode-stop-signal-test");
        let startup = test_startup_context(&workspace);
        let (context, notifications) = test_service_context(startup, workspace);
        let (input_sender, input) = mpsc::unbounded_channel();
        let (exit_sender, exit) = oneshot::channel();
        let runtime_task = tokio::spawn(std::future::pending::<()>());
        let stop = stop_requests::new_stop_handle_slot();
        {
            let mut state = context.state.lock().await;
            state.initialized = true;
            state.session_id = Some("session".into());
            state.active_turn_id = Some("turn-1".into());
            state.runtime = Some(RuntimeSession {
                session_id: "session".into(),
                input: input_sender,
                stop: stop.clone(),
                exit,
                abort: runtime_task.abort_handle(),
                command_forwarder: std::thread::spawn(|| {}),
            });
        }
        Self {
            context,
            input,
            notifications,
            ctrl_c: Arc::new(CtrlCState::new()),
            notify: Arc::new(Notify::new()),
            stop,
            exit_sender: Some(exit_sender),
            _runtime_task: runtime_task,
        }
    }

    fn publish(&self) {
        stop_requests::publish_stop_handles(&self.stop, &self.ctrl_c, &self.notify);
        stop_requests::mark_host_turns_ready(&self.stop);
    }

    fn cancel_request(&self, session_id: &str, turn_id: &str) -> Request {
        Request {
            jsonrpc: "2.0".into(),
            id: RequestId::Number(1),
            method: protocol::method::TURN_CANCEL.into(),
            params: json!({ "sessionId": session_id, "turnId": turn_id }),
        }
    }

    fn cancel_and_clear_request(&self, session_id: &str, turn_id: &str) -> Request {
        Request {
            jsonrpc: "2.0".into(),
            id: RequestId::Number(2),
            method: protocol::method::TURN_CANCEL.into(),
            params: json!({ "sessionId": session_id, "turnId": turn_id, "clearQueue": true }),
        }
    }

    fn force_cancel_request(&self, session_id: &str, turn_id: &str) -> Request {
        Request {
            jsonrpc: "2.0".into(),
            id: RequestId::Number(3),
            method: protocol::method::TURN_CANCEL.into(),
            params: json!({ "sessionId": session_id, "turnId": turn_id, "force": true }),
        }
    }

    fn queue_depths(&mut self) -> Vec<usize> {
        let mut depths = Vec::new();
        while let Ok(notification) = self.notifications.try_recv() {
            if notification.method() == protocol::method::TURN_QUEUE_STATUS
                && let Some(depth) = notification.params().get("queueDepth").and_then(Value::as_u64)
            {
                depths.push(depth as usize);
            }
        }
        depths
    }
}

async fn wait_for_cancel(ctrl_c: &Arc<CtrlCState>) {
    timeout(Duration::from_secs(5), async {
        while !ctrl_c.is_cancel_requested() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("stop signal observed");
}

#[test]
#[serial_test::serial]
fn host_runloop_cancels_startup_turn_and_accepts_the_next_turn() {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()
                .expect("test runtime")
                .block_on(async {
                    let _store = IsolatedSessionStore::new();
                    let workspace = hermetic_workspace();
                    let (context, mut notifications) =
                        test_service_context(test_startup_context(workspace.path()), workspace.path().to_path_buf());
                    context.state.lock().await.initialized = true;
                    start_session(&context, "host-cancel-test".into(), None)
                        .await
                        .expect("start real host runloop");
                    for prompt in ["first startup prompt", "second prompt"] {
                        let accepted = enqueue_turn(
                            &context.state,
                            &context.notifications,
                            "host-cancel-test",
                            prompt.into(),
                            Vec::new(),
                            EnqueueMode::Queueable { batchable: false },
                        )
                        .await
                        .expect("turn accepted");
                        let request = Request {
                            jsonrpc: "2.0".into(),
                            id: RequestId::Number(1),
                            method: protocol::method::TURN_CANCEL.into(),
                            params: json!({ "sessionId": "host-cancel-test", "turnId": accepted.turn_id }),
                        };
                        handle_request(&context, &request).await.expect("stop accepted");
                        timeout(Duration::from_secs(30), async {
                            let mut saw_terminal_event = false;
                            loop {
                                let notification = notifications.recv().await.expect("service remains connected");
                                if notification.method() == protocol::method::THREAD_EVENT {
                                    let event: ThreadEventNotification =
                                        serde_json::from_value(notification.params().clone()).expect("thread event");
                                    if event.turn_id.as_deref() == Some(accepted.turn_id.as_str())
                                        && matches!(
                                            event.event.event(),
                                            vtcode_core::exec::events::ThreadEvent::TurnFailed(_)
                                        )
                                    {
                                        saw_terminal_event = true;
                                    }
                                }
                                if notification.method() == protocol::method::TURN_STATUS
                                    && notification.params()["turnId"] == accepted.turn_id
                                    && notification.params()["status"] == "failed"
                                {
                                    assert!(saw_terminal_event, "the runloop emitted the terminal ThreadEvent");
                                    break;
                                }
                            }
                        })
                        .await
                        .expect("cancelled turn emits a terminal outcome");
                        assert!(context.state.lock().await.active_turn_id.is_none());
                    }
                    shutdown_current_session(&context, false).await.expect("shutdown");
                });
        })
        .expect("spawn test thread")
        .join()
        .expect("host runloop test");
}

#[tokio::test]
async fn turn_cancel_fires_stop_signal_and_queues_cancel_event() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let request = harness.cancel_request("session", "turn-1");
    let (result, shutdown) = timeout(Duration::from_secs(5), handle_request(&harness.context, &request))
        .await
        .expect("cancel must not hang")
        .expect("cancel accepted");
    assert!(!shutdown);
    assert_eq!(result["cancelRequested"], true);
    assert!(harness.ctrl_c.is_cancel_requested(), "the stop button must reach the running turn out-of-band");
    assert!(
        matches!(harness.input.recv().await, Some(InlineEvent::Cancel)),
        "the queued event still dismisses overlay waits"
    );
    assert_eq!(harness.context.state.lock().await.cancel_requested_turn.as_deref(), Some("turn-1"));
}

#[tokio::test]
async fn turn_cancel_pauses_an_active_goal_and_stops_its_timer() {
    let harness = StopHarness::new().await;
    harness.publish();
    let workspace = tempfile::tempdir().unwrap();
    let session_dir = workspace.path().join("session-goal");
    let tracker = Arc::new(Mutex::new(vtcode_memory::GoalTracker::new(session_dir.clone())));
    tracker
        .lock()
        .await
        .create_goal("goal-1".into(), "Ship it".into(), None, 0, "2026-01-01T00:00:00Z".into());
    use std::sync::atomic::Ordering;

    let mut stats = crate::agent::runloop::unified::state::SessionStats::default();
    let token_total = stats.share_goal_token_total();
    token_total.store(137, Ordering::Relaxed);
    stop_requests::publish_goal_handles(
        &harness.stop,
        stop_requests::HostGoalHandles {
            tracker: tracker.clone(),
            token_total,
            emitter: None,
        },
    );
    std::thread::sleep(Duration::from_millis(20));
    let active_elapsed = tracker.lock().await.elapsed_ms();
    assert!(active_elapsed > 0, "the goal must be accruing time before the stop");

    let request = harness.cancel_request("session", "turn-1");
    let started = Instant::now();
    let (result, _) = timeout(Duration::from_secs(5), handle_request(&harness.context, &request))
        .await
        .expect("cancel must not hang")
        .expect("cancel accepted");
    assert_eq!(result["cancelRequested"], true);
    assert!(started.elapsed() < Duration::from_secs(1), "goal persistence must not delay the cancel ack");

    let frozen = {
        let guard = tracker.lock().await;
        assert_eq!(guard.status(), Some(vtcode_memory::GoalStatus::UserPaused));
        assert_eq!(guard.pause_message(), Some("Turn stopped; resume to continue."));
        assert_eq!(guard.active_activation_id(), None);
        assert_eq!(guard.tokens_used(), 137, "usage already produced by the stopped turn must be charged");
        let frozen = guard.elapsed_ms();
        assert!(frozen >= active_elapsed);
        frozen
    };
    let persisted = std::fs::read_to_string(session_dir.join("goal/goal.json")).unwrap();
    assert!(persisted.contains("\"status\":\"user_paused\""), "the pause must be durable: {persisted}");
    assert!(persisted.contains("\"detail\":\"turn_stopped\""), "the reason must be durable: {persisted}");
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(tracker.lock().await.elapsed_ms(), frozen, "the timer must freeze on stop");
}

#[tokio::test]
async fn turn_cancel_waits_for_late_stop_handles() {
    let mut harness = StopHarness::new().await;
    let stop = harness.stop.clone();
    let ctrl_c = harness.ctrl_c.clone();
    let notify = harness.notify.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        stop_requests::publish_stop_handles(&stop, &ctrl_c, &notify);
        stop_requests::mark_host_turns_ready(&stop);
    });
    let request = harness.cancel_request("session", "turn-1");
    // The ack no longer blocks on the publish wait; the signal follows
    // from the detached waiter once the runloop publishes.
    let started = Instant::now();
    let (result, _) = timeout(Duration::from_secs(10), handle_request(&harness.context, &request))
        .await
        .expect("cancel must not hang")
        .expect("cancel accepted");
    assert!(started.elapsed() < Duration::from_secs(1), "the ack stays fast while handles publish late");
    assert_eq!(result["cancelRequested"], true);
    wait_for_cancel(&harness.ctrl_c).await;
    assert!(harness.ctrl_c.is_cancel_requested(), "a cancel during runloop startup must still stop the turn");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
}

#[tokio::test]
async fn startup_cancel_waits_past_old_deadline_until_turns_are_ready() {
    let mut harness = StopHarness::new().await;
    stop_requests::publish_stop_handles(&harness.stop, &harness.ctrl_c, &harness.notify);
    let request = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &request).await.expect("cancel accepted");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    tokio::time::sleep(Duration::from_millis(2100)).await;
    assert!(!harness.ctrl_c.is_cancel_requested(), "startup must not enter the pause state");
    stop_requests::mark_host_turns_ready(&harness.stop);
    wait_for_cancel(&harness.ctrl_c).await;
    assert!(harness.ctrl_c.is_cancel_requested(), "the accepted stop survives slow startup");
}

#[tokio::test]
async fn late_stop_handles_do_not_cancel_a_replacement_turn() {
    let mut harness = StopHarness::new().await;
    let request = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &request).await.expect("cancel accepted");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    {
        let mut state = harness.context.state.lock().await;
        state.active_turn_id = Some("turn-2".into());
        state.cancel_requested_turn = None;
    }
    harness.publish();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!harness.ctrl_c.is_cancel_requested(), "the old stop must not reach the replacement turn");
}

#[tokio::test]
async fn turn_cancel_without_handles_still_queues_cancel_event() {
    let mut harness = StopHarness::new().await;
    // The runloop never publishes: the request falls back to the queued
    // event after a bounded wait instead of hanging or failing.
    let request = harness.cancel_request("session", "turn-1");
    let started = Instant::now();
    let (result, _) = timeout(Duration::from_secs(10), handle_request(&harness.context, &request))
        .await
        .expect("cancel must stay bounded without handles")
        .expect("cancel accepted");
    assert!(started.elapsed() < Duration::from_secs(1), "the ack never waits out the publish bound");
    assert_eq!(result["cancelRequested"], true);
    assert!(!harness.ctrl_c.is_cancel_requested());
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
}

#[tokio::test]
async fn turn_cancel_on_dead_runtime_bails_without_waiting() {
    let mut harness = StopHarness::new().await;
    // Never published, and the closed channel proves the runtime is gone.
    harness.input.close();
    let request = harness.cancel_request("session", "turn-1");
    let started = Instant::now();
    handle_request(&harness.context, &request)
        .await
        .expect_err("dead runtime bails");
    assert!(started.elapsed() < Duration::from_secs(2), "a dead runtime must skip the publish wait");
    assert!(harness.context.state.lock().await.cancel_requested_turn.is_none());
}

#[tokio::test]
async fn stop_signal_helper_returns_quickly_without_handles() {
    let harness = StopHarness::new().await;
    let started = Instant::now();
    signal_runloop_stop_with_timeout(&harness.stop, Duration::from_millis(20)).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!stop_requests::fire_stop_signal(&harness.stop));
}

#[tokio::test]
async fn duplicate_turn_cancel_sends_nothing_more() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let request = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &request).await.expect("first cancel accepted");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    let (result, _) = handle_request(&harness.context, &request)
        .await
        .expect("duplicate cancel accepted");
    assert_eq!(result["cancelRequested"], true);
    assert!(harness.input.try_recv().is_err(), "a duplicate cancel must not re-queue");
}

#[tokio::test]
async fn duplicate_turn_cancel_refires_stop_signal() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let request = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &request).await.expect("first cancel accepted");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    // The runloop observed the first stop but the turn is still active; a
    // repeated press must re-assert the signal instead of wedging silently.
    harness.ctrl_c.mark_cancel_handled();
    assert!(!harness.ctrl_c.is_cancel_requested());
    let (result, _) = handle_request(&harness.context, &request)
        .await
        .expect("duplicate cancel accepted");
    assert_eq!(result["cancelRequested"], true);
    assert!(harness.input.try_recv().is_err(), "a duplicate cancel must not re-queue");
    assert!(
        harness.ctrl_c.is_cancel_requested(),
        "a repeated stop must re-assert the stop signal while the turn is active"
    );
}

#[tokio::test]
async fn forced_repeat_cancel_escalates_without_waiting_for_grace() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let accepted = enqueue_turn(
        &harness.context.state,
        &harness.context.notifications,
        "session",
        "queued prompt".into(),
        Vec::new(),
        EnqueueMode::Queueable { batchable: false },
    )
    .await
    .expect("queued submit accepted");
    assert!(accepted.queued);
    let request = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &request).await.expect("first cancel accepted");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    // The cooperative watchdog sleeps its 5s grace: nothing more arrives
    // promptly after a plain cancel.
    assert!(
        timeout(Duration::from_millis(100), harness.input.recv()).await.is_err(),
        "a plain cancel waits out the grace period"
    );
    // A forced repeat skips the grace period and starts the endgame now:
    // foreground execution is force-stopped and the stop is re-asserted.
    // The escalation task is dropped with the test runtime before its
    // turn-wait elapses, so no teardown or restart runs here.
    let force = harness.force_cancel_request("session", "turn-1");
    let (result, _) = handle_request(&harness.context, &force).await.expect("forced repeat accepted");
    assert_eq!(result["cancelRequested"], true);
    assert!(
        matches!(
            timeout(Duration::from_secs(5), harness.input.recv()).await,
            Ok(Some(InlineEvent::ForceCancelPtySession))
        ),
        "forced escalation force-stops foreground execution immediately"
    );
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    // Force is orthogonal to the queue: only an explicit clear discards.
    {
        let state = harness.context.state.lock().await;
        assert_eq!(state.queue.len(), 1, "a forced stop keeps the queue");
        assert!(state.queue_is_paused(), "the pause from the first press survives the repeat");
    }
    assert_eq!(harness.queue_depths(), [1, 1], "only the first press publishes the paused snapshot");
}

#[tokio::test]
async fn turn_cancel_refires_stop_signal_after_latch_reset() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let request = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &request).await.expect("cancel accepted");
    assert!(harness.ctrl_c.is_cancel_requested(), "first signal fires synchronously");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    // Simulate the runloop resetting its latch while processing the Submit:
    // the first signal is lost, and the delayed re-fire must re-assert it
    // while the same turn is still active.
    harness.ctrl_c.reset();
    assert!(!harness.ctrl_c.is_cancel_requested());
    wait_for_cancel(&harness.ctrl_c).await;
    assert!(harness.input.try_recv().is_err(), "the re-fire sends no duplicate event");
}

/// The runloop can consume the stop (cancelling the turn) before the pump
/// releases the turn slot. The system-initiated re-fire must not resurrect
/// that consumed stop, or the next submitted turn is cancelled on arrival.
#[tokio::test]
async fn cancel_refire_skips_stop_the_runloop_already_consumed() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let request = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &request).await.expect("cancel accepted");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    // Turn observed and consumed the stop; the slot is still active.
    harness.ctrl_c.mark_cancel_handled();
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(harness.ctrl_c.is_cancel_handled(), "the consumed stop must stay handled");
    assert!(!harness.ctrl_c.is_cancel_requested(), "the re-fire must not re-latch a consumed stop");
}

#[tokio::test]
async fn cancel_refire_skips_released_turn() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let request = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &request).await.expect("cancel accepted");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    // The turn ends before the re-fire delay elapses: terminal cleanup
    // releases the slot, so the late task must stay quiet.
    {
        let mut state = harness.context.state.lock().await;
        state.active_turn_id = None;
        state.cancel_requested_turn = None;
    }
    harness.ctrl_c.reset();
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(!harness.ctrl_c.is_cancel_requested(), "no re-fire after the turn is released");
    assert!(harness.input.try_recv().is_err());
}

#[tokio::test]
async fn cancel_refire_skips_replaced_turn() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let request = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &request).await.expect("cancel accepted");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    // A drained batch takes the slot before the re-fire lands: the late
    // task targets turn-1 and must not stop turn-2.
    {
        let mut state = harness.context.state.lock().await;
        state.active_turn_id = Some("turn-2".into());
        state.cancel_requested_turn = None;
    }
    harness.ctrl_c.reset();
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(!harness.ctrl_c.is_cancel_requested(), "no re-fire into a newer turn");
    assert!(harness.input.try_recv().is_err());
}

#[tokio::test]
async fn flagged_cancel_discards_queued_turns_and_reports_empty_queue() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    for prompt in ["queued one", "queued two"] {
        let accepted = enqueue_turn(
            &harness.context.state,
            &harness.context.notifications,
            "session",
            prompt.into(),
            Vec::new(),
            EnqueueMode::Queueable { batchable: false },
        )
        .await
        .expect("queued submit accepted");
        assert!(accepted.queued);
    }
    assert_eq!(harness.queue_depths(), [1, 2]);
    let request = harness.cancel_and_clear_request("session", "turn-1");
    let (result, _) = handle_request(&harness.context, &request)
        .await
        .expect("flagged cancel accepted");
    assert_eq!(result["cancelRequested"], true);
    assert!(harness.ctrl_c.is_cancel_requested(), "the discard rides a real stop");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    assert!(harness.context.state.lock().await.queue.is_empty(), "flagged cancel clears the queue");
    assert_eq!(harness.queue_depths(), [0], "clients reconcile from the empty snapshot");
    let mut state = harness.context.state.lock().await;
    state.active_turn_id = None;
    assert!(state.pop_next_queued_turn().is_none(), "no auto-dispatch follows the discard");
}

#[tokio::test]
async fn plain_cancel_pauses_queued_turns_until_resumed() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let accepted = enqueue_turn(
        &harness.context.state,
        &harness.context.notifications,
        "session",
        "queued prompt".into(),
        Vec::new(),
        EnqueueMode::Queueable { batchable: false },
    )
    .await
    .expect("queued submit accepted");
    assert!(accepted.queued);
    let request = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &request).await.expect("plain cancel accepted");
    {
        let mut state = harness.context.state.lock().await;
        assert_eq!(state.queue.len(), 1, "a plain stop keeps the queue");
        assert!(state.queue_is_paused());
        state.active_turn_id = None;
        assert!(state.pop_next_queued_turn().is_none(), "a stop must not start the next queued prompt");
    }
    assert_eq!(harness.queue_depths(), [1, 1], "the stop publishes the paused snapshot");

    let resume = Request {
        jsonrpc: "2.0".into(),
        id: RequestId::Number(4),
        method: protocol::method::TURN_QUEUE_RESUME.into(),
        params: json!({ "sessionId": "session" }),
    };
    let (result, _) = handle_request(&harness.context, &resume).await.expect("resume accepted");
    assert_eq!(result.get("paused"), None, "a running queue omits the flag");
    let mut state = harness.context.state.lock().await;
    let drained = state.pop_next_queued_turn().expect("resumed prompt dispatches");
    assert_eq!(drained.batch.input.text, "queued prompt");
}

#[tokio::test]
async fn fresh_submit_resumes_a_paused_queue_from_the_back() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let submit = |prompt: &'static str| {
        enqueue_turn(
            &harness.context.state,
            &harness.context.notifications,
            "session",
            prompt.into(),
            Vec::new(),
            EnqueueMode::Queueable { batchable: false },
        )
    };
    let first = submit("first").await.expect("first queued");
    submit("second").await.expect("second queued");
    let cancel = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &cancel).await.expect("stop accepted");
    harness.context.state.lock().await.active_turn_id = None;

    let accepted = submit("third").await.expect("fresh prompt accepted");
    assert!(accepted.queued, "the fresh prompt waits behind the preserved ones");
    assert_eq!(accepted.queue_depth, 2);
    {
        let state = harness.context.state.lock().await;
        assert!(!state.queue_is_paused());
        assert!(state.active_turn_id.is_some(), "the oldest preserved prompt took the turn");
        let waiting: Vec<_> = state.queue.iter().map(|queued| queued.input.text.as_str()).collect();
        assert_eq!(waiting, ["second", "third"]);
    }
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    let Some(InlineEvent::Submit(sent)) = harness.input.recv().await else {
        panic!("the oldest preserved prompt is submitted");
    };
    assert_eq!(sent.text, "first");
    let mut dispatched = Value::Null;
    while let Ok(notification) = harness.notifications.try_recv() {
        if notification.method() == protocol::method::TURN_QUEUE_STATUS {
            dispatched = notification.params()["dispatchedEntryIds"].clone();
        }
    }
    assert_eq!(dispatched, json!([first.entry_id]));
}

/// Slash commands run at once and leave the pause alone, as in the TUI.
#[tokio::test]
async fn a_slash_command_leaves_a_paused_queue_paused() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let submit = |prompt: &'static str| {
        enqueue_turn(
            &harness.context.state,
            &harness.context.notifications,
            "session",
            prompt.into(),
            Vec::new(),
            EnqueueMode::Queueable { batchable: false },
        )
    };
    submit("preserved").await.expect("queued");
    let cancel = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &cancel).await.expect("stop accepted");

    // The stopped turn still winds down, so this command has to wait.
    assert!(submit("/status").await.expect("accepted").queued);
    {
        let mut state = harness.context.state.lock().await;
        assert!(state.queue_is_paused(), "a waiting command must not resume the queue");
        state.active_turn_id = None;
        state.queue.pop_back();
    }

    let accepted = submit(" /compact").await.expect("accepted");
    assert!(!accepted.queued, "the command runs now");
    {
        let mut state = harness.context.state.lock().await;
        assert!(state.queue_is_paused());
        assert_eq!(state.active_turn_id.as_deref(), Some(accepted.turn_id.as_str()));
        state.active_turn_id = None;
        assert!(state.pop_next_queued_turn().is_none(), "the preserved prompt still waits");
    }
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Cancel)));
    let Some(InlineEvent::Submit(sent)) = harness.input.recv().await else {
        panic!("the command is submitted");
    };
    assert_eq!(sent.text, " /compact");
}

/// The prompt that runs next frees a place, so a full queue loses nothing.
#[tokio::test]
async fn resuming_a_full_queue_drops_no_prompt() {
    let harness = StopHarness::new().await;
    let submit = |prompt: String| {
        enqueue_turn(
            &harness.context.state,
            &harness.context.notifications,
            "session",
            prompt,
            Vec::new(),
            EnqueueMode::Queueable { batchable: false },
        )
    };
    let cap = vtcode_ui::tui::queue::MAX_QUEUED_INPUTS;
    for index in 0..cap {
        submit(format!("prompt {index}")).await.expect("queued");
    }
    {
        let mut state = harness.context.state.lock().await;
        state.queue_paused = true;
        state.active_turn_id = None;
    }
    let accepted = submit("fresh".into()).await.expect("accepted");
    assert_eq!((accepted.dropped, accepted.discarded_entry_ids), (0, Vec::new()));
    let state = harness.context.state.lock().await;
    assert_eq!(state.queue_dropped_total, 0);
    assert_eq!(state.queue.len(), cap);
    assert_eq!(state.queue.front().map(|queued| queued.input.text.as_str()), Some("prompt 1"));
    assert_eq!(state.queue.back().map(|queued| queued.input.text.as_str()), Some("fresh"));
}

/// Between the end of a turn and the queue driver's wake the session is idle
/// with prompts still queued. A prompt sent then waits for its turn.
#[tokio::test]
async fn a_prompt_sent_before_the_queue_driver_wakes_keeps_the_order() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let submit = |prompt: &'static str, mode: EnqueueMode| {
        enqueue_turn(&harness.context.state, &harness.context.notifications, "session", prompt.into(), Vec::new(), mode)
    };
    submit("first", EnqueueMode::Queueable { batchable: false })
        .await
        .expect("first queued");
    harness.context.state.lock().await.active_turn_id = None;

    let error = submit("web", EnqueueMode::Immediate)
        .await
        .expect_err("a queued prompt owns the next turn");
    assert!(error.to_string().contains("another turn is already running"));

    let accepted = submit("second", EnqueueMode::Queueable { batchable: false })
        .await
        .expect("accepted");
    assert!(accepted.queued);
    assert_eq!(accepted.queue_depth, 1);
    {
        let state = harness.context.state.lock().await;
        assert_eq!(state.queue.front().map(|queued| queued.input.text.as_str()), Some("second"));
        assert!(state.active_turn_id.is_some());
    }
    let Some(InlineEvent::Submit(sent)) = harness.input.recv().await else {
        panic!("the queued prompt is submitted");
    };
    assert_eq!(sent.text, "first");
}

/// A client drops the end of a turn that is no longer the active one, so a
/// settling command keeps its slot until its output has room in the channel.
#[tokio::test]
async fn a_settling_command_keeps_its_turn_until_its_status_is_published() {
    let harness = StopHarness::new().await;
    let context = &harness.context;
    let (sender, mut receiver) = mpsc::channel(1);
    send_notification(&sender, "filler", json!({})).await.expect("fill the channel");
    let settled = command_output::SettledSubmission { output: "status".into(), ..Default::default() };
    let generation = context.state.lock().await.runtime_generation;
    let settle = command_output::publish_settled_submission(
        "session",
        settled,
        &context.state,
        &sender,
        &context.turn_finished,
        generation,
    );
    tokio::pin!(settle);
    assert!(futures::poll!(&mut settle).is_pending());
    assert_eq!(context.state.lock().await.active_turn_id.as_deref(), Some("turn-1"));

    let _filler = receiver.recv().await.expect("filler");
    settle.await.expect("published");
    assert!(context.state.lock().await.active_turn_id.is_none());
    let Some(OutboundNotification::Value(status)) = receiver.recv().await else {
        panic!("the settled status is published");
    };
    assert_eq!((&status.params["turnId"], &status.params["output"]), (&json!("turn-1"), &json!("status")));
}

#[tokio::test]
async fn stop_with_an_empty_queue_does_not_pause_later_prompts() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let cancel = harness.cancel_request("session", "turn-1");
    handle_request(&harness.context, &cancel).await.expect("stop accepted");
    enqueue_turn(
        &harness.context.state,
        &harness.context.notifications,
        "session",
        "after stop".into(),
        Vec::new(),
        EnqueueMode::Queueable { batchable: false },
    )
    .await
    .expect("queued behind the stopping turn");
    let mut state = harness.context.state.lock().await;
    state.active_turn_id = None;
    assert!(state.pop_next_queued_turn().is_some());
    drop(state);
    assert_eq!(harness.queue_depths(), [1]);
}

#[tokio::test]
async fn stale_turn_cancel_fires_no_stop_signal() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    for (session_id, turn_id) in [("session", "turn-2"), ("other-session", "turn-1")] {
        let request = harness.cancel_request(session_id, turn_id);
        assert!(handle_request(&harness.context, &request).await.is_err(), "stale cancel rejected");
    }
    assert!(!harness.ctrl_c.is_cancel_requested(), "a stale cancel must not stop the live turn");
    assert!(harness.input.try_recv().is_err(), "a stale cancel must not queue");
    assert!(harness.context.state.lock().await.cancel_requested_turn.is_none());
}

#[tokio::test]
async fn immediate_submit_clears_handled_cancellation() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    harness.context.state.lock().await.active_turn_id = None;
    harness.ctrl_c.request_local_cancel();
    harness.ctrl_c.mark_cancel_handled();
    let accepted = enqueue_turn(
        &harness.context.state,
        &harness.context.notifications,
        "session",
        "fresh prompt".into(),
        Vec::new(),
        EnqueueMode::Queueable { batchable: false },
    )
    .await
    .expect("submit accepted");
    assert!(!accepted.queued);
    assert!(!harness.ctrl_c.is_cancel_requested());
    assert!(!harness.ctrl_c.is_cancel_handled(), "a fresh submission resumes a stop-paused initialization");
    assert!(matches!(harness.input.recv().await, Some(InlineEvent::Submit(_))));
}

#[tokio::test]
async fn queued_submit_preserves_active_turn_cancellation_without_dispatching() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    harness.ctrl_c.request_local_cancel();
    harness.ctrl_c.mark_cancel_handled();
    let accepted = enqueue_turn(
        &harness.context.state,
        &harness.context.notifications,
        "session",
        "queued prompt".into(),
        Vec::new(),
        EnqueueMode::Queueable { batchable: true },
    )
    .await
    .expect("queued submit accepted");
    assert!(accepted.queued);
    assert_eq!(accepted.queue_depth, 1);
    assert!(harness.ctrl_c.is_cancel_handled(), "a queued submission must not reset the active turn");
    assert!(harness.input.try_recv().is_err(), "a queued prompt dispatches only after the active turn");
}

#[tokio::test]
async fn shutdown_requests_exit_through_stop_handles() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    harness.context.state.lock().await.active_turn_id = None;
    let exit_sender = harness.exit_sender.take().expect("exit channel");
    let StopHarness { context, mut input, ctrl_c, .. } = harness;
    let responder = tokio::spawn(async move {
        assert!(matches!(input.recv().await, Some(InlineEvent::Exit)));
        let _ = exit_sender.send(Ok(()));
    });
    timeout(Duration::from_secs(10), shutdown_current_session(&context, false))
        .await
        .expect("shutdown must not hang")
        .expect("shutdown");
    assert!(ctrl_c.is_exit_requested(), "shutdown must reach even a runloop paused in initialization");
    assert!(context.state.lock().await.session_id.is_none());
    responder.await.expect("responder");
}

#[tokio::test]
async fn shutdown_fires_stop_signal_before_waiting_for_turn_cleanup() {
    let mut harness = StopHarness::new().await;
    harness.publish();
    let exit_sender = harness.exit_sender.take().expect("exit channel");
    let StopHarness { context, mut input, ctrl_c, .. } = harness;
    let state = Arc::clone(&context.state);
    let finished = Arc::clone(&context.turn_finished);
    let stopped = ctrl_c.clone();
    let responder = tokio::spawn(async move {
        assert!(matches!(input.recv().await, Some(InlineEvent::Cancel)));
        assert!(stopped.is_cancel_requested(), "shutdown must stop the active turn out-of-band");
        state.lock().await.active_turn_id = None;
        finished.notify_waiters();
        assert!(matches!(input.recv().await, Some(InlineEvent::Exit)));
        let _ = exit_sender.send(Ok(()));
    });
    timeout(Duration::from_secs(10), shutdown_current_session(&context, true))
        .await
        .expect("shutdown must not hang")
        .expect("shutdown");
    assert!(ctrl_c.is_exit_requested(), "shutdown must end the runloop through its stop handles");
    responder.await.expect("responder");
}
