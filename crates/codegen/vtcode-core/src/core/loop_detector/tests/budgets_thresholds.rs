use super::*;

// --- Global readonly budget tests ---

#[test]
fn global_readonly_budget_fires_at_limit() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    let mut saw_hard_stop = false;

    // Make MAX_TOTAL_READONLY_CALLS calls with different args to avoid per-tool detection
    for i in 0..MAX_TOTAL_READONLY_CALLS {
        let args = json!({"query": format!("pattern_{i}"), "path": "src/"});
        if let Some(msg) = detector.record_call(tools::CODE_SEARCH, &args)
            && msg.contains("global read-only budget")
        {
            saw_hard_stop = true;
            break;
        }
    }

    assert!(saw_hard_stop, "Global readonly budget should fire at {MAX_TOTAL_READONLY_CALLS}");
    assert!(detector.is_hard_limit_exceeded(tools::CODE_SEARCH));
}
#[test]
fn global_readonly_budget_counts_across_different_tools() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    let mut hard_stop_count = 0;

    // Alternate between code_search and file_operation to evade per-tool limits.
    for i in 0..MAX_TOTAL_READONLY_CALLS + 5 {
        if i % 2 == 0 {
            let args = json!({"query": format!("p_{i}"), "path": "src/"});
            if let Some(msg) = detector.record_call(tools::CODE_SEARCH, &args)
                && msg.contains("global read-only budget")
            {
                hard_stop_count += 1;
            }
        } else {
            let args = json!({"action": "read", "path": format!("src/file_{i}.rs")});
            if let Some(msg) = detector.record_call(tools::UNIFIED_FILE, &args)
                && msg.contains("global read-only budget")
            {
                hard_stop_count += 1;
            }
        }
    }

    assert!(hard_stop_count > 0, "Global budget should fire when alternating tools");
    assert_eq!(detector.total_readonly_calls(), MAX_TOTAL_READONLY_CALLS + 5);
}
#[test]
fn exhausted_global_readonly_budget_blocks_every_tool_and_says_so() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    for i in 0..MAX_TOTAL_READONLY_CALLS {
        let args = json!({"query": format!("p_{i}"), "path": "src/"});
        detector.record_call(tools::CODE_SEARCH, &args);
    }

    let edit = json!({"path": "src/new.rs", "content": "fn main() {}"});
    let msg = detector
        .record_call(tools::WRITE_FILE, &edit)
        .expect("an edit after the budget is exhausted is also stopped");
    assert!(msg.starts_with(HARD_STOP_PREFIX), "{msg}");
    assert!(
        msg.contains("so every further tool call this turn is blocked, including edits and commands."),
        "{msg}"
    );
    assert!(!msg.contains("further read-only calls are blocked"), "{msg}");
}
#[test]
fn global_readonly_budget_warns_once_near_limit_without_hard_stop() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    let mut warnings = Vec::new();

    // Interleave a mutating call after every second read so the navigation
    // streak resets and only the global budget can speak.
    for i in 0..MAX_TOTAL_READONLY_CALLS {
        let args = json!({"query": format!("pattern_{i}"), "path": "src/"});
        if let Some(msg) = detector.record_call(tools::CODE_SEARCH, &args)
            && msg.starts_with(READONLY_BUDGET_WARNING_PREFIX)
        {
            // The warning call itself must execute: no hard stop recorded yet.
            assert!(
                !detector.is_hard_limit_exceeded(tools::CODE_SEARCH),
                "near-limit warning must not hard-stop the tool at warning time (call {i})"
            );
            warnings.push((i, msg));
        }
        if i % 2 == 1 {
            let edit = json!({"path": format!("src/edit_{i}.rs"), "content": "fn x() {}"});
            let msg = detector.record_call(tools::WRITE_FILE, &edit);
            assert!(
                !msg.as_deref().is_some_and(|m| m.starts_with(READONLY_BUDGET_WARNING_PREFIX)),
                "mutating calls must not re-fire the near-limit warning: {msg:?}"
            );
        }
    }

    assert_eq!(warnings.len(), 1, "near-limit warning fires exactly once: {warnings:?}");
    // Fires at the first safe return point once five usable reads remain
    // (total 24 of 30; the 30th call itself is blocked). An earlier detector
    // may preempt that exact call, so the index is bounded, not exact.
    assert!(warnings[0].0 <= 24, "warning must fire by call 24: {}", warnings[0].1);
    // The stated count must match the usable reads left at fire time:
    // after call index i the total is i+1, so 29-(i+1) usable reads remain.
    let expected_remaining = 28 - warnings[0].0;
    assert!(
        warnings[0].1.contains(&format!("{expected_remaining} more read-only call")),
        "stated count must be accurate at fire time: {}",
        warnings[0].1
    );
    assert!(warnings[0].1.contains("(limit: 30)"), "{}", warnings[0].1);
    assert!(!warnings[0].1.starts_with(HARD_STOP_PREFIX), "{}", warnings[0].1);
    assert!(
        !warnings[0].1.contains("global read-only budget is exhausted"),
        "warning must not read as the hard stop: {}",
        warnings[0].1
    );
    assert!(detector.is_hard_limit_exceeded(tools::CODE_SEARCH));
}
#[test]
fn subagent_readonly_budget_warns_near_its_own_limit() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    detector.set_subagent_mode(true);
    let mut warning = None;
    for i in 0..SUBAGENT_MAX_TOTAL_READONLY_CALLS {
        let args = json!({"query": format!("pattern_{i}"), "path": "src/"});
        if let Some(msg) = detector.record_call(tools::CODE_SEARCH, &args)
            && msg.starts_with(READONLY_BUDGET_WARNING_PREFIX)
        {
            warning = Some((i, msg));
        }
        if i % 2 == 1 {
            let edit = json!({"path": format!("src/edit_{i}.rs"), "content": "fn x() {}"});
            detector.record_call(tools::WRITE_FILE, &edit);
        }
    }
    let (index, msg) = warning.expect("subagent near-limit warning fires");
    assert!(index <= 14, "warning fires by call 14 of 20: {msg}");
    assert!(msg.contains("(limit: 20)"), "{msg}");
}
#[test]
fn readonly_budget_warning_does_not_delay_navigation_hard_stop() {
    // Consecutive reads: the read that would cross the near-limit point is
    // also past the navigation streak, so the hard stop must win on that
    // call instead of deferring by one.
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    let mut hard_stop_at = None;
    // Spend 20 reads interleaved with mutations (streak never reaches 3+).
    for i in 0..20 {
        let args = json!({"query": format!("spend_{i}"), "path": "src/"});
        detector.record_call(tools::CODE_SEARCH, &args);
        let edit = json!({"path": format!("src/spend_{i}.rs"), "content": "fn x() {}"});
        detector.record_call(tools::WRITE_FILE, &edit);
    }
    // Consecutive reads from total 20: reads 21-23 warn navigation at streak
    // 4; the near-limit equality (total 24) lands inside the streak, and the
    // navigation hard stop at streak 7 (total 27) must fire on its own call.
    for i in 0..10 {
        let args = json!({"query": format!("final_{i}"), "path": "src/"});
        if let Some(msg) = detector.record_call(tools::CODE_SEARCH, &args)
            && msg.starts_with(HARD_STOP_PREFIX)
        {
            hard_stop_at = Some((i, msg));
            break;
        }
    }
    let (index, msg) = hard_stop_at.expect("navigation hard stop fires");
    assert_eq!(index, 6, "hard stop on the seventh consecutive read: {msg}");
    assert!(msg.contains("consecutive read-only calls"), "{msg}");
}
#[test]
fn readonly_budget_warning_never_replaces_global_hard_stop() {
    // Drive the total to the budget through consecutive reads (navigation
    // hard stops defer the warning, so it never fires), then reset the
    // streak with a mutation. The next read is past the budget: the global
    // hard stop must fire on that call, not the near-limit warning.
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    for i in 0..MAX_TOTAL_READONLY_CALLS {
        let args = json!({"query": format!("pattern_{i}"), "path": "src/"});
        let msg = detector.record_call(tools::CODE_SEARCH, &args);
        assert!(
            !msg.as_deref().is_some_and(|m| m.starts_with(READONLY_BUDGET_WARNING_PREFIX)),
            "warning must stay deferred behind navigation hard stops (call {i}): {msg:?}"
        );
    }
    let edit = json!({"path": "src/reset_streak.rs", "content": "fn x() {}"});
    detector.record_call(tools::WRITE_FILE, &edit);

    let args = json!({"query": "one_too_many", "path": "src/"});
    let msg = detector
        .record_call(tools::CODE_SEARCH, &args)
        .expect("past-budget read is hard-stopped");
    assert!(msg.starts_with(HARD_STOP_PREFIX), "{msg}");
    assert!(msg.contains("global read-only budget is exhausted"), "{msg}");
}
#[test]
fn global_readonly_budget_resets_on_reset() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);

    // Make some readonly calls
    for i in 0..10 {
        let args = json!({"query": format!("p_{i}"), "path": "src/"});
        detector.record_call(tools::CODE_SEARCH, &args);
    }
    assert_eq!(detector.total_readonly_calls(), 10);

    detector.reset();
    assert_eq!(detector.total_readonly_calls(), 0);
}
#[test]
fn global_readonly_budget_not_incremented_by_mutating_tools() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);

    // Make mutating calls
    for i in 0..5 {
        let args = json!({"path": format!("src/file_{i}.rs"), "content": "fn main() {}"});
        detector.record_call(tools::WRITE_FILE, &args);
    }

    assert_eq!(detector.total_readonly_calls(), 0);
}
#[test]
fn lowered_navigation_loop_thresholds() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);

    // Make 3 read-only calls (below threshold)
    for i in 0..3 {
        let args = json!({"query": format!("p_{i}"), "path": "src/"});
        assert!(detector.record_call(tools::CODE_SEARCH, &args).is_none(), "Call {i} should not trigger warning");
    }

    // 4th call should trigger navigation loop warning (streak hits 4)
    let args = json!({"query": "p_4", "path": "src/"});
    let warning = detector.record_call(tools::CODE_SEARCH, &args);
    assert!(warning.is_some(), "Navigation loop warning should fire at streak 4");
    assert!(warning.unwrap().contains("Navigation loop detected"));
}
#[test]
fn navigation_hard_stop_at_lowered_threshold() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);

    // Make 7 read-only calls (new hard stop threshold)
    for i in 0..6 {
        let args = json!({"query": format!("p_{i}"), "path": "src/"});
        detector.record_call(tools::CODE_SEARCH, &args);
    }

    // 7th call should trigger HARD STOP
    let args = json!({"query": "p_7", "path": "src/"});
    let warning = detector.record_call(tools::CODE_SEARCH, &args);
    assert!(warning.is_some(), "Navigation hard stop should fire at streak 7");
    let msg = warning.unwrap();
    assert!(msg.contains(HARD_STOP_PREFIX), "Expected hard stop: {msg}");
    assert!(detector.is_hard_limit_exceeded(tools::CODE_SEARCH));
}
#[test]
fn subagent_navigation_hard_stop_at_5() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    detector.set_subagent_mode(true);

    // Make 4 read-only calls (subagent warning at 3, but no hard stop yet)
    for i in 0..4 {
        let args = json!({"query": format!("p_{i}"), "path": "src/"});
        detector.record_call(tools::CODE_SEARCH, &args);
    }

    // 5th call should trigger HARD STOP for subagent
    let args = json!({"query": "p_5", "path": "src/"});
    let warning = detector.record_call(tools::CODE_SEARCH, &args);
    assert!(warning.is_some(), "Subagent navigation hard stop should fire at streak 5");
    let msg = warning.unwrap();
    assert!(msg.contains(HARD_STOP_PREFIX), "Expected hard stop: {msg}");
}
#[test]
fn subagent_readonly_budget_at_20() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    detector.set_subagent_mode(true);

    // Make 20 read-only calls with different args to avoid per-tool detection
    for i in 0..20 {
        let args = json!({"query": format!("unique_{i}"), "path": "src/"});
        detector.record_call(tools::CODE_SEARCH, &args);
    }

    // 21st call should trigger global budget HARD STOP
    let args = json!({"query": "final", "path": "src/"});
    let warning = detector.record_call(tools::CODE_SEARCH, &args);
    assert!(warning.is_some(), "Subagent global read-only budget should fire at 20");
    let msg = warning.unwrap();
    assert!(msg.contains("global read-only budget is exhausted"), "Expected budget exhaustion: {msg}");
    assert!(msg.contains("limit: 20"), "Expected limit 20 in message: {msg}");
}
#[test]
fn main_agent_readonly_budget_still_30() {
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    // NOT setting subagent mode -- default is false

    // Make 30 read-only calls
    for i in 0..30 {
        let args = json!({"query": format!("unique_{i}"), "path": "src/"});
        detector.record_call(tools::CODE_SEARCH, &args);
    }

    // 31st call should trigger global budget HARD STOP
    let args = json!({"query": "final", "path": "src/"});
    let warning = detector.record_call(tools::CODE_SEARCH, &args);
    assert!(warning.is_some(), "Main agent global read-only budget should fire at 30");
    let msg = warning.unwrap();
    assert!(msg.contains("limit: 30"), "Expected limit 30 in message: {msg}");
}

