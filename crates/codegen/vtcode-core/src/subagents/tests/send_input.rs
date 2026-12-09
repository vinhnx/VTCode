use super::*;
use crate::core::agent::steering::SteeringMessage;
use crate::core::agent::task::TaskOutcome;

fn default_spec() -> SubagentSpec {
    vtcode_config::builtin_subagents()
        .into_iter()
        .find(|spec| spec.name == "default")
        .unwrap()
}

async fn controller(root: &TempDir) -> SubagentController {
    SubagentController::new(test_controller_config(root.path().to_path_buf(), VTCodeConfig::default()))
        .await
        .unwrap()
}

/// A child whose launch is alive (a pending task) and whose run has an open
/// live steering channel; returns the receiver the run would own.
async fn insert_live_child(
    controller: &SubagentController,
    id: &str,
) -> tokio::sync::mpsc::UnboundedReceiver<SteeringMessage> {
    let mut child = test_child_record(
        id,
        &format!("{id}-session"),
        "parent-session",
        &default_spec(),
        SubagentStatus::Running,
        1,
        None,
    );
    child.handle = Some(tokio::spawn(std::future::pending::<()>()));
    let receiver = child.live.open_run();
    controller.state.write().await.children.insert(id.into(), child);
    receiver
}

fn successful_run(undelivered_inputs: Vec<String>) -> ChildRunResult {
    ChildRunResult {
        messages: Vec::new(),
        summary: "done".into(),
        outcome: TaskOutcome::Success,
        transcript_path: None,
        undelivered_inputs,
    }
}

fn queue_of(record: &ChildRecord) -> Vec<String> {
    record.queued_prompts.iter().cloned().collect()
}

#[tokio::test]
async fn running_child_receives_message_live_without_status_change() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let mut receiver = insert_live_child(&controller, "worker").await;

    let result = controller
        .send_input(SendInputRequest::to("worker", "Do not start cargo builds yet."))
        .await
        .unwrap();

    assert_eq!((result.delivered, result.failed), (1, 0));
    let entry = &result.results[0];
    assert_eq!(entry.delivery, Some(SendInputDelivery::Live));
    assert_eq!(entry.status, Some(SubagentStatus::Running));
    assert_eq!(entry.session_id.as_deref(), Some("worker-session"));
    match receiver.try_recv() {
        Ok(SteeringMessage::FollowUpInput(steer)) => assert_eq!(steer.text, "Do not start cargo builds yet."),
        other => panic!("expected a live follow-up steer, got {other:?}"),
    }
    assert!(
        controller.state.read().await.children["worker"].queued_prompts.is_empty(),
        "live input must not also be queued"
    );
    controller.close("worker").await.ok();
}

#[tokio::test]
async fn successful_run_requeues_only_unapplied_steers_ahead_of_later_input() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let _receiver = insert_live_child(&controller, "worker").await;
    for message in ["applied", "unapplied"] {
        controller.send_input(SendInputRequest::to("worker", message)).await.unwrap();
    }
    let mut state = controller.state.write().await;
    let record = state.children.get_mut("worker").unwrap();
    // The run closed admission; a later send queued normally.
    record.live.close_run();
    record.queued_prompts.push_back("sent after close".into());

    let has_more_work = record.apply_result(Ok(successful_run(vec!["unapplied".into()])));

    assert!(has_more_work);
    assert_eq!(queue_of(record), ["unapplied", "sent after close"], "exactly once, original order");
    assert_eq!(record.pending_input_len(), 2);
}

#[tokio::test]
async fn failed_run_redelivers_every_steer_because_its_history_is_discarded() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let _receiver = insert_live_child(&controller, "worker").await;
    for message in ["first", "second"] {
        controller.send_input(SendInputRequest::to("worker", message)).await.unwrap();
    }
    let mut state = controller.state.write().await;
    let record = state.children.get_mut("worker").unwrap();
    record.queued_prompts.push_back("queued".into());

    let has_more_work = record.apply_result(Err(anyhow!("provider failed")));

    assert!(has_more_work);
    assert_eq!(queue_of(record), ["first", "second", "queued"]);
    assert!(!record.live.is_open());
}

