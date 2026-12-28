use std::sync::Arc;

use vtcode_core::core::agent::runtime::AgentRuntime;
use vtcode_core::core::agent::session::AgentSessionState;
use vtcode_core::hooks::SessionEndReason;
use vtcode_core::tools::ToolRegistry;
use vtcode_memory::GoalPauseReason;
use vtcode_tui_runtime::utils::ansi::AnsiRenderer;

use super::super::corrective::{CorrectiveFlow, CorrectiveGate, run_corrective_gate};
use super::*;
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::planning_workflow_state::PlanningWorkflowSessionState;
use crate::agent::runloop::unified::state::{CtrlCState, SessionStats};
use crate::agent::runloop::unified::turn::context::TurnLoopResult as RunLoopTurnLoopResult;
use crate::agent::runloop::unified::turn::session::slash_commands::{SharedGoalTracker, TURN_STOP_PAUSE_MESSAGE};
use crate::agent::runloop::unified::turn::turn_processing::test_support::TestTurnProcessingBacking;

fn noop_goal_tracker() -> SharedGoalTracker {
    Arc::new(tokio::sync::Mutex::new(GoalTracker::new(std::env::temp_dir().join("vtcode-goal-test-noop"))))
}

/// Turn end with the default `[agent.harness.continuation]` goal limits.
fn turn_end(
    activation: Option<uuid::Uuid>,
    final_text: Option<&str>,
    interrupted: bool,
    automatic: bool,
) -> GoalTurnEnd<'_> {
    GoalTurnEnd::new(GoalTurn { activation, automatic }, final_text, interrupted, None)
}

async fn settle_test_goal(
    tracker: &SharedGoalTracker,
    stats: &SessionStats,
    renderer: &mut AnsiRenderer,
    emitter: Option<&HarnessEventEmitter>,
    response: Option<&str>,
) -> Option<uuid::Uuid> {
    let activation_id = tracker.lock().await.active_activation_id();
    settle_goal_turn(tracker, stats, renderer, emitter, turn_end(activation_id, response, false, false)).await
}

async fn settle_test_interrupted_goal(
    tracker: &SharedGoalTracker,
    stats: &SessionStats,
    renderer: &mut AnsiRenderer,
    emitter: Option<&HarnessEventEmitter>,
) -> Option<uuid::Uuid> {
    let activation_id = tracker.lock().await.active_activation_id();
    let end = turn_end(activation_id, Some("GOAL ACHIEVED: should be ignored"), true, true);
    settle_goal_turn(tracker, stats, renderer, emitter, end).await
}

async fn active_goal_tracker(objective: &str) -> (tempfile::TempDir, SharedGoalTracker) {
    let dir = tempfile::tempdir().unwrap();
    let tracker = GoalTracker::new(dir.path().join("session-1"));
    let handle = Arc::new(tokio::sync::Mutex::new(tracker));
    handle
        .lock()
        .await
        .create_goal("goal-1".into(), objective.into(), None, 0, "2026-01-01T00:00:00Z".into());
    (dir, handle)
}

#[tokio::test]
async fn active_goal_queues_continue_after_completed_turn() {
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;
    let mut stats = SessionStats::default();
    let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
    let mut renderer = AnsiRenderer::stdout();
    let plan = PlanningWorkflowSessionState::default();
    let outcome = RunLoopTurnLoopResult::Completed { plan_approved_execution_pending: false };
    let ctrl_c = Arc::new(CtrlCState::new());
    let objective = "Ship the release\nPreserve the literal \"GOAL ACHIEVED:\" in the examples.";
    let (goal_dir, goal_tracker) = active_goal_tracker(objective).await;
    let history_len = runtime.state.messages.len();

    let events_path = goal_dir.path().join("events.jsonl");
    let emitter = HarnessEventEmitter::new(events_path.clone()).unwrap();
    let goal_at_turn_end = settle_test_goal(&goal_tracker, &stats, &mut renderer, Some(&emitter), None).await;
    let flow = run_corrective_gate(CorrectiveGate {
        session_stats: &mut stats,
        runtime: &mut runtime,
        renderer: &mut renderer,
        tool_registry: &registry,
        plan_session: &plan,
        goal_tracker: &goal_tracker,
        goal_at_turn_end,
        goal_final_text: Some("One required step remains."),
        vt_cfg: &None,
        outcome_result: &outcome,
        ctrl_c_state: &ctrl_c,
        next_turn_input: "",
        turn_refused: false,
        refused_turn_rolled_back: false,
        session_end_reason: SessionEndReason::Completed,
    })
    .await
    .unwrap();

    let CorrectiveFlow::GoalContinuation(id) = flow else {
        panic!("expected a goal continuation");
    };
    assert_eq!(goal_tracker.lock().await.auto_continue_turns(), 0);
    assert_eq!(runtime.state.messages.len(), history_len);
    let queued = prepare_goal_continuation(&goal_tracker, id, &mut runtime, &ctrl_c, 2)
        .await
        .unwrap();
    assert_eq!(goal_tracker.lock().await.auto_continue_turns(), 0);
    assert_eq!(runtime.state.messages.len(), history_len + 1);
    assert!(queued.contains(objective), "follow-up must carry the objective: {queued}");
    assert!(
        goal_dir.path().join("session-1").join("goal").join("goal.json").exists(),
        "turn boundary must persist the snapshot"
    );
    let log = std::fs::read_to_string(&events_path).unwrap();
    assert!(log.contains("\"goal.updated\""), "active goal must emit per turn: {log}");
    assert!(log.contains("Ship the release"), "emitted snapshot must carry the objective");
}

