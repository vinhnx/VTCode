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

fn noop_goal_tracker() -> SharedGoalTracker {
    Arc::new(tokio::sync::Mutex::new(vtcode_memory::GoalTracker::new(
        std::env::temp_dir().join("vtcode-goal-test-noop"),
    )))
}
