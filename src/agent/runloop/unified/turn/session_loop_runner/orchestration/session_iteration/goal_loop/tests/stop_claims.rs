//! Settlement of goal stop claims and what a stopped goal holds back.

use super::*;

/// Settle a goal turn that claims a blocker it met while tools were withheld.
async fn settle_tool_free_claim(tracker: &SharedGoalTracker, claim: &str, retry_allowed: bool) -> GoalBoundary {
    let activation = tracker.lock().await.active_activation_id();
    let turn = GoalTurn {
        activation,
        automatic: true,
        tools_withheld: true,
        ..GoalTurn::default()
    };
    let reply = final_reply(claim);
    let end = GoalTurnEnd {
        retry_allowed,
        ..GoalTurnEnd::new(turn, Some(&reply), false, None)
    };
    settle_goal_turn(tracker, &SessionStats::default(), &mut AnsiRenderer::stdout(), None, end).await
}

#[tokio::test]
async fn blocked_claim_without_tools_retries_until_it_stalls() {
    const CLAIM: &str = "GOAL BLOCKED: repository editing became unavailable this turn";
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    let activation = tracker.lock().await.active_activation_id();
    let retrying = GoalBoundary { active: activation, stopped: false };
    assert_eq!(settle_tool_free_claim(&tracker, CLAIM, true).await, retrying);
    assert_eq!(settle_tool_free_claim(&tracker, CLAIM, true).await, retrying);
    assert_eq!(settle_tool_free_claim(&tracker, CLAIM, true).await, GoalBoundary { active: None, stopped: true });
    assert_eq!(tracker.lock().await.status(), Some(vtcode_memory::GoalStatus::NoProgressPaused));
}

#[tokio::test]
async fn blocked_claim_without_tools_asks_the_user_when_no_retry_can_help() {
    for (claim, retry_allowed) in [
        ("GOAL BLOCKED: editing is unavailable", false),
        ("GOAL BLOCKED: need your decision on the color", true),
    ] {
        let (_dir, tracker) = active_goal_tracker("Ship it").await;
        let boundary = settle_tool_free_claim(&tracker, claim, retry_allowed).await;
        assert_eq!(boundary, GoalBoundary { active: None, stopped: true }, "{claim}");
        assert_eq!(tracker.lock().await.status(), Some(vtcode_memory::GoalStatus::Blocked), "{claim}");
    }
}

#[tokio::test]
async fn capped_reply_never_settles_a_claim_but_keeps_the_goal_going() {
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    let activation = tracker.lock().await.active_activation_id();
    let reply = GoalReply::new(None, Some("GOAL ACHIEVED: shipped".into()), true);
    let end = turn_end(activation, Some(&reply), false, true);
    let boundary = settle_goal_turn(&tracker, &SessionStats::default(), &mut AnsiRenderer::stdout(), None, end).await;
    assert_eq!(boundary, GoalBoundary { active: activation, stopped: false });
    assert_eq!(tracker.lock().await.stall_turns(), 1, "the capped text still counts toward the stall guard");
}

#[test]
fn a_goal_steered_into_an_automatic_turn_rebinds_it_to_the_user() {
    let (old, new) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
    let admitted = GoalTurn {
        activation: Some(old),
        automatic: true,
        ..GoalTurn::default()
    };
    let mut goal = TurnGoal::default();
    goal.bind(Some(old));
    assert!(admitted.finished(goal).automatic);
    goal.bind(Some(new));
    goal.note_reply(true);
    let finished = admitted.finished(goal);
    assert_eq!((finished.activation, finished.automatic, finished.tools_withheld), (Some(new), false, true));
}

/// Open tracker steps queue work after an ordinary turn, but must not carry on
/// past the question a blocked goal just raised.
#[tokio::test]
async fn a_goal_that_stops_also_stops_tracker_work() {
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
    registry.allow_all_tools().await.unwrap();
    registry.begin_tracker_request(true);
    registry
        .execute_tool("task_tracker", serde_json::json!({"action": "create", "title": "Header", "items": ["Patch"]}))
        .await
        .unwrap();
    for (reply, queues) in [
        ("The header patch remains.", true),
        ("GOAL BLOCKED: pick a color", false),
    ] {
        let (_dir, goal_tracker) = active_goal_tracker("Ship it").await;
        let mut stats = SessionStats::default();
        let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
        Arc::make_mut(&mut runtime.state.messages).push(vtcode_core::llm::provider::Message::assistant(reply.into()));
        let mut renderer = AnsiRenderer::stdout();
        let goal_at_turn_end = settle_test_goal(&goal_tracker, &stats, &mut renderer, None, Some(reply)).await;
        run_corrective_gate(CorrectiveGate {
            session_stats: &mut stats,
            runtime: &mut runtime,
            renderer: &mut renderer,
            tool_registry: &registry,
            plan_session: &PlanningWorkflowSessionState::default(),
            goal_tracker: &goal_tracker,
            goal_at_turn_end,
            goal_reply: &final_reply(reply),
            vt_cfg: &None,
            outcome_result: &completed_turn(),
            ctrl_c_state: &Arc::new(CtrlCState::new()),
            next_turn_input: "",
            turn_refused: false,
            refused_turn_rolled_back: false,
            session_end_reason: SessionEndReason::Completed,
        })
        .await
        .unwrap();
        assert_eq!(runtime.has_pending_follow_up_inputs(), queues, "{reply}");
    }
}

/// `update_goal` and `/goal pause` stop the goal before settlement runs.
#[tokio::test]
async fn a_goal_stopped_during_its_turn_holds_back_automatic_work() {
    for (bound, cleared, stopped) in [(true, false, true), (false, false, false), (true, true, false)] {
        let (_dir, tracker) = active_goal_tracker("Ship it").await;
        let activation = tracker.lock().await.active_activation_id().filter(|_| bound);
        {
            let mut tracker = tracker.lock().await;
            assert!(tracker.pause_with_message(GoalPauseReason::ModelBlocked, "need a key".into()));
            if cleared {
                tracker.clear();
            }
        }
        let end = turn_end(activation, None, false, true);
        let boundary =
            settle_goal_turn(&tracker, &SessionStats::default(), &mut AnsiRenderer::stdout(), None, end).await;
        assert_eq!(boundary, GoalBoundary { active: None, stopped }, "bound={bound} cleared={cleared}");
    }
}

#[tokio::test]
async fn reworded_replies_without_tool_calls_still_stall_the_goal() {
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    let activation = tracker.lock().await.active_activation_id();
    for (text, used_tools, stopped) in [
        ("I will start on the parser.", false, false),
        ("The parser compiles.", true, false),
        ("Next I will test it.", false, false),
        ("Testing comes next.", false, false),
        ("Let me run the tests.", false, true),
    ] {
        let reply = GoalReply::new(Some(text.into()), None, used_tools);
        let end = turn_end(activation, Some(&reply), false, true);
        let boundary =
            settle_goal_turn(&tracker, &SessionStats::default(), &mut AnsiRenderer::stdout(), None, end).await;
        assert_eq!(boundary.stopped, stopped, "{text}");
    }
    assert_eq!(tracker.lock().await.status(), Some(vtcode_memory::GoalStatus::NoProgressPaused));
}
