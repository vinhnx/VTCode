//! Goals whose work runs in delegated agents or background commands.

use super::*;
use crate::agent::runloop::unified::turn::session::slash_commands::GOAL_AUTO_CONTINUE_PREFIX;
use crate::agent::runloop::unified::turn::session_loop::{
    BACKGROUND_COMPLETION_CONTINUATION_PROMPT_PREFIX, MONITOR_CONTINUATION_PROMPT_PREFIX,
};

/// Four agents finished one by one, and the third short acknowledgement paused
/// the goal before the last result arrived.
#[tokio::test]
async fn background_news_neither_extends_nor_ends_a_stall_streak() {
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    let activation = tracker.lock().await.active_activation_id();
    let (agent, monitor) = (BACKGROUND_COMPLETION_CONTINUATION_PROMPT_PREFIX, MONITOR_CONTINUATION_PROMPT_PREFIX);
    // (input, reply, used tools, streak afterwards)
    for (index, (input, text, used_tools, streak)) in [
        (agent, "1 of 4 done.", false, 0),
        (agent, "2 of 4 done.", false, 0),
        (monitor, "3 of 4 done.", false, 0),
        (agent, "4 of 4 done.", false, 0),
        (GOAL_AUTO_CONTINUE_PREFIX, "Next I will merge them.", false, 1),
        (agent, "One more result.", false, 1),
        (GOAL_AUTO_CONTINUE_PREFIX, "Merging comes next.", false, 2),
        // A turn that worked is judged whatever started it.
        (agent, "The merge remains.", true, 1),
        (agent, "The merge remains.", true, 2),
        (agent, "The merge remains.", true, 3),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = GoalReply::new(Some(text.into()), None, used_tools);
        let end = GoalTurnEnd::new(GoalTurn::new(activation, input), Some(&reply), false, None);
        let boundary =
            settle_goal_turn(&tracker, &SessionStats::default(), &mut AnsiRenderer::stdout(), None, end).await;
        assert_eq!(tracker.lock().await.stall_turns(), streak, "turn {index}");
        assert_eq!(boundary.stopped, streak == 3, "turn {index}");
    }
}

/// Asking again cannot speed an agent up. Its result starts the next turn.
#[tokio::test]
async fn a_goal_that_only_waits_for_an_agent_idles_without_stalling() {
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    // (agent still running, used tools, counted as a turn without progress, continues)
    for (held, used_tools, streak, continues) in
        [(true, false, 0, false), (true, true, 1, true), (false, false, 1, true)]
    {
        tracker.lock().await.record_turn_residual(None);
        let activation = tracker.lock().await.active_activation_id();
        let mut stats = SessionStats::default();
        stats.turn_completion_held = held;
        let reply = GoalReply::new(Some("The review agent is still at work.".into()), None, used_tools);
        let end = turn_end(activation, Some(&reply), false, true);
        let boundary = settle_goal_turn(&tracker, &stats, &mut AnsiRenderer::stdout(), None, end).await;
        let case = format!("held={held} used_tools={used_tools}");
        assert_eq!(tracker.lock().await.stall_turns(), streak, "{case}");

        let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
        let flow = run_goal_gate_tail(GoalGateTail {
            session_stats: &mut stats,
            runtime: &mut runtime,
            tool_registry: &registry,
            goal_tracker: &tracker,
            goal_at_turn_end: boundary.active,
            goal_reply: &reply,
            vt_cfg: &None,
            outcome_result: &completed_turn(),
            ctrl_c_state: &Arc::new(CtrlCState::new()),
            turn_refused: false,
            incoming_exhausted: false,
        })
        .await
        .unwrap();
        assert_eq!(matches!(flow, CorrectiveFlow::GoalContinuation(_)), continues, "{case}");
        assert!(tracker.lock().await.is_active(), "{case}");

        // Once no agent is left, the waiting goal goes on without a result.
        let admitted = admit_pending_goal_continuation(PendingGoalAdmission {
            pending: &mut None,
            session_stats: &mut stats,
            can_resume: true,
            pending_approved_plan_execution_input: false,
            queued_inputs: &std::collections::VecDeque::new(),
            session: &headless_session(),
            tool_registry: &registry,
            goal_tracker: &tracker,
            runtime: &mut runtime,
            ctrl_c_state: &Arc::new(CtrlCState::new()),
            vt_cfg: None,
        })
        .await;
        assert_eq!(admitted.map(|(_, id)| id), activation.filter(|_| !continues), "{case}");
        assert_eq!(stats.goal_after_agents, None, "{case}");
    }
}
