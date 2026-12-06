use super::*;

fn test_tracker() -> (tempfile::TempDir, GoalTracker) {
    let dir = tempfile::tempdir().unwrap();
    let tracker = GoalTracker::new(dir.path().join("session-1"));
    (dir, tracker)
}

#[test]
fn activation_prompt_is_rejected_after_clear_pause_or_replacement() {
    let (_dir, mut tracker) = test_tracker();
    apply_goal_command(&mut tracker, &GoalSlashCommand::Set { objective: "Ship it".into() }, 0);
    let prompt = goal_start_prompt(&tracker, "Ship it").expect("activation prompt");
    assert!(goal_activation_is_current(&tracker, &prompt));
    assert!(goal_activation_is_current(&tracker, "ordinary steering"));

    assert!(tracker.pause(GoalPauseReason::User));
    assert!(!goal_activation_is_current(&tracker, &prompt));
    assert!(tracker.resume());
    assert!(!goal_activation_is_current(&tracker, &prompt), "resume creates a new activation");

    apply_goal_command(&mut tracker, &GoalSlashCommand::Set { objective: "Replacement".into() }, 0);
    assert!(!goal_activation_is_current(&tracker, &prompt));
    tracker.clear();
    assert!(!goal_activation_is_current(&tracker, &prompt));
}