#[tokio::test]
async fn aborted_run_input_is_redelivered_before_the_next_prompt() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let _receiver = insert_live_child(&controller, "worker").await;
    controller.send_input(SendInputRequest::to("worker", "steered")).await.unwrap();
    let mut state = controller.state.write().await;
    let record = state.children.get_mut("worker").unwrap();
    record.queued_prompts.push_back("next".into());

    let request = record.dequeue_run().expect("queued work");

    assert_eq!(request.prompt, "steered", "input of a run that never finalized comes first");
    assert_eq!(queue_of(record), ["next"]);
    assert!(record.live.is_open(), "the new run has its own live channel");
}

#[tokio::test]
async fn broadcast_reports_each_target_and_succeeds_when_any_target_does() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let _receiver = insert_live_child(&controller, "alive").await;
    let mut closed = test_child_record(
        "closed",
        "closed-session",
        "parent-session",
        &default_spec(),
        SubagentStatus::Closed,
        1,
        None,
    );
    closed.closing = true;
    controller.state.write().await.children.insert("closed".into(), closed);

    let result = controller
        .send_input(SendInputRequest {
            targets: vec!["missing".into(), "alive".into(), "closed".into(), "alive".into()],
            message: Some("hold".into()),
            ..SendInputRequest::default()
        })
        .await
        .unwrap();

    assert_eq!((result.delivered, result.failed), (1, 2));
    let ids = result.results.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>();
    assert_eq!(ids, ["missing", "alive", "closed"], "ordered and de-duplicated");
    assert!(
        result.results[0]
            .error
            .as_deref()
            .unwrap()
            .contains("Unknown subagent id missing")
    );
    assert_eq!(result.results[1].delivery, Some(SendInputDelivery::Live));
    assert!(result.results[2].error.as_deref().unwrap().contains("closed"));

    let error = controller
        .send_input(SendInputRequest {
            targets: vec!["missing".into(), "closed".into()],
            message: Some("hold".into()),
            ..SendInputRequest::default()
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("missing") && error.contains("closed"),
        "all-failed call reports every reason: {error}"
    );
    controller.close("alive").await.ok();
}

#[tokio::test]
async fn request_bounds_are_explicit_errors() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let _receiver = insert_live_child(&controller, "worker").await;

    let too_many = (0..=MAX_SEND_INPUT_TARGETS).map(|index| format!("agent-{index}")).collect();
    let error = controller
        .send_input(SendInputRequest {
            targets: too_many,
            message: Some("hold".into()),
            ..SendInputRequest::default()
        })
        .await
        .unwrap_err();
    assert!(error.to_string().contains("at most 16 targets"));

    let oversized = "x".repeat(MAX_SEND_INPUT_BYTES + 1);
    assert!(
        controller
            .send_input(SendInputRequest::to("worker", oversized))
            .await
            .unwrap_err()
            .to_string()
            .contains("bytes")
    );
    assert!(
        controller
            .send_input(SendInputRequest {
                targets: vec![" ".into()],
                message: Some("hold".into()),
                ..SendInputRequest::default()
            })
            .await
            .is_err()
    );

    for index in 0..MAX_QUEUED_SUBAGENT_INPUTS {
        controller
            .send_input(SendInputRequest::to("worker", format!("input-{index}")))
            .await
            .unwrap();
    }
    let error = controller
        .send_input(SendInputRequest::to("worker", "one too many"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("inputs for its current run and queue"), "{error}");
    controller.close("worker").await.ok();
}

