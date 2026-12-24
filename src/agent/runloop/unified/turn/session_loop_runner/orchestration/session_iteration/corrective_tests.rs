use super::*;
use vtcode_core::core::agent::session::AgentSessionState;

#[test]
fn planning_budget_stop_includes_runtime_block_reason() {
    assert!(planning_budget_exhausted(false, Some("Tool loop budget exhausted (60/60).")));
    assert!(planning_budget_exhausted(false, Some("Tool wall-clock budget exhausted for this turn (600s).")));
    assert!(planning_budget_exhausted(true, None));
    assert!(!planning_budget_exhausted(false, Some("Turn ended with a recovery fallback")));
    assert!(!planning_budget_exhausted(false, None));
}

#[tokio::test]
async fn budget_stop_does_not_queue_a_corrective_follow_up() {
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;
    for (reason, should_queue) in [
        (
            "Tool loop budget exhausted (60/60). Changes remain unverified; no additional verifier was scheduled.",
            false,
        ),
        ("Tool wall-clock budget exhausted for this turn (600s).", false),
        ("Tool loop budget exhausted before a final response.", false),
        (
            "Turn ended with a recovery fallback; the requested work was not confirmed. The current plan and task state were retained.",
            true,
        ),
    ] {
        let mut stats = SessionStats::default();
        let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
        let mut renderer = AnsiRenderer::stdout();
        let plan = PlanningWorkflowSessionState::default();
        let outcome = RunLoopTurnLoopResult::Blocked { reason: Some(reason.into()) };
        let ctrl_c = Arc::new(CtrlCState::new());
        let goal_tracker = noop_goal_tracker();
        let flow = run_corrective_gate(CorrectiveGate {
            session_stats: &mut stats,
            runtime: &mut runtime,
            renderer: &mut renderer,
            tool_registry: &registry,
            plan_session: &plan,
            goal_tracker: &goal_tracker,
            goal_at_turn_end: None,
            goal_final_text: None,
            vt_cfg: &None,
            outcome_result: &outcome,
            ctrl_c_state: &ctrl_c,
            next_turn_input: "original request",
            turn_refused: false,
            refused_turn_rolled_back: false,
            session_end_reason: SessionEndReason::Completed,
        })
        .await
        .unwrap();
        assert_eq!(runtime.has_pending_follow_up_inputs(), should_queue, "{reason}");
        assert_eq!(matches!(flow, CorrectiveFlow::ContinueLoop), should_queue, "{reason}");
        if !should_queue {
            runtime.try_queue_follow_up_input("continue".into()).unwrap();
            assert_eq!(runtime.run_until_idle().as_deref(), Some("continue"));
        }
    }
}

#[test]
fn a_plan_left_for_the_user_stops_automatic_continuation() {
    let completed = RunLoopTurnLoopResult::Completed { plan_approved_execution_pending: false };
    let ctrl_c = Arc::new(CtrlCState::new());
    let mut stats = SessionStats::default();
    assert!(auto_continue_kill_switch(&completed, &ctrl_c, None, &stats));
    stats.set_plan_left_for_user(true);
    assert!(!auto_continue_kill_switch(&completed, &ctrl_c, None, &stats));
}

/// Rejected tool arguments earn one corrective turn, but not one that takes up
/// work the user has just declined.
#[tokio::test]
async fn a_plan_left_for_the_user_stops_the_corrective_turn() {
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;
    for plan_left in [false, true] {
        let mut stats = SessionStats::default();
        stats.preflight_recovery.synthesis();
        assert!(stats.preflight_recovery.corrective_pending());
        stats.set_plan_left_for_user(plan_left);
        let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
        let flow = run_corrective_gate(CorrectiveGate {
            session_stats: &mut stats,
            runtime: &mut runtime,
            renderer: &mut AnsiRenderer::stdout(),
            tool_registry: &registry,
            plan_session: &PlanningWorkflowSessionState::default(),
            goal_tracker: &noop_goal_tracker(),
            goal_at_turn_end: None,
            goal_final_text: None,
            vt_cfg: &None,
            outcome_result: &RunLoopTurnLoopResult::Completed { plan_approved_execution_pending: false },
            ctrl_c_state: &Arc::new(CtrlCState::new()),
            next_turn_input: "original request",
            turn_refused: false,
            refused_turn_rolled_back: false,
            session_end_reason: SessionEndReason::Completed,
        })
        .await
        .unwrap();
        assert_eq!(runtime.has_pending_follow_up_inputs(), !plan_left);
        assert_eq!(matches!(flow, CorrectiveFlow::ContinueLoop), !plan_left);
    }
}

fn noop_goal_tracker() -> SharedGoalTracker {
    Arc::new(tokio::sync::Mutex::new(vtcode_memory::GoalTracker::new(
        std::env::temp_dir().join("vtcode-goal-test-noop"),
    )))
}
