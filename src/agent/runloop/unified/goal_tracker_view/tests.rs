use super::*;
use vtcode_memory::GoalPauseReason;
use vtcode_ui::tui::app::InlineCommand;

fn tracker_with_goal(dir: &tempfile::TempDir, budget: Option<i64>) -> GoalTracker {
    let mut tracker = GoalTracker::new(dir.path().join("session-1"));
    tracker.create_goal("goal-1".into(), "Ship the release".into(), budget, 0, "2026-01-01T00:00:00Z".into());
    tracker.set_continuation_limit(12);
    tracker
}

#[test]
fn no_goal_hides_the_row() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(goal_tracker_row(&GoalTracker::new(dir.path().join("s"))), None);
}

#[test]
fn active_goal_shows_elapsed_and_objective_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut tracker = tracker_with_goal(&dir, Some(5_000_000));
    assert!(tracker.claim_auto_continue_turn(12).is_some());
    assert!(tracker.claim_auto_continue_turn(12).is_some());
    tracker.record_token_observation(1_234_567);
    let row = goal_tracker_row(&tracker).expect("row for an active goal");
    assert_eq!(row.tone, GoalTrackerTone::Active);
    assert_eq!(row.status, "Pursuing");
    assert_eq!(row.progress.len(), 1, "turn and token counters stay off the row: {:?}", row.progress);
    assert!(row.progress[0].ends_with('s'), "elapsed label: {:?}", row.progress);
    assert_eq!(row.detail, "Ship the release");
}

#[test]
fn paused_goals_explain_why_and_how_to_resume() {
    let dir = tempfile::tempdir().unwrap();
    let mut tracker = tracker_with_goal(&dir, None);
    assert!(tracker.pause_with_message(GoalPauseReason::NoProgress, "No progress: same remaining work.".into()));
    let row = goal_tracker_row(&tracker).unwrap();
    assert_eq!((row.tone, row.status.as_str()), (GoalTrackerTone::Paused, "Stalled"));
    assert_eq!(row.detail, "No progress: same remaining work. (/goal resume)");
    assert_eq!(row.progress.len(), 1, "elapsed only: {:?}", row.progress);

    let mut blocked = tracker_with_goal(&dir, None);
    assert!(blocked.pause_with_message(GoalPauseReason::ModelBlocked, "Needs a visual pass.".into()));
    let row = goal_tracker_row(&blocked).unwrap();
    assert_eq!((row.tone, row.status.as_str()), (GoalTrackerTone::Blocked, "Blocked"));
    assert!(row.detail.starts_with("Needs a visual pass."), "{}", row.detail);
}

#[test]
fn an_achieved_goal_leaves_the_composer_but_stays_in_the_tracker() {
    let dir = tempfile::tempdir().unwrap();
    let mut tracker = tracker_with_goal(&dir, None);
    assert!(goal_tracker_row(&tracker).is_some());
    assert!(tracker.complete());
    assert_eq!(goal_tracker_row(&tracker), None);
    assert_eq!(tracker.status(), Some(GoalStatus::Complete));
    let lines = goal_status_lines(&tracker).expect("/goal still reports it");
    assert!(lines[0].1.contains("Ship the release"), "{lines:?}");
}

#[test]
fn every_unfinished_goal_keeps_its_row() {
    for reason in [
        GoalPauseReason::User,
        GoalPauseReason::NoProgress,
        GoalPauseReason::ModelBlocked,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut tracker = tracker_with_goal(&dir, None);
        assert!(tracker.pause_with_message(reason, "Waiting.".into()));
        assert!(goal_tracker_row(&tracker).is_some());
    }
    let dir = tempfile::tempdir().unwrap();
    let snapshot = tracker_with_goal(&dir, Some(10)).goal_snapshot().unwrap();
    assert!(row_for(GoalStatus::BudgetLimited, &snapshot).is_some());
}

#[test]
fn the_panel_lists_usage_the_pause_note_and_the_whole_objective() {
    let dir = tempfile::tempdir().unwrap();
    let mut tracker = GoalTracker::new(dir.path().join("session-1"));
    let objective = "Ship the release\nthen write the notes";
    tracker.create_goal("goal-1".into(), objective.into(), Some(5_000), 0, "2026-01-01T00:00:00Z".into());
    tracker.set_continuation_limit(12);
    assert!(tracker.claim_auto_continue_turn(12).is_some());
    tracker.record_token_observation(1_234);
    assert_eq!(
        goal_tracker_row(&tracker).unwrap().panel,
        [
            "1234/5000 tokens · automatic turn 1/12",
            "Ship the release",
            "then write the notes"
        ]
    );

    assert!(tracker.pause_with_message(GoalPauseReason::User, "Paused by user.".into()));
    assert_eq!(goal_tracker_row(&tracker).unwrap().panel[1], "Note: Paused by user.");
}

fn pushed_row(command: Option<InlineCommand>) -> Option<GoalTrackerRow> {
    match command {
        Some(InlineCommand::SetGoalTracker(row)) => row,
        _ => panic!("expected a goal tracker push"),
    }
}

#[tokio::test]
async fn view_task_pushes_changes_only_and_stops_when_the_tracker_drops() {
    const TICK: Duration = Duration::from_millis(20);
    let dir = tempfile::tempdir().unwrap();
    let tracker = Arc::new(Mutex::new(tracker_with_goal(&dir, None)));
    let (sender, mut commands) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(run_goal_tracker_view(
        Arc::downgrade(&tracker),
        Arc::default(),
        InlineHandle::new_for_tests(sender),
        TICK,
    ));

    let first = pushed_row(commands.recv().await).expect("initial row");
    assert_eq!(first.status, "Pursuing");
    tokio::time::sleep(TICK * 3).await;
    // Sub-second ticks leave the 1s-granular row unchanged: nothing re-sent.
    assert!(commands.try_recv().is_err(), "an unchanged row is not re-sent");

    assert!(
        tracker
            .lock()
            .await
            .pause_with_message(GoalPauseReason::User, "Paused by user.".into())
    );
    let paused = pushed_row(commands.recv().await).expect("paused row");
    assert_eq!(paused.detail, "Paused by user. (/goal resume)");

    tracker.lock().await.clear();
    assert_eq!(pushed_row(commands.recv().await), None, "a cleared goal hides the row");

    drop(tracker);
    tokio::time::timeout(TICK * 10, task)
        .await
        .expect("task ends once the tracker drops")
        .unwrap();
}

#[tokio::test]
async fn view_task_stops_when_the_ui_closes() {
    let dir = tempfile::tempdir().unwrap();
    let tracker = Arc::new(Mutex::new(tracker_with_goal(&dir, None)));
    let (sender, commands) = tokio::sync::mpsc::unbounded_channel();
    drop(commands);
    let task = tokio::spawn(run_goal_tracker_view(
        Arc::downgrade(&tracker),
        Arc::default(),
        InlineHandle::new_for_tests(sender),
        Duration::from_millis(20),
    ));
    tokio::time::timeout(Duration::from_secs(1), task)
        .await
        .expect("task ends with the UI")
        .unwrap();
    assert_eq!(Arc::strong_count(&tracker), 1, "the view never keeps the tracker alive");
}
