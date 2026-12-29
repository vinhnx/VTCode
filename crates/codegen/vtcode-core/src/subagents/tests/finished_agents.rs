use super::*;
use serde_json::json;

async fn fixture(
    children: &[(&str, SubagentStatus)],
) -> (TempDir, Arc<SubagentController>, crate::tools::registry::ToolRegistry) {
    let temp = TempDir::new().expect("tempdir");
    let config = test_controller_config(temp.path().to_path_buf(), VTCodeConfig::default());
    let controller = Arc::new(SubagentController::new(config).await.expect("controller"));
    let spec = vtcode_config::builtin_subagents()
        .into_iter()
        .find(|spec| spec.name == "explorer")
        .expect("explorer");
    for (id, status) in children {
        let mut record = test_child_record(id, &format!("session-{id}"), "parent-session", &spec, *status, 1, None);
        record.summary = Some(format!("report of {id}"));
        controller.state.write().await.children.insert((*id).into(), record);
    }
    let registry = crate::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    registry.set_subagent_controller(Arc::clone(&controller));
    (temp, controller, registry)
}

#[tokio::test]
async fn a_finished_agent_wakes_the_parent_and_is_delivered_once() {
    let (_temp, controller, _registry) = Box::pin(fixture(&[("done", SubagentStatus::Completed)])).await;
    assert_eq!(controller.agents_awaited().await, 0);

    controller.publish_finished_agent("done").await;

    tokio::time::timeout(Duration::from_secs(1), controller.background_completion_notify().notified())
        .await
        .expect("the idle loop is woken");
    assert_eq!(controller.agents_awaited().await, 1, "its result still has to reach the parent");
    let finished = controller.take_finished_agents(8);
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].task_id, "done");
    assert_eq!(finished[0].summary.as_deref(), Some("report of done"));
    assert!(controller.take_finished_agents(8).is_empty());
    assert_eq!(controller.agents_awaited().await, 0);
}

#[tokio::test]
async fn agents_that_did_not_finish_on_their_own_are_not_delivered() {
    let (_temp, controller, _registry) =
        Box::pin(fixture(&[("closed", SubagentStatus::Closed), ("running", SubagentStatus::Running)])).await;
    controller.publish_finished_agent("closed").await;
    controller.publish_finished_agent("running").await;
    assert!(controller.take_finished_agents(8).is_empty());
    assert_eq!(controller.agents_awaited().await, 1, "only the running agent");
    let note = controller.awaited_agents_note().await.expect("one agent is due");
    assert!(note.contains("still at work: 1"), "{note}");
    controller.finish_test_child("running", "done").await;
    let _ = controller.take_finished_agents(8);
    assert!(controller.awaited_agents_note().await.is_none());
}

/// A headless run ends when nothing is awaited, so a count of zero here loses
/// the result.
#[tokio::test]
async fn an_agent_that_finishes_during_the_count_is_still_awaited() {
    let (_temp, controller, _registry) = Box::pin(fixture(&[("last", SubagentStatus::Running)])).await;
    let mut state = controller.state.write().await;
    let mut count = std::pin::pin!(controller.agents_awaited());
    assert!(futures::poll!(count.as_mut()).is_pending(), "the count waits for the state");

    controller.publish_test_child(state.children.get_mut("last").expect("running agent"));
    drop(state);

    assert_eq!(count.await, 1);
    assert_eq!(controller.take_finished_agents(8).len(), 1);
}

#[tokio::test]
async fn delivery_is_bounded_and_keeps_the_rest() {
    let (_temp, controller, _registry) = Box::pin(fixture(&[
        ("a", SubagentStatus::Completed),
        ("b", SubagentStatus::Failed),
        ("c", SubagentStatus::Completed),
    ]))
    .await;
    for id in ["a", "b", "c"] {
        controller.publish_finished_agent(id).await;
    }
    let first = controller.take_finished_agents(2);
    assert_eq!(
        first.iter().map(|event| event.status).collect::<Vec<_>>(),
        [BackgroundSubprocessStatus::Stopped, BackgroundSubprocessStatus::Error]
    );
    assert_eq!(controller.take_finished_agents(2)[0].task_id, "c");
}

