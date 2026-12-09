use super::*;

fn make_tracker() -> GoalTracker {
    GoalTracker::new(PathBuf::from("/tmp/test-goal-session"))
}

fn activate_tracker(t: &mut GoalTracker) {
    t.create_goal("goal-1".into(), "Build a widget".into(), Some(100_000), 0, "2026-01-01T00:00:00Z".into());
}

#[test]
fn create_goal_activates_and_starts_timer() {
    let mut t = make_tracker();
    activate_tracker(&mut t);

    assert!(t.is_active());
    assert_eq!(t.phase(), Some(GoalPhase::Executing));
    assert_eq!(t.status(), Some(GoalStatus::Active));
    assert_eq!(t.objective(), Some("Build a widget"));
    assert_eq!(t.token_budget(), Some(100_000));
    assert!(t.active_since.is_some());
}

#[test]
fn lifecycle_transitions_record_history_events() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    assert!(
        matches!(t.snapshot().unwrap().history.last().map(|e| &e.event), Some(GoalEvent::GoalCreated)),
        "create_goal must record GoalCreated"
    );

    assert!(t.pause(GoalPauseReason::User));
    {
        let last = t.snapshot().unwrap().history.last().unwrap();
        assert!(matches!(last.event, GoalEvent::GoalPaused));
        assert_eq!(last.detail.as_deref(), Some("user"), "pause records its cause as the history detail");
    }

    assert!(t.resume());
    assert!(matches!(t.snapshot().unwrap().history.last().map(|e| &e.event), Some(GoalEvent::GoalResumed)));

    assert!(t.complete());
    let o = t.snapshot().unwrap();
    assert!(matches!(o.history.last().map(|e| &e.event), Some(GoalEvent::GoalCompleted)));
}

#[test]
fn pause_only_from_active() {
    let mut t = make_tracker();
    activate_tracker(&mut t);

    assert!(t.pause(GoalPauseReason::User));
    assert_eq!(t.status(), Some(GoalStatus::UserPaused));
    assert!(!t.is_active());

    assert!(t.resume());
    assert_eq!(t.status(), Some(GoalStatus::Active));
    assert!(t.is_active());
}

#[test]
fn pause_from_complete_is_noop() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    t.complete();

    assert!(!t.pause(GoalPauseReason::User));
    assert_eq!(t.status(), Some(GoalStatus::Complete));
}

#[test]
fn resume_only_from_paused_variants() {
    let mut t = make_tracker();
    activate_tracker(&mut t);

    assert!(!t.resume());
    assert_eq!(t.status(), Some(GoalStatus::Active));

    t.budget_limit();
    assert!(!t.resume());
    assert_eq!(t.status(), Some(GoalStatus::BudgetLimited));
}

#[test]
fn complete_from_active_succeeds() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    assert!(t.complete());
    assert_eq!(t.status(), Some(GoalStatus::Complete));
    assert_eq!(t.phase(), Some(GoalPhase::Idle));
}

#[test]
fn complete_from_paused_succeeds() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    t.pause(GoalPauseReason::User);

    assert!(t.complete());
    assert_eq!(t.status(), Some(GoalStatus::Complete));
}

#[test]
fn complete_from_blocked_succeeds() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    t.pause(GoalPauseReason::ModelBlocked);
    assert!(t.complete());
    assert_eq!(t.status(), Some(GoalStatus::Complete));
}

#[test]
fn budget_limit_from_active_succeeds() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    assert_eq!(t.phase(), Some(GoalPhase::Executing));

    assert!(t.budget_limit());
    assert_eq!(t.status(), Some(GoalStatus::BudgetLimited));
    assert_eq!(t.phase(), Some(GoalPhase::Idle));
}