async fn goal_gate_queues(
    registry: &ToolRegistry,
    goal_tracker: &SharedGoalTracker,
    outcome: RunLoopTurnLoopResult,
    next_input: &str,
    refused: bool,
    seed_pending: bool,
) -> (bool, bool) {
    let mut stats = SessionStats::default();
    let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
    if seed_pending {
        runtime
            .try_queue_synthetic_follow_up_input("already queued".to_string())
            .unwrap();
    }
    let mut renderer = AnsiRenderer::stdout();
    let plan = PlanningWorkflowSessionState::default();
    let ctrl_c = Arc::new(CtrlCState::new());
    let goal_at_turn_end = settle_test_goal(goal_tracker, &stats, &mut renderer, None, None).await;
    let flow = run_corrective_gate(CorrectiveGate {
        session_stats: &mut stats,
        runtime: &mut runtime,
        renderer: &mut renderer,
        tool_registry: registry,
        plan_session: &plan,
        goal_tracker,
        goal_at_turn_end,
        goal_final_text: Some("One required step remains."),
        vt_cfg: &None,
        outcome_result: &outcome,
        ctrl_c_state: &ctrl_c,
        next_turn_input: next_input,
        turn_refused: refused,
        refused_turn_rolled_back: false,
        session_end_reason: SessionEndReason::Completed,
    })
    .await
    .unwrap();
    if let CorrectiveFlow::GoalContinuation(id) = flow {
        let admitted = prepare_goal_continuation(goal_tracker, id, &mut runtime, &ctrl_c, u8::MAX)
            .await
            .is_some();
        (true, admitted)
    } else {
        (matches!(flow, CorrectiveFlow::ContinueLoop), runtime.has_pending_follow_up_inputs())
    }
}

fn completed_turn() -> RunLoopTurnLoopResult {
    RunLoopTurnLoopResult::Completed { plan_approved_execution_pending: false }
}

#[tokio::test]
async fn inactive_goal_or_busy_thread_never_auto_continues() {
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;

    let noop = noop_goal_tracker();
    assert_eq!(
        goal_gate_queues(&registry, &noop, completed_turn(), "", false, false).await,
        (false, false),
        "no goal must idle"
    );

    let (_dir, paused) = active_goal_tracker("Ship it").await;
    assert!(paused.lock().await.pause(GoalPauseReason::User));
    assert_eq!(
        goal_gate_queues(&registry, &paused, completed_turn(), "", false, false).await,
        (false, false),
        "paused goal must idle"
    );

    let (_dir, active) = active_goal_tracker("Ship it").await;
    let blocked = RunLoopTurnLoopResult::Blocked {
        reason: Some("Tool loop budget exhausted (60/60).".into()),
    };
    assert_eq!(
        goal_gate_queues(&registry, &active, blocked, "", false, false).await,
        (false, false),
        "budget stop must idle, never auto-continue"
    );
    assert_eq!(
        goal_gate_queues(&registry, &active, completed_turn(), "", true, false).await,
        (false, false),
        "refused turn must idle"
    );
}

#[tokio::test]
async fn active_goal_queues_despite_turn_input_but_idles_on_pending_queue() {
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;
    let (_dir, active) = active_goal_tracker("Ship it").await;

    // `next_turn_input` is the just-finished turn's own prompt, which is
    // non-empty for every user turn: it must never block auto-continue.
    assert_eq!(
        goal_gate_queues(&registry, &active, completed_turn(), "user typed this", false, false).await,
        (true, true),
        "non-empty turn input must still queue"
    );
    // A queued follow-up already waiting does block: the gate re-runs
    // after that turn, so idling here loses nothing.
    assert_eq!(
        goal_gate_queues(&registry, &active, completed_turn(), "", false, true).await,
        (false, true),
        "pending follow-up must idle with the queue intact"
    );
    assert_eq!(active.lock().await.auto_continue_turns(), 0, "preparation must leave the allowance untouched");
}

#[tokio::test]
async fn goal_token_budget_limits_and_idles_without_queueing() {
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;
    let mut stats = SessionStats::default();
    let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
    let mut renderer = AnsiRenderer::stdout();
    let plan = PlanningWorkflowSessionState::default();
    let outcome = completed_turn();
    let ctrl_c = Arc::new(CtrlCState::new());
    let (goal_dir, goal_tracker) = active_goal_tracker("Ship it").await;
    goal_tracker.lock().await.set_token_budget(Some(100));
    goal_tracker.lock().await.record_token_observation(500);
    let events_path = goal_dir.path().join("events.jsonl");
    let emitter = HarnessEventEmitter::new(events_path.clone()).unwrap();

    let goal_at_turn_end = settle_test_goal(&goal_tracker, &stats, &mut renderer, Some(&emitter), None).await;
    let flow = run_corrective_gate(CorrectiveGate {
        session_stats: &mut stats,
        runtime: &mut runtime,
        renderer: &mut renderer,
        tool_registry: &registry,
        plan_session: &plan,
        goal_tracker: &goal_tracker,
        goal_at_turn_end,
        goal_final_text: None,
        vt_cfg: &None,
        outcome_result: &outcome,
        ctrl_c_state: &ctrl_c,
        next_turn_input: "",
        turn_refused: false,
        refused_turn_rolled_back: false,
        session_end_reason: SessionEndReason::Completed,
    })
    .await
    .unwrap();

    assert!(matches!(flow, CorrectiveFlow::Proceed { .. }), "limited goal must idle");
    assert!(!runtime.has_pending_follow_up_inputs(), "limited goal must not queue");
    assert_eq!(goal_tracker.lock().await.status(), Some(vtcode_memory::GoalStatus::BudgetLimited));
    let log = std::fs::read_to_string(&events_path).unwrap();
    assert!(log.contains("budget_limited"), "limit must emit: {log}");
}