#[tokio::test]
async fn a_result_read_by_wait_does_not_resume_the_parent() {
    let (_temp, controller, registry) = Box::pin(fixture(&[("done", SubagentStatus::Completed)])).await;
    controller.publish_finished_agent("done").await;
    let response = registry
        .agent_executor(json!({"action": "wait", "ids": ["done", "call_123"], "timeout_ms": 50}))
        .await
        .expect("wait");
    assert_eq!(response["entry"]["id"], json!("done"));
    assert_eq!(response["unknown_ids"], json!(["call_123"]));
    assert!(controller.take_finished_agents(8).is_empty());
}

#[tokio::test]
async fn a_result_read_before_it_is_published_does_not_resume_the_parent() {
    // `wait` returns on the terminal status; stop hooks run after that and the
    // result is published last.
    let (_temp, controller, registry) = Box::pin(fixture(&[("done", SubagentStatus::Completed)])).await;
    let hooks = tokio::spawn(std::future::pending::<()>());
    controller.state.write().await.children.get_mut("done").expect("record").handle = Some(hooks);
    assert_eq!(controller.agents_awaited().await, 1, "unread, so the parent waits for it");
    let _ = registry
        .agent_executor(json!({"action": "wait", "ids": ["done"], "timeout_ms": 50}))
        .await
        .expect("wait");
    assert_eq!(controller.agents_awaited().await, 0, "the parent has the result already");

    controller.publish_finished_agent("done").await;
    assert!(controller.take_finished_agents(8).is_empty());

    // More work means a new result, which the parent has not read.
    controller.finished_agents.lock().start_run("done");
    controller.publish_finished_agent("done").await;
    assert_eq!(controller.take_finished_agents(8).len(), 1);
}

#[tokio::test]
async fn waiting_only_on_unknown_ids_fails_and_names_the_known_ones() {
    // Session 20261221T095719Z: the parent waited on tool call ids, and each
    // answer looked like an agent that was still running.
    let (_temp, _controller, registry) = Box::pin(fixture(&[("agent-explorer-1", SubagentStatus::Running)])).await;
    let error = registry
        .agent_executor(json!({"action": "wait", "ids": ["call_123"], "timeout_ms": 50}))
        .await
        .expect_err("an unknown id never settles");
    let message = format!("{error:#}");
    assert!(message.contains("call_123") && message.contains("agent-explorer-1"), "{message}");

    let waiting = registry
        .agent_executor(json!({"action": "wait", "ids": ["agent-explorer-1"], "timeout_ms": 50}))
        .await
        .expect("a known id times out normally");
    assert_eq!(waiting["completed"], json!(false));
}

async fn wait_on(registry: &crate::tools::registry::ToolRegistry, ids: &[&str], timeout_ms: u64) -> serde_json::Value {
    registry
        .agent_executor(json!({"action": "wait", "ids": ids, "timeout_ms": timeout_ms}))
        .await
        .expect("wait")
}

#[tokio::test]
async fn repeated_waits_on_a_group_collect_every_result() {
    // Session 20261229T065408Z: nine waits on three finished agents all
    // returned the first one, and the parent never saw the failure of another.
    let (_temp, controller, registry) = Box::pin(fixture(&[
        ("a", SubagentStatus::Completed),
        ("b", SubagentStatus::Failed),
        ("c", SubagentStatus::Running),
    ]))
    .await;
    let ids = ["a", "b", "c"];

    let first = wait_on(&registry, &ids, 50).await;
    assert_eq!(first["entry"]["id"], json!("a"));
    assert_eq!(first["pending_ids"], json!(["b", "c"]));
    let second = wait_on(&registry, &ids, 50).await;
    assert_eq!(second["entry"]["id"], json!("b"));
    assert_eq!(second["pending_ids"], json!(["c"]));
    let third = wait_on(&registry, &ids, 50).await;
    assert_eq!(third["completed"], json!(false), "only the running agent is left: {third}");
    assert_eq!(third["pending_ids"], json!(["c"]));

    {
        let mut state = controller.state.write().await;
        state.children.get_mut("c").expect("record").status = SubagentStatus::Completed;
    }
    let last = wait_on(&registry, &ids, 50).await;
    assert_eq!(last["entry"]["id"], json!("c"));
    assert!(last.get("pending_ids").is_none(), "{last}");

    // A result that was read stays readable.
    let again = wait_on(&registry, &["b"], 50).await;
    assert_eq!(again["entry"]["id"], json!("b"));
}