#[test]
fn pause_reason_maps_to_correct_status() {
    let mut t = make_tracker();
    activate_tracker(&mut t);

    assert!(t.pause(GoalPauseReason::User));
    assert_eq!(t.status(), Some(GoalStatus::UserPaused));

    t.resume();
    assert!(t.pause(GoalPauseReason::NoProgress));
    assert_eq!(t.status(), Some(GoalStatus::NoProgressPaused));

    t.resume();
    assert!(t.pause_with_message(GoalPauseReason::ContinuationLimit, "Paused after 12 automatic turns".into()));
    assert_eq!(t.status(), Some(GoalStatus::UserPaused));

    t.resume();
    assert!(t.pause_with_message(GoalPauseReason::ModelBlocked, "Waiting on API keys".into()));
    assert_eq!(t.status(), Some(GoalStatus::Blocked));
    assert_eq!(t.pause_message(), Some("Waiting on API keys"));

    t.resume();
    assert!(t.pause_with_message(GoalPauseReason::SessionEnd, "Session ended".into()));
    assert_eq!(t.status(), Some(GoalStatus::UserPaused));
    assert_eq!(t.pause_message(), Some("Session ended"));
}

#[test]
fn turn_stop_pause_freezes_the_timer_and_resume_restarts_it() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    let original_activation = t.active_activation_id();
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert!(t.elapsed_ms() > 0, "active goal must accrue time");

    assert!(t.pause_with_message(GoalPauseReason::TurnStopped, "Turn stopped; resume to continue.".into()));
    assert_eq!(t.status(), Some(GoalStatus::UserPaused));
    assert_eq!(t.pause_message(), Some("Turn stopped; resume to continue."));
    assert_eq!(t.active_activation_id(), None, "a stopped goal cannot authorize stale turns");
    let frozen = t.elapsed_ms();
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert_eq!(t.elapsed_ms(), frozen, "a stopped goal must not accrue time");

    assert!(t.resume());
    assert_eq!(t.status(), Some(GoalStatus::Active));
    assert_eq!(t.pause_message(), None);
    assert_ne!(t.active_activation_id(), original_activation, "resume needs a fresh activation id");
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert!(t.elapsed_ms() > frozen, "resume must restart the timer");
}

#[test]
fn is_paused_matches_all_paused_variants() {
    assert!(GoalStatus::UserPaused.is_paused());
    assert!(GoalStatus::NoProgressPaused.is_paused());
    assert!(GoalStatus::Blocked.is_paused());
    assert!(!GoalStatus::Active.is_paused());
    assert!(!GoalStatus::Complete.is_paused());
    assert!(!GoalStatus::BudgetLimited.is_paused());
}

#[test]
fn no_progress_paused_round_trips_and_retired_pauses_restore_paused() {
    assert_eq!(GoalStatus::from_wire_str("no_progress_paused"), GoalStatus::NoProgressPaused);
    let json = serde_json::to_string(&GoalStatus::NoProgressPaused).unwrap();
    assert_eq!(json, "\"no_progress_paused\"");
    let back: GoalStatus = serde_json::from_str(&json).unwrap();
    assert_eq!(back, GoalStatus::NoProgressPaused);
    for retired in ["back_off_paused", "infra_paused", "doom_loop_paused"] {
        assert_eq!(GoalStatus::from_wire_str(retired), GoalStatus::UserPaused, "{retired}");
    }
}

#[test]
fn resume_from_user_paused() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    t.pause(GoalPauseReason::User);
    assert!(t.resume());
    assert_eq!(t.status(), Some(GoalStatus::Active));
}

#[test]
fn resume_from_no_progress_clears_message() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    t.pause_with_message(GoalPauseReason::NoProgress, "No progress across 3 turns".into());
    assert_eq!(t.snapshot().and_then(|o| o.pause_message.clone()), Some("No progress across 3 turns".into()));
    assert!(t.resume());
    assert_eq!(t.status(), Some(GoalStatus::Active));
    assert!(t.snapshot().unwrap().pause_message.is_none());
}