#[test]
fn extreme_custom_limit_does_not_overflow_hard_limit_math() {
    let mut detector = LoopDetector::new();
    detector.set_tool_limit("custom_tool", usize::MAX);
    // Release builds keep `overflow-checks = true`: `limit * 2` must saturate.
    let warning = detector.record_call("custom_tool", &json!({"a": 1}));
    assert!(warning.is_none());
    assert!(!detector.is_hard_limit_exceeded("custom_tool"));
}

#[test]
fn extreme_custom_limit_does_not_overflow_identical_call_escalation() {
    let mut detector = LoopDetector::with_max_repeated_calls(2);
    detector.set_tool_limit("custom_tool", usize::MAX);
    let args = json!({"a": 1});
    assert!(detector.record_call("custom_tool", &args).is_none());
    let warning = detector.record_call("custom_tool", &args);
    assert!(warning.is_some(), "identical repeat must still hard-stop");
    assert!(detector.is_hard_limit_exceeded("custom_tool"));
}

#[test]
fn extreme_custom_limit_does_not_overflow_budget_and_navigation_stops() {
    let mut detector = LoopDetector::new();
    detector.set_tool_limit(tools::CODE_SEARCH, usize::MAX);
    let mut saw_hard_stop = false;
    for i in 0..35 {
        let args = json!({"query": format!("unique_{i}"), "path": "src/"});
        if let Some(msg) = detector.record_call(tools::CODE_SEARCH, &args)
            && msg.starts_with(HARD_STOP_PREFIX)
        {
            saw_hard_stop = true;
        }
    }
    assert!(saw_hard_stop, "budget and navigation stops must still fire");
    assert!(detector.is_hard_limit_exceeded(tools::CODE_SEARCH));
}

#[test]
fn extreme_custom_limit_does_not_overflow_read_target_stop() {
    // Read-target streaks only track file reads (searches are neutral
    // filler by design), so this uses read_file on one target.
    let mut detector = LoopDetector::with_max_repeated_calls(100);
    detector.set_tool_limit(tools::READ_FILE, usize::MAX);
    let args = json!({"path": "src/same.rs"});
    let mut saw_hard_stop = false;
    for _ in 0..6 {
        if let Some(msg) = detector.record_call(tools::READ_FILE, &args)
            && msg.starts_with(HARD_STOP_PREFIX)
        {
            saw_hard_stop = true;
        }
    }
    assert!(saw_hard_stop, "read-target stop must still fire");
    assert!(detector.is_hard_limit_exceeded(tools::READ_FILE));
}
