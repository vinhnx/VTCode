/// Build model status with all context indicators including spooled files
fn build_model_status_with_context_and_spooled(
    thread_context: Option<&str>,
    is_cancelling: bool,
    spooled_files: Option<usize>,
) -> Option<String> {
    let default_state = InputStatusState::default();
    join_status_components(auto_status_components(thread_context, is_cancelling, spooled_files, &default_state))
}

use super::{
    InputStatusState, auto_status_components, cached_cleaned_reasoning, cached_model_display, clear_input_status,
    invalidate_for_config_reload, join_status_components, status_line_shows_clock, sync_terminal_title,
    update_thread_context,
};
use vtcode_core::config::StatusLineConfig;
use vtcode_core::exec::events::goal::{GoalSnapshot, GoalState};
use vtcode_ui::tui::app::{InlineCommand, InlineHandle};

fn drain_commands(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<InlineCommand>) -> Vec<InlineCommand> {
    let mut commands = Vec::new();
    while let Ok(command) = receiver.try_recv() {
        commands.push(command);
    }
    commands
}

#[test]
fn status_line_shows_thread_context() {
    let status = build_model_status_with_context_and_spooled(Some("main"), false, None);

    assert_eq!(status.as_deref(), Some("main"));
}

#[test]
fn clearing_input_status_marks_the_cached_layout_for_resync() {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut state = InputStatusState {
        left: Some("stale loading".to_string()),
        right: Some("model".to_string()),
        ..Default::default()
    };

    clear_input_status(&handle, &mut state);

    assert!(state.left.is_none());
    assert!(state.right.is_none());
    assert!(state.status_dirty);
    assert!(state.input_status_sync_pending);
    assert!(matches!(
        receiver.try_recv().expect("status clear command"),
        InlineCommand::SetInputStatus { left: None, right: None }
    ));
}

#[test]
fn status_line_shows_spooled_files() {
    let status = build_model_status_with_context_and_spooled(None, false, Some(3));

    assert_eq!(status.as_deref(), Some("3 spooled"));
}

#[test]
fn thread_context_keeps_zero_active_subagent_count_visible() {
    let mut state = InputStatusState::default();
    update_thread_context(&mut state, "main", 0);

    assert_eq!(state.thread_context.as_deref(), Some("main"));
}

#[test]
fn thread_context_shows_compact_agent_badge_when_present() {
    let mut state = InputStatusState::default();
    update_thread_context(&mut state, "main", 2);

    assert_eq!(state.thread_context.as_deref(), Some("main · 2 agents"));
}

#[test]
fn status_line_shows_clock_when_set() {
    let state = InputStatusState {
        clock: Some("14:30:05".to_string()),
        ..Default::default()
    };

    let components = auto_status_components(None, false, None, &state);

    assert_eq!(components, vec!["14:30:05"]);
}

#[test]
fn status_line_clock_respects_show_clock_config() {
    assert!(!status_line_shows_clock(None), "unset config defaults to hiding the clock");

    let on = StatusLineConfig { show_clock: true, ..StatusLineConfig::default() };
    assert!(status_line_shows_clock(Some(&on)));

    let off = StatusLineConfig { show_clock: false, ..StatusLineConfig::default() };
    assert!(!status_line_shows_clock(Some(&off)));
}

#[test]
fn clock_second_ticked_returns_true_on_first_call() {
    let mut state = InputStatusState::default();
    assert!(super::clock_second_ticked(&mut state), "first call must report a tick");
    assert!(state.last_clock_second.is_some(), "second should be tracked");
}

#[test]
fn clock_second_ticked_returns_false_within_same_second() {
    let mut state = InputStatusState::default();
    super::clock_second_ticked(&mut state);
    // A second call within the same second must not report a tick.
    assert!(!super::clock_second_ticked(&mut state), "same-second call must not tick");
}

