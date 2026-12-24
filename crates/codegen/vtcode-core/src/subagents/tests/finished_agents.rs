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