#[tokio::test]
async fn an_agent_that_runs_again_has_a_new_result_to_wait_for() {
    let (_temp, controller, registry) = Box::pin(fixture(&[("a", SubagentStatus::Completed)])).await;
    let _ = wait_on(&registry, &["a"], 50).await;
    controller.state.write().await.children.get_mut("a").expect("record").status = SubagentStatus::Running;
    let waiting = wait_on(&registry, &["a"], 50).await;
    assert_eq!(waiting["completed"], json!(false));
    assert_eq!(waiting["pending_ids"], json!(["a"]));
}

#[tokio::test]
async fn a_mistyped_id_is_reported_with_the_real_ones() {
    let (_temp, _controller, registry) = Box::pin(fixture(&[
        ("agent-1", SubagentStatus::Completed),
        ("agent-2", SubagentStatus::Running),
    ]))
    .await;
    let response = wait_on(&registry, &["agent-1", "agent-3"], 50).await;
    assert_eq!(response["unknown_ids"], json!(["agent-3"]));
    assert_eq!(response["known_ids"], json!(["agent-1", "agent-2"]));
}

#[tokio::test]
async fn an_agent_the_user_stops_is_reported_to_the_parent() {
    let (_temp, controller, registry) =
        Box::pin(fixture(&[("live", SubagentStatus::Running), ("done", SubagentStatus::Completed)])).await;

    let entry = controller.stop_by_user("live").await.expect("stop");
    assert_eq!(entry.status, SubagentStatus::Closed);
    let events = controller.take_finished_agents(8);
    assert_eq!(events.len(), 1);
    assert!(events[0].termination_requested, "a stop by the user must not start a turn");
    assert_eq!(
        events[0].agent_note_line(200),
        "- agent_id=live, status=stopped; result=the user stopped this agent before it finished\n"
    );

    // Removing a finished agent from the panel stops nothing.
    controller.publish_finished_agent("done").await;
    assert_eq!(controller.take_finished_agents(8).len(), 1);
    let _ = controller.stop_by_user("done").await.expect("remove");
    assert!(controller.take_finished_agents(8).is_empty());

    // The parent knows about its own `close`.
    controller.state.write().await.children.get_mut("done").expect("record").status = SubagentStatus::Running;
    let _ = registry
        .agent_executor(json!({"action": "close", "id": "done"}))
        .await
        .expect("close");
    assert!(controller.take_finished_agents(8).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_that_ends_while_the_parent_waits_wakes_it_before_the_timeout() {
    // The others make the status check long enough for `a` to finish in it,
    // after its own turn in the check and before the wait begins.
    let others: Vec<String> = (0..64).map(|index| format!("other-{index}")).collect();
    let mut agents = vec![("a", SubagentStatus::Running)];
    agents.extend(others.iter().map(|id| (id.as_str(), SubagentStatus::Running)));
    let (_temp, controller, _registry) = Box::pin(fixture(&agents)).await;
    let targets: Vec<String> = agents.iter().map(|(id, _)| (*id).to_string()).collect();
    for round in 0..500 {
        controller.state.write().await.children.get_mut("a").expect("record").status = SubagentStatus::Running;
        let waiter = {
            let controller = Arc::clone(&controller);
            let targets = targets.clone();
            tokio::spawn(async move { controller.wait(&targets, Some(5_000)).await })
        };
        // End the run at a different point of the check in every round.
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_micros(round % 100) {
            std::hint::spin_loop();
        }
        {
            let mut state = controller.state.write().await;
            let record = state.children.get_mut("a").expect("record");
            record.status = SubagentStatus::Completed;
            record.notify.notify_waiters();
        }
        let entry = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("woken, not timed out")
            .expect("join")
            .expect("wait");
        assert_eq!(entry.expect("entry").status, SubagentStatus::Completed);
    }
}

#[test]
fn a_failed_run_keeps_the_causes_of_its_error() {
    let spec = read_only_test_spec("explorer");
    let mut record = test_child_record("a", "session-a", "parent-session", &spec, SubagentStatus::Running, 1, None);
    let error = anyhow!("disk is full").context("failed to create the session archive");
    assert!(!record.apply_result(Err(error)));
    assert_eq!(record.error.as_deref(), Some("failed to create the session archive: disk is full"));
}

#[tokio::test]
async fn the_parent_can_wait_for_and_close_a_managed_subprocess() {
    let (_temp, controller, registry) = Box::pin(fixture(&[("agent", SubagentStatus::Running)])).await;
    let spec = read_only_test_spec("demo");
    let insert = |status, run: &str| {
        let record = test_background_record(&spec, "background-demo", status, true, run);
        let controller = Arc::clone(&controller);
        async move {
            controller
                .state
                .write()
                .await
                .background_children
                .insert("background-demo".into(), record);
        }
    };
    insert(BackgroundSubprocessStatus::Stopped, "run-1").await;
    let ids = ["background-demo", "agent"];
    let first = wait_on(&registry, &ids, 50).await;
    assert_eq!(first["entry"]["id"], json!("background-demo"));
    assert_eq!(controller.take_acknowledged_subprocess_runs(), ["background-demo:run-1"]);
    assert!(controller.take_acknowledged_subprocess_runs().is_empty(), "collected once");
    let second = wait_on(&registry, &ids, 50).await;
    assert_eq!(second["pending_ids"], json!(["agent"]), "the settled subprocess no longer hides the agent");

    // Another session of this workspace runs it: nothing here can stop it.
    insert(BackgroundSubprocessStatus::Running, "elsewhere").await;
    let set_pid = |pid| {
        let controller = Arc::clone(&controller);
        async move {
            let mut state = controller.state.write().await;
            state.background_children.get_mut("background-demo").expect("record").pid = pid;
        }
    };
    set_pid(Some(std::process::id())).await;
    let refused = registry
        .agent_executor(json!({"action": "close", "id": "background-demo"}))
        .await
        .expect_err("not our process");
    assert!(format!("{refused:#}").contains("another session"), "{refused:#}");
    let entries = controller.background_status_entries().await;
    assert_eq!(entries[0].status, BackgroundSubprocessStatus::Running, "still running there");
    assert!(controller.take_acknowledged_subprocess_runs().is_empty());

    // Nobody knows whether a process without an id still runs.
    set_pid(None).await;
    let _ = registry
        .agent_executor(json!({"action": "close", "id": "background-demo"}))
        .await
        .expect_err("unknown process");

    // That session crashed and its process is gone: the record can be closed.
    set_pid(Some(2_000_000_000)).await;
    let closed = registry
        .agent_executor(json!({"action": "close", "id": "background-demo"}))
        .await
        .expect("close");
    assert_eq!(closed["status"], json!("error"), "{closed}");
    assert_eq!(closed["error"], json!("Background subprocess is not running"), "{closed}");
    assert_eq!(closed["desired_enabled"], json!(false), "{closed}");
    assert_eq!(controller.take_acknowledged_subprocess_runs(), ["background-demo:elsewhere"]);

    // The same id in a new run has a new end to report.
    start_process(&controller, "run-2", "sleep 30").await;
    insert(BackgroundSubprocessStatus::Running, "run-2").await;
    assert_eq!(controller.unread_targets(&["background-demo".into()]).await, ["background-demo"]);
    let closed = registry
        .agent_executor(json!({"action": "close", "id": "background-demo"}))
        .await
        .expect("close");
    assert_eq!(closed["status"], json!("stopped"));
    assert_eq!(controller.take_acknowledged_subprocess_runs(), ["background-demo:run-2"]);
}

async fn start_process(controller: &SubagentController, run: &str, script: &str) {
    controller
        .config
        .exec_sessions
        .create_pipe_session_for_managed_background(
            run.to_string().into(),
            vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()],
            controller.config.workspace_root.clone(),
            Default::default(),
        )
        .await
        .expect("managed session");
}

#[tokio::test]
async fn closing_a_subprocess_that_failed_still_reports_the_failure() {
    let (_temp, controller, registry) = Box::pin(fixture(&[])).await;
    let record = test_background_record(
        &read_only_test_spec("demo"),
        "background-demo",
        BackgroundSubprocessStatus::Running,
        true,
        "run-1",
    );
    let _ = controller
        .state
        .write()
        .await
        .background_children
        .insert("background-demo".into(), record);
    start_process(&controller, "run-1", "exit 3").await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while controller
            .config
            .exec_sessions
            .is_session_completed("run-1")
            .await
            .expect("ours")
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the process ends");

    let closed = registry
        .agent_executor(json!({"action": "close", "id": "background-demo"}))
        .await
        .expect("close");
    assert_eq!(closed["status"], json!("error"), "{closed}");
    assert_eq!(closed["exit_code"], json!(3), "{closed}");
    assert_eq!(closed["desired_enabled"], json!(false), "it must not restart: {closed}");

    // The monitor sees the exit later, and a restart may already be on its way.
    let entries = controller.refresh_background_processes().await.expect("refresh");
    assert_eq!(entries[0].status, BackgroundSubprocessStatus::Error);
    let entry = controller
        .ensure_background_record_running("worker", Some("background-demo"), Some("run-1"), 1, None)
        .await
        .expect("skipped");
    assert_eq!(entry.exec_session_id, "run-1", "a closed run does not start again");
    assert!(!entry.desired_enabled);
}

#[tokio::test]
async fn removing_an_agent_before_it_publishes_does_not_lose_its_result() {
    let (_temp, controller, _registry) = Box::pin(fixture(&[("done", SubagentStatus::Completed)])).await;
    // Its launch task still runs the stop hooks.
    controller.state.write().await.children.get_mut("done").expect("record").handle =
        Some(tokio::spawn(std::future::pending()));

    let _ = controller.stop_by_user("done").await.expect("close");

    let finished = controller.take_finished_agents(8);
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].summary.as_deref(), Some("report of done"));
    assert!(!finished[0].termination_requested, "it finished by itself");

    let _ = controller.stop_by_user("done").await.expect("close again");
    assert!(controller.take_finished_agents(8).is_empty(), "delivered once");
}