#[test]
fn update_spooled_files_count_sets_dirty_only_on_change() {
    let mut state = InputStatusState::default();
    super::update_spooled_files_count(&mut state, 3);
    assert!(state.status_dirty, "first set must mark dirty");

    state.status_dirty = false;
    super::update_spooled_files_count(&mut state, 3);
    assert!(!state.status_dirty, "unchanged value must not mark dirty");

    super::update_spooled_files_count(&mut state, 5);
    assert!(state.status_dirty, "changed value must mark dirty");
}

#[test]
fn update_context_budget_sets_dirty_only_on_change() {
    let mut state = InputStatusState::default();
    super::update_context_budget(&mut state, 1000, 10_000);
    assert!(state.status_dirty, "first set must mark dirty");

    state.status_dirty = false;
    super::update_context_budget(&mut state, 1000, 10_000);
    assert!(!state.status_dirty, "unchanged values must not mark dirty");

    super::update_context_budget(&mut state, 2000, 10_000);
    assert!(state.status_dirty, "changed used tokens must mark dirty");
}

#[test]
fn clock_string_second_cleared_when_clock_hidden() {
    // Simulate a prior formatted clock.
    let mut state = InputStatusState {
        clock: Some("14:30:05".to_string()),
        clock_string_second: Some(1234567890),
        ..Default::default()
    };

    // When show_clock is false, the clock and its tracking second must clear.
    let off = StatusLineConfig { show_clock: false, ..StatusLineConfig::default() };
    super::update_clock(&mut state, status_line_shows_clock(Some(&off)));

    assert!(state.clock.is_none(), "clock must clear when disabled");
    assert!(state.clock_string_second.is_none(), "clock second must clear when disabled");
}

#[test]
fn model_cache_invalidates_on_change() {
    let mut state = InputStatusState::default();
    let model_a = "claude-sonnet-4-20250514";
    let model_b = "gpt-4o";

    let display_a = cached_model_display(&mut state, model_a).to_string();

    assert_eq!(state.cached_model_input.as_deref(), Some(model_a), "input must be cached");
    assert!(state.cached_model_display.is_some(), "display must be cached");

    let display_a_again = cached_model_display(&mut state, model_a);
    assert_eq!(display_a, display_a_again, "same model must produce same display");

    let display_b = cached_model_display(&mut state, model_b).to_string();

    assert_eq!(state.cached_model_input.as_deref(), Some(model_b), "cache must update to new model");
    assert_ne!(display_a, display_b, "different models must produce different display names");
}

#[test]
fn reasoning_cache_invalidates_on_change() {
    let mut state = InputStatusState::default();
    let reasoning_a = "high";
    let reasoning_b = "low";

    let cleaned_a = cached_cleaned_reasoning(&mut state, reasoning_a).to_string();

    assert_eq!(state.cached_reasoning_input.as_deref(), Some(reasoning_a), "input must be cached");

    let cleaned_a_again = cached_cleaned_reasoning(&mut state, reasoning_a);
    assert_eq!(cleaned_a, cleaned_a_again, "same reasoning must produce same cleaned text");

    let cleaned_b = cached_cleaned_reasoning(&mut state, reasoning_b).to_string();

    assert_eq!(state.cached_reasoning_input.as_deref(), Some(reasoning_b), "cache must update");
    assert_ne!(cleaned_a, cleaned_b, "different reasoning must produce different cleaned text");
}

#[test]
fn title_dedup_fields_start_empty() {
    let state = InputStatusState::default();
    assert!(state.last_title_items.is_none(), "title items cache must start empty");
    assert!(state.last_title_thread_label.is_none(), "title thread label cache must start empty");
    assert!(state.last_title_git_branch.is_none(), "title git branch cache must start empty");
}

#[test]
fn config_reload_invalidates_status_refresh_gates() {
    let mut state = InputStatusState {
        last_git_refresh: Some(std::time::Instant::now()),
        last_command_refresh: Some(std::time::Instant::now()),
        command_value: Some("stale status".to_string()),
        ..Default::default()
    };

    invalidate_for_config_reload(&mut state);

    assert!(state.status_dirty, "configuration changes must force a status refresh");
    assert!(state.last_git_refresh.is_none(), "Git visibility may have changed");
    assert!(state.last_command_refresh.is_none(), "a command/config change must run immediately");
    assert!(state.command_value.is_none(), "stale command output must not survive reload");
}