#[tokio::test]
async fn spent_goal_allowance_pauses_at_settlement_and_resume_restores_it() {
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;
    let max_turns = goal_cross_turn_turns(None);
    assert_eq!(max_turns, 12, "goal allowance is independent of the tracker's 32-turn cap");
    let (_dir, goal_tracker) = active_goal_tracker("Ship it").await;
    for _ in 0..max_turns {
        assert!(goal_tracker.lock().await.claim_auto_continue_turn(max_turns).is_some());
    }
    assert_eq!(goal_tracker.lock().await.claim_auto_continue_turn(max_turns), None, "counter must cap at max");

    let mut stats = SessionStats::default();
    let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
    let mut renderer = AnsiRenderer::stdout();
    let plan = PlanningWorkflowSessionState::default();
    let outcome = completed_turn();
    let ctrl_c = Arc::new(CtrlCState::new());

    let goal_at_turn_end = settle_test_goal(&goal_tracker, &stats, &mut renderer, None, None).await;
    let flow = run_corrective_gate(CorrectiveGate {
        session_stats: &mut stats,
        runtime: &mut runtime,
        renderer: &mut renderer,
        tool_registry: &registry,
        plan_session: &plan,
        goal_tracker: &goal_tracker,
        goal_at_turn_end,
        goal_final_text: Some("One required step remains."),
        vt_cfg: &None,
        outcome_result: &outcome,
        ctrl_c_state: &ctrl_c,
        next_turn_input: "",
        turn_refused: false,
        refused_turn_rolled_back: false,
        session_end_reason: SessionEndReason::Completed,
    })
    .await
    .unwrap();

    assert!(matches!(flow, CorrectiveFlow::Proceed { .. }), "exhausted budget must idle");
    assert!(!runtime.has_pending_follow_up_inputs(), "exhausted budget must not queue");
    assert!(goal_at_turn_end.is_none(), "a paused goal cannot authorize a continuation");
    {
        let guard = goal_tracker.lock().await;
        // Not left Active with a dead "type continue" hint: paused, resumable.
        assert_eq!(guard.status(), Some(vtcode_memory::GoalStatus::UserPaused));
        assert_eq!(guard.pause_message(), Some("Used all 12 automatic turns."));
    }
    assert!(goal_tracker.lock().await.resume());
    assert_eq!(goal_tracker.lock().await.auto_continue_turns(), 0, "resume grants a fresh allowance");
}

#[test]
fn goal_first_line_marker_matches_exact_first_line_only() {
    let achieved = |text| goal_first_line_marker(text, GOAL_ACHIEVED_MARKER);
    assert_eq!(achieved(Some("GOAL ACHIEVED: all widgets shipped")), Some("all widgets shipped"));
    assert_eq!(achieved(Some("\n\n  GOAL ACHIEVED: done\nmore detail")), Some("done"));
    assert_eq!(achieved(None), None);
    assert_eq!(achieved(Some("")), None);
    assert_eq!(achieved(Some("goal achieved: done")), None, "case-sensitive");
    assert_eq!(achieved(Some("Done.\nGOAL ACHIEVED: x")), None, "first line only");
    assert_eq!(achieved(Some("GOAL ACHIEVED")), None, "colon required");
    assert_eq!(achieved(Some("GOAL ACHIEVED:\nMore text")), None, "summary must be on the same line");
    assert_eq!(achieved(Some("I will write GOAL ACHIEVED: later")), None, "prefix, not contains");
    let blocked = |text| goal_first_line_marker(text, GOAL_BLOCKED_MARKER);
    assert_eq!(
        blocked(Some("GOAL BLOCKED: a human must run the visual pass")),
        Some("a human must run the visual pass")
    );
    assert_eq!(blocked(Some("GOAL ACHIEVED: done")), None, "markers do not cross-match");
    assert_eq!(blocked(Some("Remaining: GOAL BLOCKED: later")), None);
}

#[tokio::test]
async fn rejected_goal_continuation_does_not_consume_a_turn() {
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    let id = tracker.lock().await.active_activation_id().unwrap();
    let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
    runtime.try_queue_follow_up_input("user input".into()).unwrap();
    let ctrl_c = Arc::new(CtrlCState::new());
    assert!(
        prepare_goal_continuation(&tracker, id, &mut runtime, &ctrl_c, 1)
            .await
            .is_none()
    );
    assert_eq!(tracker.lock().await.auto_continue_turns(), 0);
    assert_eq!(runtime.run_until_idle().as_deref(), Some("user input"));
    assert!(
        prepare_goal_continuation(&tracker, id, &mut runtime, &ctrl_c, 1)
            .await
            .is_some()
    );
    assert_eq!(tracker.lock().await.auto_continue_turns(), 0);
}

