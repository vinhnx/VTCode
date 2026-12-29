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
            goal_at_turn_end: GoalBoundary::default(),
            goal_reply: &GoalReply::default(),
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
            goal_at_turn_end: GoalBoundary::default(),
            goal_reply: &GoalReply::default(),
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

/// The harness re-prompted a model 32 times for the same open step, although
/// every reply said the same thing.
#[tokio::test]
async fn tracker_turns_that_repeat_themselves_hand_over_to_the_user() {
    use crate::agent::runloop::unified::turn::session_loop::BACKGROUND_COMPLETION_CONTINUATION_PROMPT_PREFIX;
    use crate::agent::runloop::unified::turn::tool_outcomes::helpers::TRACKER_CONTINUE_FOLLOW_UP_PREFIX;
    const SAME: &str = "The header patch remains.";
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    registry.allow_all_tools().await.unwrap();
    registry.begin_tracker_request(true);
    let tracker = |args| registry.execute_tool("task_tracker", args);
    tracker(serde_json::json!({"action": "create", "title": "Header", "items": ["Patch", "Test"]}))
        .await
        .unwrap();
    let completed = RunLoopTurnLoopResult::Completed { plan_approved_execution_pending: false };
    let blocked = RunLoopTurnLoopResult::Blocked {
        reason: Some(
            "Turn ended with a recovery fallback; the requested work was not confirmed. The current plan and task state were retained.".into(),
        ),
    };
    let mut stats = SessionStats::default();
    let mut unlimited = VTCodeConfig::default();
    unlimited.agent.harness.continuation.goal_stall_turns = 0;
    let (automatic, user) = (TRACKER_CONTINUE_FOLLOW_UP_PREFIX, "continue");
    let agent = BACKGROUND_COMPLETION_CONTINUATION_PROMPT_PREFIX;
    // (input, reply, used tools, outcome, complete a step first, stall guard on, queues)
    for (index, (input, reply, used_tools, outcome, progress, guarded, queues)) in [
        (user, SAME, true, &completed, false, true, true),
        (automatic, SAME, true, &completed, false, true, true),
        (automatic, "Waiting on the build.", true, &completed, false, true, true),
        (automatic, SAME, true, &completed, false, true, true),
        (automatic, SAME, true, &blocked, false, true, true),
        (automatic, SAME, true, &completed, false, true, true),
        (automatic, SAME, true, &completed, false, true, true),
        (automatic, SAME, true, &completed, false, true, false),
        (automatic, SAME, true, &completed, false, false, true),
        (automatic, SAME, true, &completed, true, true, true),
        (automatic, SAME, true, &completed, false, true, true),
        (automatic, SAME, true, &completed, false, true, false),
        (user, SAME, true, &completed, false, true, true),
        // Without a tool call, new wording is not progress.
        (automatic, "I will patch the header next.", false, &completed, false, true, true),
        (automatic, "Next up: the header patch.", false, &completed, false, true, true),
        (automatic, "Patched it: header done.", true, &completed, false, true, true),
        (automatic, "Starting on the header.", false, &completed, false, true, true),
        (automatic, "The header is up next.", false, &completed, false, true, true),
        (automatic, "Let me get to the header.", false, &completed, false, true, false),
        (user, SAME, true, &completed, false, true, true),
        // News from a finished agent is not judged, and does not start over.
        (agent, "1 of 4 done.", false, &completed, false, true, true),
        (agent, "2 of 4 done.", false, &completed, false, true, true),
        (agent, "3 of 4 done.", false, &completed, false, true, true),
        (automatic, "I will patch the header next.", false, &completed, false, true, true),
        (automatic, "Next up: the header patch.", false, &completed, false, true, true),
        (agent, "4 of 4 done.", false, &completed, false, true, true),
        (automatic, "Starting on the header.", false, &completed, false, true, false),
    ]
    .into_iter()
    .enumerate()
    {
        if progress {
            tracker(serde_json::json!({"action": "update", "index": 1, "status": "completed"}))
                .await
                .unwrap();
        }
        let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
        Arc::make_mut(&mut runtime.state.messages).push(vtcode_core::llm::provider::Message::assistant(reply.into()));
        run_corrective_gate(CorrectiveGate {
            session_stats: &mut stats,
            runtime: &mut runtime,
            renderer: &mut AnsiRenderer::stdout(),
            tool_registry: &registry,
            plan_session: &PlanningWorkflowSessionState::default(),
            goal_tracker: &noop_goal_tracker(),
            goal_at_turn_end: GoalBoundary::default(),
            goal_reply: &GoalReply::new(Some(reply.into()), None, used_tools),
            vt_cfg: &(!guarded).then(|| unlimited.clone()),
            outcome_result: outcome,
            ctrl_c_state: &Arc::new(CtrlCState::new()),
            next_turn_input: input,
            turn_refused: false,
            refused_turn_rolled_back: false,
            session_end_reason: SessionEndReason::Completed,
        })
        .await
        .unwrap();
        assert_eq!(runtime.has_pending_follow_up_inputs(), queues, "turn {index}");
    }

    // A turn that only waits for an agent leaves the next one to its result.
    for (used_tools, queues) in [(false, false), (true, true)] {
        let mut stats = SessionStats::default();
        stats.turn_completion_held = true;
        let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
        run_corrective_gate(CorrectiveGate {
            session_stats: &mut stats,
            runtime: &mut runtime,
            renderer: &mut AnsiRenderer::stdout(),
            tool_registry: &registry,
            plan_session: &PlanningWorkflowSessionState::default(),
            goal_tracker: &noop_goal_tracker(),
            goal_at_turn_end: GoalBoundary::default(),
            goal_reply: &GoalReply::new(Some("The agent is still at work.".into()), None, used_tools),
            vt_cfg: &None,
            outcome_result: &completed,
            ctrl_c_state: &Arc::new(CtrlCState::new()),
            next_turn_input: automatic,
            turn_refused: false,
            refused_turn_rolled_back: false,
            session_end_reason: SessionEndReason::Completed,
        })
        .await
        .unwrap();
        assert_eq!(runtime.has_pending_follow_up_inputs(), queues, "used_tools={used_tools}");
        assert_eq!(stats.tracker_residual_turns(), u8::from(used_tools));
    }
}

fn noop_goal_tracker() -> SharedGoalTracker {
    Arc::new(tokio::sync::Mutex::new(vtcode_memory::GoalTracker::new(
        std::env::temp_dir().join("vtcode-goal-test-noop"),
    )))
}