#[tokio::test]
async fn configured_status_modes_and_command_reload_preserve_existing_options() {
    use vtcode_core::config::StatusLineMode;

    struct StatusLineCase {
        mode: StatusLineMode,
        command: Option<&'static str>,
        expected_left: Option<&'static str>,
        expected_right: Option<&'static str>,
    }

    let workspace = tempfile::tempdir().unwrap();
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut state = InputStatusState {
        thread_context: Some("configured thread".into()),
        ..Default::default()
    };
    for case in [
        StatusLineCase {
            mode: StatusLineMode::Auto,
            command: None,
            expected_left: None,
            expected_right: Some("configured thread"),
        },
        StatusLineCase {
            mode: StatusLineMode::Command,
            command: Some("printf 'Running custom dashboard\\n'"),
            expected_left: Some("Running custom dashboard"),
            expected_right: None,
        },
        StatusLineCase {
            mode: StatusLineMode::Command,
            command: Some("printf 'custom reloaded\\n'"),
            expected_left: Some("custom reloaded"),
            expected_right: None,
        },
        StatusLineCase {
            mode: StatusLineMode::Hidden,
            command: None,
            expected_left: None,
            expected_right: None,
        },
        StatusLineCase {
            mode: StatusLineMode::Command,
            command: None,
            expected_left: None,
            expected_right: Some("configured thread"),
        },
        StatusLineCase {
            mode: StatusLineMode::Command,
            command: Some(" "),
            expected_left: None,
            expected_right: Some("configured thread"),
        },
        StatusLineCase {
            mode: StatusLineMode::Unknown,
            command: None,
            expected_left: None,
            expected_right: Some("configured thread"),
        },
    ] {
        let config = StatusLineConfig {
            mode: case.mode,
            command: case.command.map(str::to_owned),
            refresh_interval_ms: 3_600_000,
            command_timeout_ms: 2_000,
            show_clock: false,
        };
        invalidate_for_config_reload(&mut state);
        super::update_input_status_if_changed(
            &handle,
            workspace.path(),
            "gpt-6.1-sol",
            "high",
            Some(&config),
            &mut state,
        )
        .await
        .unwrap();
        match receiver.try_recv().unwrap() {
            InlineCommand::SetConfiguredInputStatus { left, right } => {
                assert_eq!(left.as_deref(), case.expected_left);
                assert_eq!(right.as_deref(), case.expected_right);
            }
            _ => panic!("expected configured status command"),
        }
        assert!(state.clock.is_none(), "show_clock=false must remain effective");
        assert!(receiver.try_recv().is_err(), "one atomic configured update");
        super::update_input_status_if_changed(
            &handle,
            workspace.path(),
            "gpt-6.1-sol",
            "high",
            Some(&config),
            &mut state,
        )
        .await
        .unwrap();
        assert!(receiver.try_recv().is_err(), "unchanged status must stay deduplicated");
    }
}

