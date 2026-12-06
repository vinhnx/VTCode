use super::*;

/// Adversarial counterpart of `test_prevalidated_runloop_execution_admits_safety_once`:
/// a call that reaches the pipeline WITHOUT runloop validation
/// (`prevalidated == false`, no runloop safety validator) and with
/// confirmations skipped (full-auto) must still be admitted by the safety
/// gateway, exactly once per call. A regression that let `prevalidated` or a
/// missing validator skip the registry's own check would let the third call
/// through; a double admission would already deny the second.
#[tokio::test]
async fn test_unvalidated_full_auto_call_is_safety_admitted_once_by_registry() {
    let mut test_ctx = TestContext::new().await;
    let mut registry = test_ctx.registry;
    // TestContext drops its TempDir, so re-create the workspace for fixtures.
    std::fs::create_dir_all(&test_ctx.workspace).expect("recreate workspace");
    // Distinct paths keep the result cache and repeat guards out of the way.
    let read_paths: Vec<_> = (0..3)
        .map(|index| {
            let path = test_ctx.workspace.join(format!("admission_{index}.txt"));
            std::fs::write(&path, format!("fixture {index}")).expect("write fixture");
            path
        })
        .collect();

    let gateway = registry.safety_gateway();
    gateway.set_rate_limits(2, Some(2));
    gateway.start_turn();

    let permission_cache_arc = Arc::new(tokio::sync::RwLock::new(ToolPermissionCache::new()));
    let result_cache = Arc::new(tokio::sync::RwLock::new(ToolResultCache::new(10)));
    let decision_ledger = Arc::new(tokio::sync::RwLock::new(DecisionTracker::new()));
    let mut session_stats = crate::agent::runloop::unified::state::SessionStats::default();
    let mut plan_session =
        crate::agent::runloop::unified::planning_workflow_state::PlanningWorkflowSessionState::default();
    let mut mcp_panel = crate::agent::runloop::mcp_events::McpPanelState::new(10, true);
    let approval_recorder = test_ctx.approval_recorder;
    let traj = TrajectoryLogger::new(&test_ctx.workspace);
    let tools = Arc::new(tokio::sync::RwLock::new(Vec::new()));

    let mut harness_state = build_harness_state();
    let mut ctx = crate::agent::runloop::unified::run_loop_context::RunLoopContext::new(
        &mut test_ctx.renderer,
        &test_ctx.handle,
        &mut registry,
        &tools,
        &result_cache,
        &permission_cache_arc,
        &test_ctx.permissions_state,
        &decision_ledger,
        &mut session_stats,
        &mut plan_session,
        &mut mcp_panel,
        &approval_recorder,
        &mut test_ctx.session,
        // No runloop safety validator: the registry must run the gateway.
        None,
        &traj,
        &mut harness_state,
        None,
    );

    let ctrl_c_state = Arc::new(CtrlCState::new());
    let ctrl_c_notify = Arc::new(Notify::new());
    let mut statuses = Vec::with_capacity(read_paths.len());
    for (index, path) in read_paths.iter().enumerate() {
        let call = vtcode_core::llm::provider::ToolCall::function(
            format!("call_unvalidated_{index}"),
            tools::READ_FILE.to_string(),
            json!({ "path": path }).to_string(),
        );
        // skip_confirmations = true (full-auto), prevalidated = false.
        let outcome = run_tool_call(&mut ctx, &call, &ctrl_c_state, &ctrl_c_notify, None, None, true, None, 0, false)
            .await
            .expect("run_tool_call must run");
        statuses.push(outcome.status);
    }

    for (index, status) in statuses.iter().take(2).enumerate() {
        assert!(
            matches!(status, ToolExecutionStatus::Success { .. }),
            "call {index} fits the two-call window and must be admitted once: {status:?}"
        );
    }
    match &statuses[2] {
        ToolExecutionStatus::Failure { error } => {
            let message = error.to_string().to_ascii_lowercase();
            assert!(message.contains("rate limit"), "third call must be denied by the gateway rate limit: {error}");
        }
        other => panic!("third unvalidated call must be denied by the registry safety check, got: {other:?}"),
    }
}