#[tokio::test]
async fn goal_reservation_cannot_survive_a_pause_and_resume_or_a_lowered_budget() {
    use crate::agent::runloop::unified::turn::session::slash_commands::{GoalOverrideConsent, commit_goal_command};
    use vtcode_desktop_protocol::slash_command::GoalSlashCommand;

    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
    let ctrl_c = Arc::new(CtrlCState::new());
    let initial = tracker.lock().await.active_activation_id().unwrap();
    let resumed = {
        let mut guard = tracker.lock().await;
        assert!(
            commit_goal_command(&mut guard, &GoalSlashCommand::Pause, 20, GoalOverrideConsent::Unconfirmed)
                .unwrap()
                .mutated
        );
        assert!(
            commit_goal_command(&mut guard, &GoalSlashCommand::Resume, 93, GoalOverrideConsent::Unconfirmed)
                .unwrap()
                .mutated
        );
        guard.active_activation_id().unwrap()
    };
    assert!(
        prepare_goal_continuation(&tracker, initial, &mut runtime, &ctrl_c, 2)
            .await
            .is_none()
    );
    {
        let mut guard = tracker.lock().await;
        let change = GoalSlashCommand::Budget { limit: Some(20) };
        assert!(
            commit_goal_command(&mut guard, &change, 93, GoalOverrideConsent::Unconfirmed)
                .unwrap()
                .mutated
        );
        assert_eq!(guard.status(), Some(vtcode_memory::GoalStatus::BudgetLimited));
    }
    assert!(
        prepare_goal_continuation(&tracker, resumed, &mut runtime, &ctrl_c, 2)
            .await
            .is_none()
    );
    assert_eq!(tracker.lock().await.auto_continue_turns(), 0);
    assert!(runtime.state.messages.is_empty());
}

#[tokio::test]
async fn replacement_goal_does_not_inherit_the_previous_turns_continuation() {
    use crate::agent::runloop::unified::turn::session::slash_commands::{GoalOverrideConsent, commit_goal_command};
    use vtcode_desktop_protocol::slash_command::GoalSlashCommand;

    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;
    let (_dir, tracker) = active_goal_tracker("Ship the release").await;
    let mut stats = SessionStats::default();
    let mut renderer = AnsiRenderer::stdout();
    let prior_goal = settle_test_goal(&tracker, &stats, &mut renderer, None, None).await;
    {
        let mut guard = tracker.lock().await;
        assert!(
            commit_goal_command(
                &mut guard,
                &GoalSlashCommand::Set { objective: "Write release notes".into() },
                0,
                GoalOverrideConsent::Confirmed,
            )
            .unwrap()
            .mutated
        );
        assert_ne!(guard.active_activation_id(), prior_goal);
    }

    let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
    let flow = run_goal_gate_tail(GoalGateTail {
        session_stats: &mut stats,
        runtime: &mut runtime,
        tool_registry: &registry,
        goal_tracker: &tracker,
        goal_at_turn_end: prior_goal,
        goal_final_text: Some("The release artifacts are ready."),
        vt_cfg: &None,
        outcome_result: &completed_turn(),
        ctrl_c_state: &Arc::new(CtrlCState::new()),
        turn_refused: false,
        incoming_exhausted: false,
    })
    .await
    .unwrap();
    assert!(matches!(flow, CorrectiveFlow::Proceed { .. }));
    assert!(!runtime.has_pending_follow_up_inputs());
    assert!(
        settle_goal_turn(
            &tracker,
            &stats,
            &mut renderer,
            None,
            turn_end(prior_goal, Some("GOAL ACHIEVED: shipped"), false, false)
        )
        .await
        .is_none()
    );
    assert!(tracker.lock().await.is_active(), "an old response cannot complete the replacement");
    assert_eq!(tracker.lock().await.auto_continue_turns(), 0);
}

#[tokio::test]
async fn goal_completion_claim_completes_and_idles_without_queueing() {
    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;
    let mut stats = SessionStats::default();
    let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
    Arc::make_mut(&mut runtime.state.messages)
        .push(vtcode_core::llm::provider::Message::assistant("GOAL ACHIEVED: all widgets shipped".into()));
    let mut renderer = AnsiRenderer::stdout();
    let plan = PlanningWorkflowSessionState::default();
    let outcome = completed_turn();
    let ctrl_c = Arc::new(CtrlCState::new());
    let (goal_dir, goal_tracker) = active_goal_tracker("Ship it").await;
    let events_path = goal_dir.path().join("events.jsonl");
    let emitter = HarnessEventEmitter::new(events_path.clone()).unwrap();

    let goal_at_turn_end = settle_test_goal(
        &goal_tracker,
        &stats,
        &mut renderer,
        Some(&emitter),
        Some("GOAL ACHIEVED: all widgets shipped"),
    )
    .await;
    let flow = run_corrective_gate(CorrectiveGate {
        session_stats: &mut stats,
        runtime: &mut runtime,
        renderer: &mut renderer,
        tool_registry: &registry,
        plan_session: &plan,
        goal_tracker: &goal_tracker,
        goal_at_turn_end,
        goal_final_text: Some("GOAL ACHIEVED: all widgets shipped"),
        vt_cfg: &None,
        outcome_result: &outcome,
        ctrl_c_state: &ctrl_c,
        next_turn_input: "",
        turn_refused: false,
        refused_turn_rolled_back: false,
        session_end_reason: SessionEndReason::Completed,
    })
    .await
    .unwrap();

    assert!(matches!(flow, CorrectiveFlow::Proceed { .. }), "completion must idle, not continue");
    assert!(!runtime.has_pending_follow_up_inputs(), "completion must not queue");
    assert_eq!(goal_tracker.lock().await.status(), Some(vtcode_memory::GoalStatus::Complete));
    let log = std::fs::read_to_string(&events_path).unwrap();
    assert!(log.contains("\"goal.updated\""), "completion must emit: {log}");
    assert!(log.contains("\"complete\""), "emitted state must be complete: {log}");
}