#[test]
fn terminal_title_sync_only_sends_changed_values() {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let handle = InlineHandle::new_for_tests(sender);
    let mut state = InputStatusState::default();
    let title_items = vec!["directory".to_string(), "model".to_string()];

    state.thread_context = Some("main".to_string());
    state.git_summary =
        Some(crate::agent::runloop::git::GitStatusSummary { branch: "feature/login".to_string(), dirty: false });

    sync_terminal_title(&handle, &mut state, Some(&title_items));

    let initial_commands = drain_commands(&mut receiver);
    assert_eq!(initial_commands.len(), 3, "each initial title field should be sent once");
    for command in initial_commands {
        match command {
            InlineCommand::SetTerminalTitleItems { items } => assert_eq!(items, Some(title_items.clone())),
            InlineCommand::SetTerminalTitleThreadLabel { label } => assert_eq!(label.as_deref(), Some("main")),
            InlineCommand::SetTerminalTitleGitBranch { branch } => {
                assert_eq!(branch.as_deref(), Some("feature/login"));
            }
            _ => panic!("unexpected command in terminal title sync"),
        }
    }

    sync_terminal_title(&handle, &mut state, Some(&title_items));
    assert!(receiver.try_recv().is_err(), "unchanged title fields must not enqueue commands");

    state.git_summary.as_mut().expect("git summary set above").branch = "develop".to_string();
    sync_terminal_title(&handle, &mut state, Some(&title_items));
    match receiver.try_recv() {
        Ok(InlineCommand::SetTerminalTitleGitBranch { branch }) => {
            assert_eq!(branch.as_deref(), Some("develop"));
        }
        Ok(_) => panic!("only the changed branch should be sent"),
        Err(error) => panic!("changed branch was not sent: {error}"),
    }
    assert!(receiver.try_recv().is_err(), "only changed title fields should enqueue commands");
}

#[test]
fn blocked_status_indicator_appears_when_blocked() {
    let mut state = InputStatusState::default();
    let normal_components = auto_status_components(Some("main"), false, None, &state);
    assert!(!normal_components.contains(&"[BLOCKED]".to_string()));

    state.is_blocked = true;
    let blocked_components = auto_status_components(Some("main"), false, None, &state);
    assert!(blocked_components.contains(&"[BLOCKED]".to_string()));
}

fn goal_snapshot(state: GoalState) -> GoalSnapshot {
    GoalSnapshot {
        goal_id: "goal-1".to_string(),
        state,
        objective: "Ship the release".to_string(),
        elapsed_ms: 65_000,
        tokens_used: 250,
        token_budget: Some(1000),
        pause_message: None,
    }
}

#[test]
fn status_line_shows_active_goal_with_compact_budget_usage() {
    let mut state = InputStatusState::default();
    super::update_goal_status(&mut state, Some(&goal_snapshot(GoalState::Active)));
    assert!(state.status_dirty, "new goal must mark dirty");

    let components = auto_status_components(None, false, None, &state);
    let segment = components
        .iter()
        .find(|part| part.starts_with("Pursuing goal"))
        .expect("goal segment shown");
    assert_eq!(segment, "Pursuing goal (250 / 1.0K)");
}

#[test]
fn status_line_shows_active_goal_elapsed_without_budget() {
    let snapshot = GoalSnapshot {
        token_budget: None,
        ..goal_snapshot(GoalState::Active)
    };
    let mut state = InputStatusState::default();
    super::update_goal_status(&mut state, Some(&snapshot));

    let components = auto_status_components(None, false, None, &state);
    let segment = components
        .iter()
        .find(|part| part.starts_with("Pursuing goal"))
        .expect("active segment shown");
    assert_eq!(segment, "Pursuing goal (1m 5s)");
}

#[test]
fn status_line_shows_paused_goal_with_resume_hint() {
    let snapshot = GoalSnapshot {
        token_budget: None,
        ..goal_snapshot(GoalState::Paused)
    };
    let mut state = InputStatusState::default();
    super::update_goal_status(&mut state, Some(&snapshot));

    let components = auto_status_components(None, false, None, &state);
    let segment = components
        .iter()
        .find(|part| part.starts_with("Goal paused"))
        .expect("paused segment shown");
    assert_eq!(segment, "Goal paused (/goal resume)");
}