#[test]
fn pause_with_model_blocked_reason_transitions_to_blocked() {
    let mut t = make_tracker();
    activate_tracker(&mut t);

    assert!(t.pause(GoalPauseReason::ModelBlocked));
    assert_eq!(t.status(), Some(GoalStatus::Blocked));
    assert!(t.status().unwrap().is_paused());
}

#[test]
fn resume_from_blocked_transitions_to_active() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    t.pause(GoalPauseReason::ModelBlocked);
    assert!(t.resume());
    assert_eq!(t.status(), Some(GoalStatus::Active));
}

#[test]
fn unknown_future_paused_status_deserializes_to_user_paused() {
    let parsed: GoalStatus = serde_json::from_str(r#""error_paused""#).unwrap();
    assert_eq!(parsed, GoalStatus::UserPaused);
}

#[test]
fn unknown_non_paused_status_deserializes_to_user_paused_not_active() {
    for wire in [r#""quarantined""#, r#""v9_super_active""#, r#""""#] {
        let parsed: GoalStatus = serde_json::from_str(wire).unwrap();
        assert_eq!(parsed, GoalStatus::UserPaused, "wire {wire}");
    }
    assert_eq!(GoalStatus::from_wire_str("not-a-status"), GoalStatus::UserPaused,);
}

#[test]
fn legacy_pascal_case_paused_deserializes_to_user_paused() {
    let legacy = r#""Paused""#;
    let parsed: GoalStatus = serde_json::from_str(legacy).unwrap();
    assert_eq!(parsed, GoalStatus::UserPaused);
}

#[test]
fn legacy_pascal_case_other_variants_deserialize() {
    for (legacy, expected) in [
        (r#""Active""#, GoalStatus::Active),
        (r#""BudgetLimited""#, GoalStatus::BudgetLimited),
        (r#""Complete""#, GoalStatus::Complete),
    ] {
        let parsed: GoalStatus = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed, expected, "legacy {legacy} must parse");
    }
}

#[test]
fn legacy_infra_paused_restores_as_user_paused() {
    let parsed: GoalStatus = serde_json::from_str(r#""infra_paused""#).unwrap();
    assert_eq!(parsed, GoalStatus::UserPaused);
}

#[test]
fn goal_event_unknown_string_deserializes_to_unknown() {
    let unknown: GoalEvent = serde_json::from_str("\"some_future_event\"").unwrap();
    assert!(matches!(unknown, GoalEvent::Unknown));
    let known: GoalEvent = serde_json::from_str("\"goal_paused\"").unwrap();
    assert!(matches!(known, GoalEvent::GoalPaused));
}

#[test]
fn full_lifecycle_create_to_complete() {
    let mut t = make_tracker();
    activate_tracker(&mut t);

    assert_eq!(t.phase(), Some(GoalPhase::Executing));

    assert!(t.complete());
    assert_eq!(t.status(), Some(GoalStatus::Complete));
    assert_eq!(t.phase(), Some(GoalPhase::Idle));
    assert!(t.active_since.is_none());
}

#[test]
fn serde_round_trip_preserves_data() {
    let mut t = make_tracker();
    activate_tracker(&mut t);

    let original = t.snapshot().unwrap().clone();
    let json = serde_json::to_string(&original).unwrap();
    let restored: GoalOrchestration = serde_json::from_str(&json).unwrap();

    assert_eq!(restored.goal_id, original.goal_id);
    assert_eq!(restored.objective, original.objective);
    assert_eq!(restored.status, original.status);
    assert_eq!(restored.phase, original.phase);
}

#[test]
fn elapsed_ms_accrues_while_active_and_freezes_when_paused() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    std::thread::sleep(std::time::Duration::from_millis(50));
    let running = t.elapsed_ms();
    assert!(running > 0, "active goal must accrue wall-clock time");

    assert!(t.pause(GoalPauseReason::User));
    let frozen = t.elapsed_ms();
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(t.elapsed_ms(), frozen, "paused goal must not accrue time");
}

#[test]
fn account_elapsed_flushes_baseline_without_double_counting() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    std::thread::sleep(std::time::Duration::from_millis(150));
    t.account_elapsed();
    let after_first_flush = t.elapsed_ms();
    t.account_elapsed();
    let second_increment = t.elapsed_ms().saturating_sub(after_first_flush);
    assert!(
        second_increment < after_first_flush,
        "immediate second flush must add ~0ms, got {second_increment}ms on top of {after_first_flush}ms"
    );
}

#[test]
fn claim_auto_continue_turn_reserves_until_capped() {
    let mut t = make_tracker();
    assert_eq!(t.claim_auto_continue_turn(2), None, "no goal claims nothing");
    activate_tracker(&mut t);
    assert_eq!(t.auto_continue_turns(), 0);
    assert_eq!(t.claim_auto_continue_turn(2), Some(1));
    assert_eq!(t.claim_auto_continue_turn(2), Some(2));
    assert_eq!(t.claim_auto_continue_turn(2), None, "cap must hold");
    assert_eq!(t.auto_continue_turns(), 2, "failed claim must not consume");
}

#[test]
fn set_and_resume_reset_auto_continue_budget() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    assert_eq!(t.claim_auto_continue_turn(1), Some(1));
    assert_eq!(t.claim_auto_continue_turn(1), None);

    t.pause(GoalPauseReason::User);
    assert!(t.resume(), "resume must succeed");
    assert_eq!(t.auto_continue_turns(), 0, "resume restores the budget");
    assert_eq!(t.claim_auto_continue_turn(1), Some(1));

    activate_tracker(&mut t);
    assert_eq!(t.auto_continue_turns(), 0, "replacement starts fresh");
}

#[test]
fn record_token_observation_ignores_duplicate_and_regressing_totals() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    assert_eq!(t.tokens_used(), 0);
    t.record_token_observation(500);
    assert_eq!(t.tokens_used(), 500);
    t.record_token_observation(500);
    t.record_token_observation(300);
    assert_eq!(t.tokens_used(), 500, "high-water mark must not decrease");
    t.record_token_observation(700);
    assert_eq!(t.tokens_used(), 700);

    let mut fresh = make_tracker();
    activate_tracker(&mut fresh);
    fresh.record_token_observation(-50);
    assert_eq!(fresh.tokens_used(), 0, "usage floors at zero");
}