#[tokio::test]
async fn stale_interrupted_turn_tail_does_not_pause_a_resumed_goal() {
    let (_session_guard, tracker) = active_goal_tracker("Ship it").await;
    let stale_activation = tracker.lock().await.active_activation_id();
    {
        let mut guard = tracker.lock().await;
        assert!(guard.pause_with_message(GoalPauseReason::TurnStopped, TURN_STOP_PAUSE_MESSAGE.to_string()));
        assert!(guard.resume(), "the user resumed while the cancelled turn was still finishing");
    }
    let fresh_activation = tracker.lock().await.active_activation_id();
    assert_ne!(fresh_activation, stale_activation);

    let stats = SessionStats::default();
    let mut renderer = AnsiRenderer::stdout();
    assert!(
        settle_goal_turn(&tracker, &stats, &mut renderer, None, turn_end(stale_activation, None, true, true))
            .await
            .is_none(),
        "a stale tail must not reserve a continuation for the fresh goal"
    );
    let guard = tracker.lock().await;
    assert_eq!(guard.status(), Some(vtcode_memory::GoalStatus::Active), "the resumed goal must stay Active");
    assert_eq!(guard.active_activation_id(), fresh_activation);
}

#[tokio::test]
async fn stopped_turn_pauses_the_goal_ignores_completion_and_freezes_the_timer() {
    let dir = tempfile::tempdir().unwrap();
    let (_session_guard, tracker) = active_goal_tracker("Ship it").await;
    let stats = SessionStats::default();
    let mut renderer = AnsiRenderer::stdout();
    let events_path = dir.path().join("events.jsonl");
    let emitter = HarnessEventEmitter::new(events_path.clone()).unwrap();
    let activation = tracker.lock().await.active_activation_id();
    assert!(activation.is_some(), "the goal must be active before the turn is stopped");
    std::thread::sleep(std::time::Duration::from_millis(20));
    let active_elapsed = tracker.lock().await.elapsed_ms();
    assert!(active_elapsed > 0, "an active goal must accrue time");

    // The helper deliberately supplies a completion sentinel: a stop must
    // win over it, otherwise a cancelled turn could silently complete a goal.
    assert!(
        settle_test_interrupted_goal(&tracker, &stats, &mut renderer, Some(&emitter))
            .await
            .is_none()
    );
    let frozen = {
        let guard = tracker.lock().await;
        assert_eq!(guard.status(), Some(vtcode_memory::GoalStatus::UserPaused));
        assert_eq!(guard.pause_message(), Some(TURN_STOP_PAUSE_MESSAGE));
        assert_eq!(guard.active_activation_id(), None, "paused goals cannot authorize turns");
        let frozen = guard.elapsed_ms();
        assert!(frozen >= active_elapsed, "the elapsed high-water mark must not move backwards");
        frozen
    };
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert_eq!(tracker.lock().await.elapsed_ms(), frozen, "a stopped goal must not keep ticking");

    let log = std::fs::read_to_string(&events_path).unwrap();
    assert!(log.contains("\"goal.updated\""), "the stop must emit: {log}");
    assert!(log.contains("\"paused\""), "the emitted state must be paused: {log}");
    assert!(log.contains(TURN_STOP_PAUSE_MESSAGE), "the pause reason must reach the UI: {log}");

    // Manual resume restarts a fresh activation and a fresh timer.
    assert!(tracker.lock().await.resume());
    assert_ne!(tracker.lock().await.active_activation_id(), activation);
    assert!(tracker.lock().await.elapsed_ms() >= frozen);
}

/// Settle one automatic goal turn that ended on `final_text`, returning
/// whether the goal may continue.
async fn settle_automatic(tracker: &SharedGoalTracker, final_text: &str, stall_limit: u8) -> bool {
    let activation = tracker.lock().await.active_activation_id();
    let mut end = turn_end(activation, Some(final_text), false, true);
    end.stall_limit = stall_limit;
    let stats = SessionStats::default();
    settle_goal_turn(tracker, &stats, &mut AnsiRenderer::stdout(), None, end)
        .await
        .is_some()
}

/// Final responses of turns 11-13 in a real session whose open-ended goal
/// kept looping on work only a human could do.
const STUCK_TURN_REPORTS: [&str; 3] = [
    "Updated `mydsl`, documenting the Kit-matching contract.\n\nVerification:\n- `cargo check` - pass.\n- Markdown 5 passed.\n\nRemaining: visual pass - confirm canonical tags (`rust`, `bash`, `mydsl`) render in the pinned header corner in both themes, copy icon 0.1 idle to 1.0 on hover/focus, no overlap on long wrapped lines.",
    "Verified arm-for-arm against the patched file.\n\nVerification:\n- `cargo check` - pass.\n- 98 passed.\n\nRemaining: visual pass - confirm canonical tags (`rust`, `bash`, `mydsl`) render in the pinned header corner in both themes, copy icon 0.1 idle to 1.0 on hover/focus, no overlap on long wrapped lines.",
    "Same faded icon-only copy, same raw-command clipboard write.\n\nVerification:\n- 99 passed.\n\n**Remaining:** visual pass - confirm canonical tags (`rust`, `bash`, `mydsl`) render in the pinned header corner in both themes, copy icon 0.1 idle to 1.0 on hover/focus, no overlap on long wrapped lines.",
];