#[test]
fn status_line_shows_terminal_goal_outcomes() {
    for (state, expected) in [
        (GoalState::Complete, "Goal achieved (250 tokens)"),
        (GoalState::Blocked, "Goal stalled (/goal resume)"),
        (GoalState::BudgetLimited, "Goal unmet (250 / 1.0K tokens)"),
    ] {
        let mut status = InputStatusState::default();
        super::update_goal_status(&mut status, Some(&goal_snapshot(state)));
        assert!(status.goal.is_some(), "terminal state {state:?} must persist");
        let components = auto_status_components(None, false, None, &status);
        assert!(
            components.iter().any(|part| part == expected),
            "terminal state {state:?} renders {expected}: {components:?}"
        );
    }

    let mut unknown = InputStatusState::default();
    super::update_goal_status(&mut unknown, Some(&goal_snapshot(GoalState::Unknown)));
    assert!(unknown.goal.is_some(), "unknown state persists in state");
    let components = auto_status_components(None, false, None, &unknown);
    assert!(
        components
            .iter()
            .all(|part| !part.starts_with("Goal") && !part.starts_with("Pursuing")),
        "unknown state must not render: {components:?}"
    );

    let blank = GoalSnapshot {
        objective: "   ".to_string(),
        ..goal_snapshot(GoalState::Active)
    };
    let mut status = InputStatusState::default();
    super::update_goal_status(&mut status, Some(&blank));
    assert!(status.goal.is_none(), "blank objective must not persist");
}

#[test]
fn format_tokens_compact_matches_codex_buckets() {
    assert_eq!(super::format_tokens_compact(0), "0");
    assert_eq!(super::format_tokens_compact(999), "999");
    assert_eq!(super::format_tokens_compact(1000), "1.0K");
    assert_eq!(super::format_tokens_compact(12_500), "12.5K");
    assert_eq!(super::format_tokens_compact(1_000_000), "1.0M");
}

#[test]
fn update_goal_status_marks_dirty_only_on_change() {
    let mut state = InputStatusState::default();
    let snapshot = goal_snapshot(GoalState::Active);
    super::update_goal_status(&mut state, Some(&snapshot));
    assert!(state.status_dirty, "first set must mark dirty");

    state.status_dirty = false;
    super::update_goal_status(&mut state, Some(&snapshot));
    assert!(!state.status_dirty, "unchanged snapshot must not mark dirty");

    super::update_goal_status(&mut state, None);
    assert!(state.status_dirty, "cleared goal must mark dirty");
}

#[test]
fn goal_status_dirty_tracks_visible_changes_but_keeps_latest_snapshot() {
    let mut status = InputStatusState::default();
    let mut goal = GoalSnapshot {
        token_budget: None,
        elapsed_ms: 1_100,
        ..goal_snapshot(GoalState::Active)
    };
    super::update_goal_status(&mut status, Some(&goal));
    status.status_dirty = false;

    goal.elapsed_ms = 1_999;
    goal.pause_message = Some("not shown".to_string());
    super::update_goal_status(&mut status, Some(&goal));
    assert!(!status.status_dirty);
    assert_eq!(status.goal.as_ref(), Some(&goal));

    goal.elapsed_ms = 2_000;
    super::update_goal_status(&mut status, Some(&goal));
    assert!(status.status_dirty);
    assert_eq!(super::goal_status_segment(status.goal.as_ref()).as_deref(), Some("Pursuing goal (2s)"));

    goal.token_budget = Some(1_000);
    super::update_goal_status(&mut status, Some(&goal));
    status.status_dirty = false;
    goal.elapsed_ms = 99_000;
    super::update_goal_status(&mut status, Some(&goal));
    assert!(!status.status_dirty);
    assert_eq!(status.goal.as_ref(), Some(&goal));

    goal.state = GoalState::Paused;
    super::update_goal_status(&mut status, Some(&goal));
    assert!(status.status_dirty);
    status.status_dirty = false;
    goal.tokens_used += 5;
    super::update_goal_status(&mut status, Some(&goal));
    assert!(!status.status_dirty);

    goal.state = GoalState::Unknown;
    super::update_goal_status(&mut status, Some(&goal));
    assert!(status.status_dirty);
    status.status_dirty = false;
    super::update_goal_status(&mut status, None);
    assert!(!status.status_dirty, "clearing an invisible goal does not change the segment");
    assert!(status.goal.is_none());
}