#[tokio::test]
async fn interrupt_requests_graceful_stop_and_keeps_earlier_input() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let mut receiver = insert_live_child(&controller, "worker").await;
    controller
        .state
        .write()
        .await
        .children
        .get_mut("worker")
        .unwrap()
        .queued_prompts
        .push_back("earlier".into());

    let result = controller
        .send_input(SendInputRequest {
            interrupt: true,
            ..SendInputRequest::to("worker", "stop and do this")
        })
        .await
        .unwrap();

    assert_eq!(result.results[0].delivery, Some(SendInputDelivery::Interrupted));
    assert!(matches!(receiver.try_recv(), Ok(SteeringMessage::SteerStop)));
    let state = controller.state.read().await;
    let record = &state.children["worker"];
    assert_eq!(queue_of(record), ["stop and do this", "earlier"]);
    assert!(!record.handle.as_ref().unwrap().is_finished(), "the run is stopped gracefully, not aborted");
    drop(state);
    controller.close("worker").await.ok();
}

#[tokio::test]
async fn interrupts_run_in_arrival_order_and_later_input_queues_behind_them() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let mut receiver = insert_live_child(&controller, "worker").await;
    controller
        .state
        .write()
        .await
        .children
        .get_mut("worker")
        .unwrap()
        .queued_prompts
        .push_back("earlier".into());
    let interrupt = |message: &str| SendInputRequest {
        interrupt: true,
        ..SendInputRequest::to("worker", message)
    };

    let steered = controller.send_input(SendInputRequest::to("worker", "steered")).await.unwrap();
    let first = controller.send_input(interrupt("first interrupt")).await.unwrap();
    let plain = controller
        .send_input(SendInputRequest::to("worker", "after the stop"))
        .await
        .unwrap();
    let second = controller.send_input(interrupt("second interrupt")).await.unwrap();

    assert_eq!(steered.results[0].delivery, Some(SendInputDelivery::Live));
    assert_eq!(first.results[0].delivery, Some(SendInputDelivery::Interrupted));
    assert_eq!(plain.results[0].delivery, Some(SendInputDelivery::Queued), "a stopping run takes no live input");
    assert_eq!(second.results[0].delivery, Some(SendInputDelivery::Interrupted));
    assert!(matches!(receiver.try_recv(), Ok(SteeringMessage::FollowUpInput(steer)) if steer.text == "steered"));
    assert!(matches!(receiver.try_recv(), Ok(SteeringMessage::SteerStop)));
    assert!(receiver.try_recv().is_err(), "a stopping run is not asked to stop again");

    let mut state = controller.state.write().await;
    let record = state.children.get_mut("worker").unwrap();
    assert_eq!(queue_of(record), ["first interrupt", "second interrupt", "earlier", "after the stop"]);
    // The stopped run never applied the steer, which predates both interrupts.
    record.apply_result(Ok(successful_run(vec!["steered".into()])));
    assert_eq!(
        queue_of(record),
        [
            "steered",
            "first interrupt",
            "second interrupt",
            "earlier",
            "after the stop"
        ]
    );
    drop(state);
    controller.close("worker").await.ok();
}

#[tokio::test]
async fn interrupt_to_a_finished_child_keeps_priority_until_its_relaunch_dequeues_it() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    // Hold every slot so the relaunch is refused instead of running a provider.
    let _slots = Arc::clone(&controller.admission)
        .try_acquire_many_owned(controller.admission.available_permits() as u32)
        .unwrap();
    let child = test_child_record(
        "worker",
        "worker-session",
        "parent-session",
        &default_spec(),
        SubagentStatus::Completed,
        1,
        None,
    );
    controller.state.write().await.children.insert("worker".into(), child);

    let error = controller
        .send_input(SendInputRequest {
            interrupt: true,
            ..SendInputRequest::to("worker", "first interrupt")
        })
        .await
        .unwrap_err();
    assert!(error.to_string().contains("concurrency limit"), "relaunch was attempted: {error:#}");

    // A second interrupt that lands before the relaunch dequeues the first.
    let mut state = controller.state.write().await;
    let record = state.children.get_mut("worker").unwrap();
    record.queued_prompts.push_back("plain".into());
    record
        .live
        .queue_priority(&mut record.queued_prompts, "second interrupt".into());
    assert_eq!(queue_of(record), ["first interrupt", "second interrupt", "plain"]);
}