#[tokio::test]
async fn automatic_turns_ending_on_the_same_remaining_work_pause_the_goal_as_stalled() {
    let (dir, tracker) = active_goal_tracker("Continue improving the code viewer").await;
    assert!(settle_automatic(&tracker, STUCK_TURN_REPORTS[0], 3).await);
    assert!(settle_automatic(&tracker, STUCK_TURN_REPORTS[1], 3).await);
    assert!(
        !settle_automatic(&tracker, STUCK_TURN_REPORTS[2], 3).await,
        "third identical residual stops the loop"
    );
    let guard = tracker.lock().await;
    assert_eq!(guard.status(), Some(vtcode_memory::GoalStatus::NoProgressPaused));
    assert_eq!(
        guard.pause_message(),
        Some("No progress: the last 3 automatic turns ended on the same remaining work.")
    );
    let restored = GoalTracker::restore(dir.path().join("session-1")).unwrap();
    assert_eq!(restored.status(), Some(vtcode_memory::GoalStatus::NoProgressPaused), "the stall pause persists");
}

#[tokio::test]
async fn new_remaining_work_or_a_user_turn_restarts_the_stall_streak() {
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    assert!(settle_automatic(&tracker, "Done A.\n\nRemaining: wire B.", 3).await);
    assert!(settle_automatic(&tracker, "Done more A.\n\nRemaining: wire B.", 3).await);
    assert!(settle_automatic(&tracker, "Wired B.\n\nRemaining: test C.", 3).await, "new work restarts");
    assert!(settle_automatic(&tracker, "Tests.\n\nRemaining: test C.", 3).await);
    // A user-typed turn redirects the work and clears the streak.
    let activation = tracker.lock().await.active_activation_id();
    let stats = SessionStats::default();
    let user_turn = turn_end(activation, Some("Remaining: test C."), false, false);
    assert!(
        settle_goal_turn(&tracker, &stats, &mut AnsiRenderer::stdout(), None, user_turn)
            .await
            .is_some()
    );
    assert_eq!(tracker.lock().await.stall_turns(), 0);
    assert!(settle_automatic(&tracker, "Still.\n\nRemaining: test C.", 3).await);
    assert!(settle_automatic(&tracker, "Again.\n\nRemaining: test C.", 3).await);
    assert!(tracker.lock().await.is_active());
}

#[tokio::test]
async fn zero_stall_limit_disables_stall_detection() {
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    for report in STUCK_TURN_REPORTS.iter().chain(STUCK_TURN_REPORTS.iter()) {
        assert!(settle_automatic(&tracker, report, 0).await);
    }
    assert!(tracker.lock().await.is_active());
}

#[tokio::test]
async fn goal_blocked_marker_blocks_the_goal_with_the_stated_need() {
    let dir = tempfile::tempdir().unwrap();
    let (_session, tracker) = active_goal_tracker("Ship it").await;
    let events_path = dir.path().join("events.jsonl");
    let emitter = HarnessEventEmitter::new(events_path.clone()).unwrap();
    let activation = tracker.lock().await.active_activation_id();
    let stats = SessionStats::default();
    let end =
        turn_end(activation, Some("GOAL BLOCKED: a human must run the GPUI visual pass\n\nDetails."), false, true);
    assert!(
        settle_goal_turn(&tracker, &stats, &mut AnsiRenderer::stdout(), Some(&emitter), end)
            .await
            .is_none()
    );
    {
        let guard = tracker.lock().await;
        assert_eq!(guard.status(), Some(vtcode_memory::GoalStatus::Blocked));
        assert_eq!(guard.pause_message(), Some("a human must run the GPUI visual pass"));
    }
    let log = std::fs::read_to_string(&events_path).unwrap();
    assert!(log.contains("\"blocked\""), "the block must reach the UI: {log}");
    assert!(tracker.lock().await.resume(), "a blocked goal resumes once the need is met");
}

#[tokio::test]
async fn markers_from_a_stale_activation_are_ignored() {
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    let stats = SessionStats::default();
    let end = turn_end(Some(uuid::Uuid::new_v4()), Some("GOAL BLOCKED: stale"), false, true);
    assert!(
        settle_goal_turn(&tracker, &stats, &mut AnsiRenderer::stdout(), None, end)
            .await
            .is_none()
    );
    assert!(tracker.lock().await.is_active());
}

#[tokio::test]
async fn admission_charges_every_automatic_turn_and_pauses_when_spent() {
    let dir = tempfile::tempdir().unwrap();
    let (_session, tracker) = active_goal_tracker("Ship it").await;
    let events_path = dir.path().join("events.jsonl");
    let emitter = HarnessEventEmitter::new(events_path.clone()).unwrap();
    let mut renderer = AnsiRenderer::stdout();
    let activation = tracker.lock().await.active_activation_id().unwrap();

    // User turns and explicit goal prompts are never charged.
    assert!(admit_goal_turn(&tracker, None, None, &mut renderer, None).await);
    assert!(admit_goal_turn(&tracker, Some(activation), None, &mut renderer, None).await);
    assert_eq!(tracker.lock().await.auto_continue_turns(), 0);
    // A goal continuation and a tracker follow-up both spend allowance.
    assert!(admit_goal_turn(&tracker, Some(activation), Some(2), &mut renderer, None).await);
    assert!(admit_goal_turn(&tracker, None, Some(2), &mut renderer, None).await);
    assert_eq!(tracker.lock().await.auto_continue_turns(), 2);
    // The next automatic turn of any kind is refused and the goal pauses.
    assert!(!admit_goal_turn(&tracker, None, Some(2), &mut renderer, Some(&emitter)).await);
    {
        let guard = tracker.lock().await;
        assert_eq!(guard.status(), Some(vtcode_memory::GoalStatus::UserPaused));
        assert_eq!(guard.pause_message(), Some("Used all 2 automatic turns."));
    }
    assert!(
        std::fs::read_to_string(&events_path)
            .unwrap()
            .contains("Used all 2 automatic turns.")
    );
    // Without an active goal, automatic turns are the tracker's business.
    assert!(admit_goal_turn(&tracker, None, Some(2), &mut renderer, None).await);
    // A prompt bound to the old activation is refused after resume.
    assert!(tracker.lock().await.resume());
    assert!(!admit_goal_turn(&tracker, Some(activation), None, &mut renderer, None).await);
}

