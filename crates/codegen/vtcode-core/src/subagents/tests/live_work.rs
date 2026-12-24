use super::*;

async fn controller(temp: &TempDir) -> SubagentController {
    SubagentController::new(test_controller_config(temp.path().to_path_buf(), VTCodeConfig::default()))
        .await
        .expect("controller")
}

fn explorer() -> SubagentSpec {
    vtcode_config::builtin_subagents()
        .into_iter()
        .find(|spec| spec.name == "explorer")
        .expect("explorer")
}

#[tokio::test]
async fn live_work_counts_foreground_background_and_nested_agents() {
    let temp = TempDir::new().expect("tempdir");
    let spec = explorer();
    let parent = controller(&temp).await;
    assert_eq!(parent.live_work().await, LiveWork::default());

    let nested = Arc::new(controller(&temp).await);
    for (id, status) in [
        ("grandchild", SubagentStatus::Running),
        ("done-grandchild", SubagentStatus::Completed),
    ] {
        let record = test_child_record(id, id, "nested", &spec, status, 2, None);
        nested.state.write().await.children.insert(id.into(), record);
    }
    let foreground = test_child_record("fg", "fg", "parent-session", &spec, SubagentStatus::Queued, 1, None);
    let mut background = test_child_record("bg", "bg", "parent-session", &spec, SubagentStatus::Running, 1, None);
    background.background = true;
    // A finished child whose own child still runs.
    let finished =
        test_child_record("nested", "nested", "parent-session", &spec, SubagentStatus::Completed, 1, Some(nested));
    {
        let mut state = parent.state.write().await;
        state.children.insert("fg".into(), foreground);
        state.children.insert("bg".into(), background);
        state.children.insert("nested".into(), finished);
    }

    assert_eq!(parent.live_work().await.delegated_agents, 3);
}

#[tokio::test]
async fn live_work_lists_only_active_managed_subprocesses() {
    let temp = TempDir::new().expect("tempdir");
    let parent = controller(&temp).await;
    let spec = explorer();
    for (id, status) in [
        ("running", BackgroundSubprocessStatus::Running),
        ("stopped", BackgroundSubprocessStatus::Stopped),
        ("failed", BackgroundSubprocessStatus::Error),
    ] {
        let record = test_background_record(&spec, id, status, true, &format!("exec-{id}"));
        parent.state.write().await.background_children.insert(id.into(), record);
    }

    assert_eq!(parent.live_work().await.managed_exec_sessions, vec!["exec-running".to_string()]);
}
