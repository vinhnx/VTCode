use super::*;
use serde_json::json;

fn search(index: usize) -> serde_json::Value {
    json!({"query": format!("term_{index}")})
}

fn paused(message: Option<String>) -> bool {
    message.is_some_and(|message| message.starts_with(READ_PAUSE_PREFIX))
}

#[test]
fn reads_sent_together_count_as_one_attempt_and_leave_no_trace() {
    let mut detector = LoopDetector::new();
    detector.enable_read_pause();
    detector.begin_response();
    for index in 0..12 {
        let message = detector.record_call(tools::CODE_SEARCH, &search(index));
        assert_eq!(paused(message), index >= 6, "call {index}");
    }
    assert!(!detector.is_hard_limit_exceeded(tools::CODE_SEARCH));
    assert_eq!(detector.total_readonly_calls(), 6, "paused calls never ran");

    let edit = json!({"path": "a.rs", "content": "x"});
    assert!(detector.record_call(tools::WRITE_FILE, &edit).is_none());
    assert!(detector.record_call(tools::CODE_SEARCH, &search(6)).is_none(), "an edit lifts the pause");
}

#[test]
fn the_third_response_that_reads_through_the_pause_is_a_hard_stop() {
    let mut detector = LoopDetector::new();
    detector.enable_read_pause();
    for index in 0..6 {
        drop(detector.record_call(tools::CODE_SEARCH, &search(index)));
    }
    for index in 6..8 {
        detector.begin_response();
        assert!(paused(detector.record_call(tools::CODE_SEARCH, &search(index))));
    }
    detector.begin_response();
    let stop = detector.record_call(tools::CODE_SEARCH, &search(8)).unwrap();
    assert!(stop.starts_with(HARD_STOP_PREFIX), "{stop}");
}

#[test]
fn subagents_and_callers_that_did_not_opt_in_keep_the_hard_stop() {
    for (subagent, stop_at) in [(true, 5), (false, 7)] {
        let mut detector = LoopDetector::new();
        if subagent {
            detector.enable_read_pause();
            detector.set_subagent_mode(true);
        }
        let first_stop = (1..=9).find(|index| {
            detector
                .record_call(tools::CODE_SEARCH, &search(*index))
                .is_some_and(|message| message.starts_with(HARD_STOP_PREFIX))
        });
        assert_eq!(first_stop, Some(stop_at));
    }
}

#[test]
fn an_operator_limit_still_counts_edits_that_landed() {
    let mut detector = LoopDetector::new();
    detector.set_tool_limit(tools::APPLY_PATCH, 2);
    for index in 1..=4 {
        let args = json!({"input": format!("patch {index}")});
        drop(detector.record_call(tools::APPLY_PATCH, &args));
        detector.record_edit_progress(tools::APPLY_PATCH, &args);
        assert_eq!(detector.is_hard_limit_exceeded(tools::APPLY_PATCH), index == 4);
    }
}

/// Record `count` reads of different files, with a command after every third
/// one so only the total budget can speak. Returns the last read's message.
fn read_between_commands(detector: &mut LoopDetector, first: usize, count: usize) -> Option<String> {
    let mut last = None;
    for index in first..first + count {
        detector.begin_response();
        last = detector.record_call(tools::READ_FILE, &json!({"path": format!("src/file_{index}.rs")}));
        if index % 3 == 2 {
            let command = json!({"cmd": format!("cargo check -p crate_{index}")});
            drop(detector.record_call(tools::EXEC_COMMAND, &command));
        }
    }
    last
}

fn budgeted_detector() -> LoopDetector {
    let mut detector = LoopDetector::new();
    detector.enable_read_pause();
    // Leave the total read budget as the only limit in reach.
    detector.set_tool_limit(tools::READ_FILE, 100);
    detector
}