#[test]
#[cfg(unix)]
fn goal_clear_rejects_a_redirected_session_directory() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("other-session");
    let mut tracker = GoalTracker::new(target.clone());
    tracker.create_goal("other-goal".into(), "Keep this goal".into(), None, 0, "2026-01-01T00:00:00Z".into());
    tracker.persist().unwrap();
    let redirected = root.path().join("session-1");
    symlink(&target, &redirected).unwrap();

    let empty = GoalTracker::new(redirected);
    assert!(empty.persist().is_err());
    assert_eq!(GoalTracker::restore(target).unwrap().objective(), Some("Keep this goal"));
}

#[test]
fn restored_goal_preserves_usage_with_a_new_runloop_counter() {
    let dir = tempfile::tempdir().unwrap();
    let mut tracker = GoalTracker::new(dir.path().to_path_buf());
    tracker.create_goal("goal-1".into(), "Ship it".into(), Some(105), 900, "2026-01-01T00:00:00Z".into());
    tracker.record_token_observation(968);
    tracker.persist().unwrap();

    // Older snapshots can carry a much larger observation cursor from the
    // previous process. Only the charged usage survives process restart.
    let path = dir.path().join("goal/goal.json");
    let mut legacy: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    legacy["token_baseline"] = serde_json::json!(900);
    legacy["last_session_tokens_seen"] = serde_json::json!(968);
    std::fs::write(path, serde_json::to_vec(&legacy).unwrap()).unwrap();

    let mut restored = GoalTracker::restore(dir.path().to_path_buf()).unwrap();
    assert_eq!(restored.status(), Some(GoalStatus::UserPaused));
    restored.record_token_observation(21);
    assert!(restored.resume());
    restored.record_token_observation(57);
    assert_eq!(restored.tokens_used(), 104);
    assert!(!restored.enforce_budget());
    restored.record_token_observation(58);
    assert!(restored.enforce_budget());
}