#[test]
fn input_steered_into_a_run_stays_behind_priority_input_queued_before_it() {
    let mut inbox = messaging::LiveInbox::default();
    let mut queue = VecDeque::from(["plain".to_owned()]);
    inbox.queue_priority(&mut queue, "first interrupt".into());
    inbox.queue_priority(&mut queue, "second interrupt".into());

    assert_eq!(inbox.dequeue(&mut queue).as_deref(), Some("first interrupt"));
    let _receiver = inbox.open_run();
    assert!(inbox.try_send("steered"));
    inbox.close_run();
    let steered = inbox.take_unconfirmed();
    inbox.requeue(&mut queue, steered);
    inbox.queue_priority(&mut queue, "third interrupt".into());

    assert_eq!(Vec::from(queue.clone()), ["second interrupt", "steered", "third interrupt", "plain"]);
    assert_eq!(inbox.dequeue(&mut queue).as_deref(), Some("second interrupt"));
    inbox.queue_priority(&mut queue, "fourth interrupt".into());
    assert_eq!(Vec::from(queue), ["steered", "third interrupt", "fourth interrupt", "plain"]);
}

#[tokio::test]
async fn interrupt_during_finalize_queues_next_instead_of_aborting_the_finished_run() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let _receiver = insert_live_child(&controller, "worker").await;
    // The run returned and closed live admission; its result is not applied yet.
    controller
        .state
        .write()
        .await
        .children
        .get_mut("worker")
        .unwrap()
        .live
        .close_run();

    let result = controller
        .send_input(SendInputRequest {
            interrupt: true,
            ..SendInputRequest::to("worker", "do this next")
        })
        .await
        .unwrap();

    assert_eq!(result.results[0].delivery, Some(SendInputDelivery::Queued));
    let state = controller.state.read().await;
    let record = &state.children["worker"];
    assert_eq!(queue_of(record), ["do this next"]);
    assert_eq!(record.status, SubagentStatus::Running, "the finishing run keeps its status");
    assert!(
        !record.handle.as_ref().unwrap().is_finished(),
        "the finishing launch is not aborted, so its completed history survives"
    );
    drop(state);
    controller.close("worker").await.ok();
}

#[tokio::test]
async fn interrupt_watchdog_leaves_a_run_that_honored_the_stop() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let _receiver = insert_live_child(&controller, "worker").await;
    let (generation, notify) = {
        let state = controller.state.read().await;
        let record = &state.children["worker"];
        (record.live.run_generation(), Arc::clone(&record.notify))
    };
    let watchdog =
        controller.arm_interrupt_watchdog("worker".into(), generation, Arc::clone(&notify), Duration::from_secs(30));

    {
        let mut state = controller.state.write().await;
        let record = state.children.get_mut("worker").unwrap();
        record.queued_prompts.push_back("stop and do this".into());
        record.apply_result(Ok(successful_run(Vec::new())));
    }
    tokio::time::timeout(Duration::from_secs(5), watchdog)
        .await
        .expect("watchdog exits as soon as the run ends")
        .unwrap();
    let state = controller.state.read().await;
    assert!(!state.children["worker"].handle.as_ref().unwrap().is_finished());
    drop(state);
    controller.close("worker").await.ok();
}

