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