#[tokio::test]
async fn continuation_prompt_routes_blockers_to_the_stop_markers() {
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    let id = tracker.lock().await.active_activation_id().unwrap();
    let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
    let prompt = prepare_goal_continuation(&tracker, id, &mut runtime, &Arc::new(CtrlCState::new()), 1)
        .await
        .unwrap();
    assert!(prompt.starts_with(GOAL_AUTO_CONTINUE_PREFIX));
    assert!(prompt.contains(GOAL_ACHIEVED_MARKER) && prompt.contains(GOAL_BLOCKED_MARKER), "{prompt}");
    assert!(prompt.contains("open-ended objective"), "open-ended goals must be told when to stop: {prompt}");
    assert!(!prompt.contains("say so instead"), "prose blockers never stop the loop: {prompt}");
}

/// Every harness follow-up kind, end to end: its real prompt prefix is
/// classified automatic, the configured allowance reaches admission, the turn
/// is charged, and the next one pauses the goal. Dropping a prefix from
/// `is_internal_harness_follow_up` or the limit wiring fails here.
#[tokio::test]
async fn every_harness_follow_up_is_charged_and_pauses_a_spent_goal() {
    use crate::agent::runloop::unified::state::PREFLIGHT_CORRECTIVE_FOLLOW_UP_PREFIX;
    use crate::agent::runloop::unified::turn::session::slash_commands::GOAL_AUTO_CONTINUE_PREFIX;
    use crate::agent::runloop::unified::turn::session_loop::{
        BACKGROUND_COMPLETION_CONTINUATION_PROMPT_PREFIX, MONITOR_CONTINUATION_PROMPT_PREFIX,
        VERIFICATION_AUTO_RECOVERY_PREFIX,
    };
    use crate::agent::runloop::unified::turn::tool_outcomes::helpers::{
        PLAN_MODE_AUTO_CONTINUE_MARKER, RECOVERABLE_BLOCKED_CONTINUE_FOLLOW_UP_PREFIX,
        TRACKER_CONTINUE_FOLLOW_UP_PREFIX,
    };

    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.continuation.goal_turns = 1;
    let mut renderer = AnsiRenderer::stdout();
    for prefix in [
        GOAL_AUTO_CONTINUE_PREFIX,
        TRACKER_CONTINUE_FOLLOW_UP_PREFIX,
        PLAN_MODE_AUTO_CONTINUE_MARKER,
        RECOVERABLE_BLOCKED_CONTINUE_FOLLOW_UP_PREFIX,
        VERIFICATION_AUTO_RECOVERY_PREFIX,
        PREFLIGHT_CORRECTIVE_FOLLOW_UP_PREFIX,
        MONITOR_CONTINUATION_PROMPT_PREFIX,
        BACKGROUND_COMPLETION_CONTINUATION_PROMPT_PREFIX,
    ] {
        let (_dir, tracker) = active_goal_tracker("Ship it").await;
        let turn = GoalTurn::new(None, &format!("{prefix} next step."));
        assert!(turn.automatic, "{prefix:?} must be classified as automatic");
        let limit = turn.automatic_limit(Some(&cfg));
        assert_eq!(limit, Some(1), "{prefix:?} carries the configured goal_turns");
        assert!(admit_goal_turn(&tracker, None, limit, &mut renderer, None).await, "{prefix:?} first turn admitted");
        assert_eq!(tracker.lock().await.auto_continue_turns(), 1, "{prefix:?} is charged");
        assert!(!admit_goal_turn(&tracker, None, limit, &mut renderer, None).await, "{prefix:?} refused when spent");
        let guard = tracker.lock().await;
        assert_eq!(guard.status(), Some(vtcode_memory::GoalStatus::UserPaused), "{prefix:?}");
        assert_eq!(guard.pause_message(), Some("Used all 1 automatic turns."), "{prefix:?}");
    }

    // The turn keeps the activation it serves; without config the default
    // allowance (12) applies.
    let id = uuid::Uuid::new_v4();
    let bound = GoalTurn::new(Some(id), &format!("{GOAL_AUTO_CONTINUE_PREFIX}\"Ship it\"."));
    assert_eq!(bound.activation, Some(id));
    assert_eq!(bound.automatic_limit(None), Some(12), "default goal_turns");

    // A typed `continue` is a user turn: never charged, so never refused.
    let (_dir, tracker) = active_goal_tracker("Ship it").await;
    let user = GoalTurn::new(None, "continue");
    assert!(!user.automatic);
    let limit = user.automatic_limit(Some(&cfg));
    assert_eq!(limit, None);
    for _ in 0..3 {
        assert!(admit_goal_turn(&tracker, None, limit, &mut renderer, None).await);
    }
    assert_eq!(tracker.lock().await.auto_continue_turns(), 0);
    assert!(tracker.lock().await.is_active());
}