#[test]
fn an_exhausted_read_budget_pauses_reading_and_leaves_edits_and_commands_running() {
    let mut detector = budgeted_detector();
    assert!(!paused(read_between_commands(&mut detector, 0, 29)), "the 29th read still runs");
    assert!(paused(read_between_commands(&mut detector, 29, 1)), "the 30th read is paused");
    assert_eq!(detector.total_readonly_calls(), 29, "a paused read never ran");

    assert!(
        detector
            .record_call(tools::EXEC_COMMAND, &json!({"cmd": "cargo test"}))
            .is_none()
    );
    assert!(paused(read_between_commands(&mut detector, 30, 1)), "a command does not refill the budget");

    let edit = json!({"path": "a.rs", "content": "x"});
    assert!(detector.record_call(tools::WRITE_FILE, &edit).is_none());
    detector.record_edit_progress(tools::WRITE_FILE, &edit);
    assert!(!paused(read_between_commands(&mut detector, 31, 29)), "a new edit refills the whole budget");
    assert!(paused(read_between_commands(&mut detector, 60, 1)));
}

#[test]
fn repeating_an_edit_does_not_refill_the_read_budget() {
    let mut detector = budgeted_detector();
    let edit = json!({"path": "a.rs", "content": "x"});
    drop(detector.record_call(tools::WRITE_FILE, &edit));
    detector.record_edit_progress(tools::WRITE_FILE, &edit);
    drop(read_between_commands(&mut detector, 0, 29));

    drop(detector.record_call(tools::WRITE_FILE, &edit));
    detector.record_edit_progress(tools::WRITE_FILE, &edit);
    assert!(paused(read_between_commands(&mut detector, 29, 1)));
}

#[test]
fn reading_on_through_the_budget_pause_is_a_hard_stop() {
    let mut detector = budgeted_detector();
    drop(read_between_commands(&mut detector, 0, 29));
    detector.begin_response();
    assert!(paused(detector.record_call(tools::READ_FILE, &json!({"path": "src/w.rs"}))));
    detector.begin_response();
    assert!(paused(detector.record_call(tools::READ_FILE, &json!({"path": "src/x.rs"}))));
    detector.begin_response();
    let stop = detector.record_call(tools::READ_FILE, &json!({"path": "src/y.rs"})).unwrap();
    assert!(stop.starts_with(HARD_STOP_PREFIX), "{stop}");
}

#[test]
fn the_read_budget_stays_a_hard_stop_for_agents_that_cannot_lift_a_pause() {
    for (subagent, budget) in [(true, 20), (false, 30)] {
        let mut detector = budgeted_detector();
        detector.set_subagent_mode(subagent);
        if !subagent {
            detector.set_read_only_agent();
        }
        let edit = json!({"path": "a.rs", "content": "x"});
        drop(read_between_commands(&mut detector, 0, budget - 2));
        drop(detector.record_call(tools::WRITE_FILE, &edit));
        detector.record_edit_progress(tools::WRITE_FILE, &edit);
        assert_eq!(detector.total_readonly_calls(), budget - 2, "the budget is not refilled");
        let stop = read_between_commands(&mut detector, 100, 2).unwrap();
        assert!(stop.starts_with(HARD_STOP_PREFIX), "{stop}");
    }
}

#[test]
fn a_new_edit_also_refills_the_per_tool_read_count() {
    let mut detector = LoopDetector::new();
    detector.enable_read_pause();
    for index in 0..60 {
        detector.begin_response();
        drop(detector.record_call(tools::CODE_SEARCH, &search(index)));
        if index % 5 == 4 {
            let edit = json!({"path": "a.rs", "content": format!("{index}")});
            drop(detector.record_call(tools::WRITE_FILE, &edit));
            detector.record_edit_progress(tools::WRITE_FILE, &edit);
        }
        assert!(!detector.is_hard_limit_exceeded(tools::CODE_SEARCH), "search {index}");
    }
}