#[test]
fn goal_restores_paused_even_after_a_previous_resume_left_its_phase_idle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    let mut tracker = GoalTracker::new(path.clone());
    tracker.create_goal("goal-1".into(), "Ship it".into(), None, 350, "2026-01-01T00:00:00Z".into());
    tracker.persist().unwrap();

    let mut reopened = GoalTracker::restore(path.clone()).unwrap();
    assert_eq!(reopened.phase(), Some(GoalPhase::Idle));
    assert!(reopened.resume());
    assert!(reopened.is_active());
    reopened.persist().unwrap();

    let reopened_again = GoalTracker::restore(path).unwrap();
    assert_eq!(reopened_again.status(), Some(GoalStatus::UserPaused));
}

#[test]
fn set_token_budget_stores_clears_and_rejects_without_goal() {
    let mut t = make_tracker();
    assert!(!t.set_token_budget(Some(100)));
    activate_tracker(&mut t);
    assert!(t.set_token_budget(Some(100_000)));
    assert_eq!(t.token_budget(), Some(100_000));
    assert!(t.set_token_budget(None));
    assert_eq!(t.token_budget(), None);
}

#[test]
fn enforce_budget_limits_only_over_budget_active_goals() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    assert!(!t.enforce_budget(), "no budget means no enforcement");

    t.set_token_budget(Some(1000));
    t.record_token_observation(500);
    assert!(!t.enforce_budget(), "under budget stays active");
    t.record_token_observation(1000);
    assert!(t.enforce_budget(), "at-cap must limit");
    assert_eq!(t.status(), Some(GoalStatus::BudgetLimited));

    // A paused over-budget goal keeps the user's explicit state.
    let mut t = make_tracker();
    activate_tracker(&mut t);
    t.set_token_budget(Some(100));
    t.record_token_observation(500);
    assert!(t.pause(GoalPauseReason::User));
    assert!(!t.enforce_budget());
    assert_eq!(t.status(), Some(GoalStatus::UserPaused));
}

#[test]
fn set_objective_replaces_in_place_and_trims() {
    let mut t = make_tracker();
    assert!(!t.set_objective("no goal"), "must fail without a goal");
    activate_tracker(&mut t);
    assert!(t.set_objective("  Ship it  "));
    assert_eq!(t.objective(), Some("Ship it"));
    assert_eq!(t.status(), Some(GoalStatus::Active), "edit must preserve status");
}

#[test]
fn goal_status_labels_cover_every_variant() {
    assert_eq!(GoalStatus::Active.display_name(), "Active");
    assert_eq!(GoalStatus::UserPaused.display_name(), "Paused");
    assert_eq!(GoalStatus::NoProgressPaused.display_name(), "Paused (no progress)");
    assert_eq!(GoalStatus::Blocked.display_name(), "Blocked");
    assert_eq!(GoalStatus::BudgetLimited.display_name(), "Budget limited");
    assert_eq!(GoalStatus::Complete.display_name(), "Complete");
}

#[test]
fn persist_and_restore_round_trip_preserves_paused_goal() {
    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("session-1");
    let mut t = GoalTracker::new(session_dir.clone());
    t.create_goal("goal-1".into(), "Build a widget".into(), Some(100_000), 0, "2026-01-01T00:00:00Z".into());
    t.record_token_observation(250);
    assert!(t.pause_with_message(GoalPauseReason::NoProgress, "Turn failed: auth".into()));
    t.persist().unwrap();

    let restored = GoalTracker::restore(session_dir).unwrap();
    assert!(restored.has_goal());
    assert_eq!(restored.goal_id(), Some("goal-1"));
    assert_eq!(restored.status(), Some(GoalStatus::NoProgressPaused));
    assert_eq!(restored.objective(), Some("Build a widget"));
    assert_eq!(restored.token_budget(), Some(100_000));
    assert_eq!(restored.tokens_used(), 250);
    assert_eq!(restored.pause_message(), Some("Turn failed: auth"));
    assert!(!restored.is_active());
}