#[test]
fn a_stall_always_needs_a_repeat() {
    let mut cfg = VTCodeConfig::default();
    for (configured, effective) in [(0, 0), (1, 2), (2, 2), (5, 5)] {
        cfg.agent.harness.continuation.goal_stall_turns = configured;
        let end = GoalTurnEnd::new(GoalTurn::default(), None, false, Some(&cfg));
        assert_eq!(end.stall_limit, effective, "goal_stall_turns = {configured}");
    }
}

fn headless_session() -> vtcode_ui::tui::app::InlineSession {
    let (command_tx, _command_rx) = tokio::sync::mpsc::unbounded_channel();
    let (_event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel();
    vtcode_ui::tui::app::InlineSession {
        handle: vtcode_ui::tui::app::InlineHandle::new_for_tests(command_tx),
        events: event_rx,
        worker: None,
    }
}

#[tokio::test]
async fn pending_goal_continuation_admits_only_on_an_owned_quiet_boundary() {
    use crate::agent::runloop::unified::inline_events::QueuedInput;

    let workspace = tempfile::tempdir().unwrap();
    let registry = ToolRegistry::new_for_schema(workspace.path().to_path_buf()).await;
    let (_goal_dir, goal_tracker) = active_goal_tracker("Ship it").await;
    let activation = goal_tracker.lock().await.active_activation_id().expect("active goal");
    let ctrl_c = Arc::new(CtrlCState::new());
    let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
    let mut queued = std::collections::VecDeque::new();
    let session = headless_session();

    // A queued user input owns the boundary: the pending id is consumed
    // single-shot even though this turn cannot admit it.
    let mut pending = Some(activation);
    queued.push_back(QueuedInput::new("user first".into(), None));
    let gated = admit_pending_goal_continuation(PendingGoalAdmission {
        pending: &mut pending,
        can_resume: true,
        pending_approved_plan_execution_input: false,
        queued_inputs: &queued,
        session: &session,
        tool_registry: &registry,
        goal_tracker: &goal_tracker,
        runtime: &mut runtime,
        ctrl_c_state: &ctrl_c,
        vt_cfg: None,
    })
    .await;
    assert!(gated.is_none());
    assert!(pending.is_none(), "a gated continuation must still be consumed");
    queued.pop_front();

    // Quiet boundary: the reserved prompt is prepared with its activation id.
    let mut pending = Some(activation);
    let admitted = admit_pending_goal_continuation(PendingGoalAdmission {
        pending: &mut pending,
        can_resume: true,
        pending_approved_plan_execution_input: false,
        queued_inputs: &queued,
        session: &session,
        tool_registry: &registry,
        goal_tracker: &goal_tracker,
        runtime: &mut runtime,
        ctrl_c_state: &ctrl_c,
        vt_cfg: None,
    })
    .await;
    let (input, id) = admitted.expect("quiet boundary must admit the goal");
    assert_eq!(id, activation);
    assert!(input.contains("Ship it"), "prepared prompt must carry the objective");

    let locked = goal_tracker.lock().await;
    let line = settlement_line(&locked, &GoalSettlement::Completed).expect("completed settles with a line");
    assert_eq!(line, "[i] ✓ Goal complete: Ship it");
}

#[tokio::test]
async fn follow_up_delivered_after_the_turn_attaches_the_image_it_names() {
    use vtcode_core::llm::provider::{ContentPart, MessageContent};

    let mut backing = TestTurnProcessingBacking::new().await;
    let image = backing.workspace_path().join("Screenshot 1.png");
    std::fs::write(&image, b"\x89PNG\r\n\x1a\nfixture").unwrap();
    let text = format!("check '{}' too", image.display());
    let turn = backing.turn_loop_context();
    let mut config = turn.config.clone();
    config.provider = "openai".into();
    config.model = vtcode_core::config::constants::models::openai::DEFAULT_MODEL.into();
    let images = SteeredImageInput::new(&config, turn.provider_client.as_ref(), turn.ctrl_c_state, turn.ctrl_c_notify);

    for synthetic in [false, true] {
        let mut runtime = AgentRuntime::new(AgentSessionState::new("test".into(), 4, 16_000), None, None);
        if synthetic {
            runtime.try_queue_synthetic_follow_up_input(text.clone()).unwrap();
        } else {
            runtime.try_queue_follow_up_input(text.clone()).unwrap();
        }
        let delivered = runtime.pop_follow_up_for_turn().unwrap();
        let mut renderer = AnsiRenderer::stdout();
        let outcome = delivered_follow_up_outcome(&mut runtime, &mut renderer, images, delivered.text).await;

        assert!(matches!(outcome, InteractionOutcome::Continue { input, .. } if input == text));
        let message = runtime.state.messages.last().unwrap();
        let attached = match &message.content {
            MessageContent::Text(_) => 0,
            MessageContent::Parts(parts) => {
                parts.iter().filter(|part| matches!(part, ContentPart::Image { .. })).count()
            }
        };
        assert_eq!(attached, usize::from(!synthetic), "synthetic={synthetic}");
        assert!(message.metadata.as_ref().and_then(|metadata| metadata.intent_id()).is_some());
    }
}