#[test]
fn the_near_limit_warning_says_what_happens_next() {
    let warning = |detector: &mut LoopDetector| {
        (0..29)
            .find_map(|index| {
                read_between_commands(detector, index, 1)
                    .filter(|message| message.starts_with(READONLY_BUDGET_WARNING_PREFIX))
            })
            .unwrap()
    };
    let pausing = warning(&mut budgeted_detector());
    assert!(!pausing.contains("including edits and commands"), "{pausing}");
    assert!(pausing.contains("until an edit"), "{pausing}");

    let mut subagent = budgeted_detector();
    subagent.set_subagent_mode(true);
    assert!(warning(&mut subagent).contains("including edits and commands"));
}

#[test]
fn repeating_a_read_is_answered_without_ending_the_run() {
    let rereads: [(&str, serde_json::Value, usize); 3] = [
        (tools::CODE_SEARCH, json!({"query": "ErrorCode"}), 1),
        (tools::EXEC_COMMAND, json!({"cmd": "cat src/a.rs"}), 1),
        (tools::EXEC_COMMAND, json!({"cmd": "grep -n 'def update' src/a.py"}), 3),
    ];
    for (tool, args, free) in rereads {
        let mut detector = LoopDetector::with_max_repeated_calls(2);
        detector.enable_read_pause();
        let mut step = || {
            detector.begin_response();
            detector.record_call(tool, &args)
        };
        for _ in 0..free {
            assert!(step().is_none(), "{args}");
        }
        assert!(paused(step()), "{args}");
        assert!(paused(step()), "{args}");
        let stop = step().unwrap();
        assert!(stop.starts_with(HARD_STOP_PREFIX), "{stop}");
    }
}

#[test]
fn a_different_read_runs_after_a_repeated_one_was_skipped() {
    let mut detector = LoopDetector::with_max_repeated_calls(2);
    detector.enable_read_pause();
    assert!(detector.record_call(tools::CODE_SEARCH, &search(0)).is_none());
    detector.begin_response();
    assert!(paused(detector.record_call(tools::CODE_SEARCH, &search(0))));
    detector.begin_response();
    assert!(detector.record_call(tools::CODE_SEARCH, &search(1)).is_none());
    assert_eq!(detector.total_readonly_calls(), 2, "the skipped call never ran");
}

#[test]
fn rereading_one_file_in_slices_is_answered_without_ending_the_run() {
    let mut detector = LoopDetector::new();
    detector.enable_read_pause();
    let mut answers = Vec::new();
    for index in 0..6 {
        detector.begin_response();
        let pattern = ["alpha", "beta"][index % 2];
        answers.push(detector.record_call(tools::EXEC_COMMAND, &json!({"cmd": format!("grep -n {pattern} src/a.py")})));
    }
    let first = answers.iter().flatten().next().expect("the streak is noticed");
    assert!(first.starts_with(READ_PAUSE_PREFIX), "{first}");
    assert!(answers[5].as_deref().unwrap().starts_with(HARD_STOP_PREFIX), "{answers:?}");
}

#[test]
fn repeating_a_read_still_stops_a_subagent() {
    let mut detector = LoopDetector::with_max_repeated_calls(2);
    detector.enable_read_pause();
    detector.set_subagent_mode(true);
    assert!(detector.record_call(tools::CODE_SEARCH, &search(0)).is_none());
    let stop = detector.record_call(tools::CODE_SEARCH, &search(0)).unwrap();
    assert!(stop.starts_with(HARD_STOP_PREFIX), "{stop}");
}

#[test]
fn a_new_slice_of_a_reread_file_still_runs() {
    let mut detector = LoopDetector::new();
    detector.enable_read_pause();
    let grep = |pattern: &str| json!({"cmd": format!("grep -n {pattern} src/a.py")});
    for _ in 0..3 {
        detector.begin_response();
        assert!(detector.record_call(tools::EXEC_COMMAND, &grep("alpha")).is_none());
    }
    detector.begin_response();
    let answer = detector.record_call(tools::EXEC_COMMAND, &grep("beta"));
    assert!(!answer.is_some_and(|message| message.contains("reads of")), "a new pattern is not a repeat");
}