#[test]
fn restore_without_snapshot_returns_empty_tracker() {
    let dir = tempfile::tempdir().unwrap();
    let restored = GoalTracker::restore(dir.path().join("fresh")).unwrap();
    assert!(!restored.has_goal());
    assert_eq!(restored.status(), None);
}

#[test]
fn persist_after_clear_removes_snapshot_so_goal_never_resurrects() {
    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("session-1");
    let mut t = GoalTracker::new(session_dir.clone());
    t.create_goal("goal-1".into(), "Build a widget".into(), None, 0, "2026-01-01T00:00:00Z".into());
    t.persist().unwrap();
    assert!(session_dir.join("goal").join("goal.json").exists());

    t.clear();
    t.persist().unwrap();
    let restored = GoalTracker::restore(session_dir).unwrap();
    assert!(!restored.has_goal());
}

#[test]
fn to_goal_updated_event_maps_state_and_cleared() {
    let empty = make_tracker();
    let cleared = empty.to_goal_updated_event();
    assert!(
        matches!(cleared, vtcode_exec_events::ThreadEvent::GoalUpdated(e) if e.goal.is_none()),
        "tracker without a goal must emit a cleared payload"
    );

    let mut t = make_tracker();
    activate_tracker(&mut t);
    match t.to_goal_updated_event() {
        vtcode_exec_events::ThreadEvent::GoalUpdated(e) => {
            let g = e.goal.expect("active goal must emit a snapshot");
            assert_eq!(g.goal_id, "goal-1");
            assert_eq!(g.state, vtcode_exec_events::goal::GoalState::Active);
            assert_eq!(g.objective, "Build a widget");
            assert_eq!(g.token_budget, Some(100_000));
        }
        other => panic!("expected GoalUpdated, got {other:?}"),
    }

    t.pause(GoalPauseReason::NoProgress);
    let paused = t.to_goal_updated_event();
    assert!(
        matches!(paused, vtcode_exec_events::ThreadEvent::GoalUpdated(e) if e.goal.as_ref().is_some_and(|g| g.state == vtcode_exec_events::goal::GoalState::Paused)),
        "fine-grained pause reasons must collapse to Paused on the wire"
    );
}

#[test]
fn restore_demotes_in_flight_active_goal_to_paused() {
    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("session-1");
    let mut t = GoalTracker::new(session_dir.clone());
    t.create_goal("goal-1".into(), "Build a widget".into(), None, 0, "2026-01-01T00:00:00Z".into());
    t.persist().unwrap();

    let restored = GoalTracker::restore(session_dir).unwrap();
    assert_eq!(restored.status(), Some(GoalStatus::UserPaused));
    assert!(!restored.is_active());
}

#[test]
fn residual_streak_counts_repeats_and_restarts_on_new_work() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    assert_eq!(t.record_turn_residual(Some("visual pass".into())), 1);
    assert_eq!(t.record_turn_residual(Some("visual pass".into())), 2);
    assert_eq!(t.record_turn_residual(Some("visual pass".into())), 3);
    assert_eq!(t.record_turn_residual(Some("wire the toggle".into())), 1, "new remaining work restarts");
    assert_eq!(t.record_turn_residual(None), 0, "no residual clears the streak");
    assert_eq!(t.record_turn_residual(Some("wire the toggle".into())), 1, "a cleared streak forgets the old work");
}