#[tokio::test]
async fn interrupt_watchdog_aborts_a_run_that_ignores_the_stop() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    // Hold every slot so the relaunch is refused instead of running a provider.
    let _slots = Arc::clone(&controller.admission)
        .try_acquire_many_owned(controller.admission.available_permits() as u32)
        .unwrap();
    let _receiver = insert_live_child(&controller, "worker").await;
    controller.send_input(SendInputRequest::to("worker", "steered")).await.unwrap();
    let (generation, notify) = {
        let mut state = controller.state.write().await;
        let record = state.children.get_mut("worker").unwrap();
        record.queued_prompts.push_front("stop and do this".into());
        (record.live.run_generation(), Arc::clone(&record.notify))
    };

    controller
        .arm_interrupt_watchdog("worker".into(), generation, notify, Duration::from_millis(20))
        .await
        .unwrap();

    let state = controller.state.read().await;
    let record = &state.children["worker"];
    assert!(record.handle.is_none(), "the stuck launch was aborted and reclaimed");
    assert_eq!(record.status, SubagentStatus::Failed);
    assert!(record.error.as_deref().unwrap().contains("concurrency limit"), "relaunch was attempted");
    assert_eq!(queue_of(record), ["steered", "stop and do this"], "aborted input is redelivered in order");
}

#[tokio::test]
async fn orphaned_child_is_relaunched_instead_of_queueing_forever() {
    let root = TempDir::new().unwrap();
    let controller = controller(&root).await;
    let _slots = Arc::clone(&controller.admission)
        .try_acquire_many_owned(controller.admission.available_permits() as u32)
        .unwrap();
    let mut child = test_child_record(
        "worker",
        "worker-session",
        "parent-session",
        &default_spec(),
        SubagentStatus::Running,
        1,
        None,
    );
    let finished = tokio::spawn(async {});
    while !finished.is_finished() {
        tokio::task::yield_now().await;
    }
    child.handle = Some(finished);
    controller.state.write().await.children.insert("worker".into(), child);

    let error = controller
        .send_input(SendInputRequest::to("worker", "continue"))
        .await
        .unwrap_err();

    assert!(error.to_string().contains("concurrency limit"), "a relaunch was attempted: {error}");
    let state = controller.state.read().await;
    assert_eq!(queue_of(&state.children["worker"]), ["continue"], "the input is kept for a later resume");
}

#[test]
fn subagent_result_gate_covers_the_canonical_agent_tool() {
    // Session-memory merging gates on this check; the canonical `agent` tool
    // must count, not only the legacy aliases.
    for name in [tools::AGENT, tools::SEND_INPUT, tools::WAIT_AGENT, tools::SPAWN_AGENT] {
        assert!(is_subagent_tool(name), "{name}");
    }
    assert!(!is_subagent_tool(tools::READ_FILE));
}

fn task_results(
    summary: &str,
    final_answer: Option<&str>,
    outcome: TaskOutcome,
) -> crate::core::agent::task::TaskResults {
    serde_json::from_value(serde_json::json!({
        "summary": summary,
        "final_answer": final_answer,
        "outcome": outcome,
        "turns_executed": 3,
        "total_duration_ms": 10,
    }))
    .expect("task results")
}

#[test]
fn child_handoff_prefers_the_answer_over_the_run_report() {
    // Live exec audit: `wait` returned "Task: ... Turns: 3 used ... Cache: ..."
    // and the parent never saw the package name the explorer found.
    let report = "Task: Subagent explorer\nTurns: 3 used / 30 max\nOutcome Code: success";
    let answer = "The package name is `vtcode`.";

    let with_answer = task_results(report, Some(answer), TaskOutcome::Success);
    assert_eq!(controller_child_loop::child_handoff_text(&with_answer), answer);

    let no_answer = task_results(report, None, TaskOutcome::Success);
    assert_eq!(controller_child_loop::child_handoff_text(&no_answer), report);

    let blank_answer = task_results(report, Some("  "), TaskOutcome::Success);
    assert_eq!(controller_child_loop::child_handoff_text(&blank_answer), report);

    let nothing = task_results(" ", None, TaskOutcome::StoppedNoAction);
    assert_eq!(controller_child_loop::child_handoff_text(&nothing), TaskOutcome::StoppedNoAction.description());
}
