use super::*;
use crate::config::constants::tools;

fn allowlist(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

#[tokio::test]
async fn registry_full_auto_allowlist_syncs_into_child_tool_ceiling() {
    // Regression: `agent` bypasses the full-auto allow-list, so every
    // delegation call must refresh the child ceiling from the registry's
    // live allow-list; otherwise a child could outgrow its parent.
    let temp = TempDir::new().expect("tempdir");
    let controller = Arc::new(
        SubagentController::new(test_controller_config(temp.path().to_path_buf(), VTCodeConfig::default()))
            .await
            .expect("controller"),
    );
    let registry = crate::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    registry.set_subagent_controller(Arc::clone(&controller));
    let wait = || registry.agent_executor(serde_json::json!({ "action": "wait", "ids": [], "timeout_ms": 1 }));

    drop(wait().await);
    assert!(!controller.parent_tool_ceiling().await.is_active(), "no allow-list, no ceiling");

    registry
        .enable_full_auto_permission(&allowlist(&[tools::EXEC_COMMAND, tools::CODE_SEARCH]))
        .await;
    drop(wait().await);
    let ceiling = controller.parent_tool_ceiling().await;
    assert!(ceiling.permits(tools::EXEC_COMMAND));
    assert!(!ceiling.permits(tools::APPLY_PATCH), "non-allow-listed tool must be capped");

    registry.enable_full_auto_permission(&allowlist(&[tools::WILDCARD_ALL])).await;
    drop(wait().await);
    assert!(
        !controller.parent_tool_ceiling().await.is_active(),
        "a wildcard allow-list is unrestricted, not a snapshot of today's catalog"
    );

    registry.enable_full_auto_permission(&allowlist(&[tools::EXEC_COMMAND])).await;
    drop(wait().await);
    registry.disable_full_auto_permission().await;
    drop(wait().await);
    assert!(!controller.parent_tool_ceiling().await.is_active(), "disabling full-auto lifts the ceiling");
}

#[tokio::test]
async fn background_subprocess_fails_closed_under_parent_tool_ceiling() {
    // A managed background subprocess cannot inherit the ceiling, so it is
    // refused while one is active instead of escaping the allow-list.
    let temp = TempDir::new().expect("tempdir");
    write_test_background_subagent(temp.path());
    let mut cfg = VTCodeConfig::default();
    cfg.subagents.background.enabled = true;
    let controller = SubagentController::new(test_controller_config(temp.path().to_path_buf(), cfg))
        .await
        .expect("controller");
    controller.set_turn_delegation_hints_from_input("delegate this task").await;
    controller
        .set_primary_agent_tool_ceiling(Some(allowlist(&[tools::EXEC_COMMAND])))
        .await;

    let err = controller
        .spawn_background_subprocess(SpawnBackgroundSubprocessRequest {
            agent_type: Some("background-demo".to_string()),
            ..SpawnBackgroundSubprocessRequest::default()
        })
        .await
        .expect_err("background launch must fail closed under a ceiling");
    assert!(err.to_string().contains("full-auto allow-list"), "unexpected error: {err}");
}

#[tokio::test]
async fn matrix_tool_calls_sync_the_child_tool_ceiling() {
    // Matrix workers are delegated children; a coordinator that never calls
    // `agent` must still refresh the ceiling before `matrix` starts workers.
    let temp = TempDir::new().expect("tempdir");
    let controller = Arc::new(
        SubagentController::new(test_controller_config(temp.path().to_path_buf(), VTCodeConfig::default()))
            .await
            .expect("controller"),
    );
    let registry = crate::tools::registry::ToolRegistry::new(temp.path().to_path_buf()).await;
    registry.set_subagent_controller(Arc::clone(&controller));
    registry.set_matrix_coordinator(true);
    registry.enable_full_auto_permission(&allowlist(&[tools::CODE_SEARCH])).await;

    drop(registry.matrix_executor(serde_json::json!({ "action": "status" })).await);

    let ceiling = controller.parent_tool_ceiling().await;
    assert!(ceiling.permits(tools::CODE_SEARCH));
    assert!(!ceiling.permits(tools::EXEC_COMMAND), "matrix must sync the registry allow-list");
}