#[test]
fn resume_create_and_finish_reset_the_residual_streak() {
    let mut t = make_tracker();
    activate_tracker(&mut t);
    t.record_turn_residual(Some("same".into()));
    t.record_turn_residual(Some("same".into()));
    assert!(t.pause(GoalPauseReason::NoProgress));
    assert_eq!(t.stall_turns(), 2, "pausing keeps the evidence visible");
    assert!(t.resume());
    assert_eq!(t.stall_turns(), 0);
    assert_eq!(t.record_turn_residual(Some("same".into())), 1, "resume grants a fresh streak");

    t.record_turn_residual(Some("same".into()));
    assert!(t.complete());
    assert_eq!(t.stall_turns(), 0);

    activate_tracker(&mut t);
    assert_eq!(t.stall_turns(), 0);
    assert!(t.snapshot().unwrap().stall_fingerprint.is_none());
}

#[test]
fn record_turn_residual_without_goal_is_noop() {
    let mut t = make_tracker();
    assert_eq!(t.record_turn_residual(Some("x".into())), 0);
    assert_eq!(t.stall_turns(), 0);
}

/// A `goal.json` written before the classifier, verifier, and strategist
/// fields were retired (shape taken from a real stuck-loop session).
const LEGACY_GOAL_JSON: &str = r#"{"goal_id":"goal-60b9","objective":"Continue improving.","status":"user_paused","phase":"executing","token_budget":null,"elapsed_ms":2740979,"created_at":"2026-12-04T03:14:19.059362+00:00","current_subagent_id":null,"current_subagent_role":null,"total_worker_rounds":0,"total_verify_rounds":0,"tokens_used_high_water":44788788,"parent_tokens_spent":0,"history":[{"timestamp":"2026-12-04T03:14:19.059367+00:00","event":"goal_created"},{"timestamp":"2026-12-04T03:20:00+00:00","event":"worker_started","round":2,"unmet":["x"]},{"timestamp":"2026-12-04T04:00:00.060964+00:00","event":"goal_paused","detail":"turn_stopped"}],"pause_message":"Turn stopped; resume to continue.","classifier_stall_count":2,"classifier_runs_attempted":0,"rounds_since_verify":0,"consecutive_not_achieved":0,"auto_continue_turns":11,"last_strategist_fired_at":0,"strategist_cap_bonus":0,"last_gap_fingerprint":"remaining visual pass"}"#;

#[test]
fn legacy_snapshot_restores_paused_with_stall_state_and_resumes_fresh() {
    let dir = tempfile::tempdir().unwrap();
    let session_dir = dir.path().join("session-legacy");
    std::fs::create_dir_all(session_dir.join("goal")).unwrap();
    std::fs::write(session_dir.join("goal").join("goal.json"), LEGACY_GOAL_JSON).unwrap();

    let mut restored = GoalTracker::restore(session_dir.clone()).unwrap();
    assert_eq!(restored.status(), Some(GoalStatus::UserPaused));
    assert_eq!(restored.phase(), Some(GoalPhase::Idle));
    assert_eq!(restored.tokens_used(), 44_788_788);
    assert_eq!(restored.auto_continue_turns(), 11);
    assert_eq!(restored.stall_turns(), 2, "classifier_stall_count aliases the stall streak");
    assert_eq!(
        restored.snapshot().unwrap().stall_fingerprint.as_deref(),
        Some("remaining visual pass"),
        "last_gap_fingerprint aliases the stall fingerprint"
    );

    assert!(restored.resume());
    assert_eq!(restored.auto_continue_turns(), 0);
    assert_eq!(restored.stall_turns(), 0);
    restored.persist().unwrap();
    let rewritten = std::fs::read_to_string(session_dir.join("goal").join("goal.json")).unwrap();
    for retired in [
        "classifier_runs_attempted",
        "strategist_cap_bonus",
        "current_subagent_id",
        "\"round\"",
    ] {
        assert!(!rewritten.contains(retired), "retired key {retired} must not be written back");
    }
    let reread = GoalTracker::restore(session_dir).unwrap();
    assert_eq!(reread.objective(), Some("Continue improving."));
}