#[tokio::test]
async fn removing_an_agent_after_its_result_was_delivered_does_not_repeat_it() {
    let (_temp, controller, _registry) = Box::pin(fixture(&[("done", SubagentStatus::Completed)])).await;
    controller.publish_finished_agent("done").await;
    assert_eq!(controller.take_finished_agents(8).len(), 1);
    controller.state.write().await.children.get_mut("done").expect("record").handle =
        Some(tokio::spawn(std::future::pending()));

    let _ = controller.stop_by_user("done").await.expect("close");
    assert!(controller.take_finished_agents(8).is_empty());
}

#[tokio::test]
async fn the_registry_lets_the_parent_repeat_a_wait_until_it_has_read_everything() {
    let (_temp, controller, registry) = Box::pin(fixture(&[("a", SubagentStatus::Running)])).await;
    registry.allow_all_tools().await.expect("test policy");
    let call = json!({"action": "wait", "ids": ["a"], "timeout_ms": 1});
    for round in 0..8 {
        let response = registry.execute_tool(tools::AGENT, call.clone()).await.expect("wait");
        assert_eq!(response["pending_ids"], json!(["a"]), "round {round}: {response}");
    }
    assert!(registry.agent_wait_has_news(&call).await);
    controller.state.write().await.children.get_mut("a").expect("record").status = SubagentStatus::Completed;
    let _ = wait_on(&registry, &["a"], 50).await;
    assert!(!registry.agent_wait_has_news(&call).await, "nothing is left to collect");
    assert!(!registry.agent_wait_has_news(&json!({"action": "close", "id": "a"})).await);
}
