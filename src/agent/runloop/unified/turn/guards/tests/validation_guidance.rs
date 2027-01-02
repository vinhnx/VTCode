use super::*;

#[test]
fn readonly_signature_handles_file_and_code_search_signatures() {
    assert!(is_readonly_signature(r#"read file:{"path":"README.md"}"#));
    assert!(is_readonly_signature(
        r#"code_search:{"query":"LLMStreamEvent","path":"crates/codegen/vtcode-core/src/llm/providers/anthropic/api.rs"}"#
    ));
}
#[test]
fn readonly_signature_treats_safe_exec_runs_as_readonly() {
    assert!(is_readonly_signature(r#"command_session:{"action":"run","command":"cargo check"}"#));
}
#[test]
fn readonly_signature_fast_path_accepts_ro_tag() {
    assert!(is_readonly_signature("code_search:ro:{\"query\":\"Widget\"}"));
}
#[test]
fn readonly_signature_fast_path_rejects_rw_tag() {
    assert!(!is_readonly_signature("file_operation:rw:len42-fnv1234abcd"));
}
#[test]
fn navigation_loop_guidance_mentions_task_tracker_in_planning_workflow() {
    let guidance = navigation_loop_guidance(true, 1);
    assert!(guidance.contains("task_tracker"));
}
#[test]
fn navigation_loop_guidance_uses_generic_text_outside_planning_workflow() {
    let guidance = navigation_loop_guidance(false, 1);
    assert!(guidance.contains("read/search"));
    assert!(!guidance.contains("task_tracker"));
}
#[test]
fn navigation_loop_guidance_escalates_on_repetition() {
    let guidance = navigation_loop_guidance(false, 2);
    assert!(guidance.contains("navigation-loop guard has fired again"));
    assert!(guidance.contains("one blocking question"));
    assert_ne!(guidance, navigation_loop_guidance(false, 1));
}
#[test]
fn balancer_recovery_continues_and_preserves_mutation_pressure() {
    let mut tracker = LoopTracker::new();
    let sig = r#"command_session:{"action":"run","command":"cargo test"}"#.to_string();
    tracker.record(sig.clone());
    tracker.record(sig.clone());
    tracker.record(sig);
    tracker.consecutive_mutations = 3;
    tracker.consecutive_navigations = 5;

    let outcome = apply_balancer_recovery(&mut tracker);

    assert!(matches!(outcome, TurnHandlerOutcome::Continue));
    assert_eq!(tracker.max_count_filtered(|_| false), 0);
    assert_eq!(tracker.consecutive_mutations, 3);
    assert_eq!(tracker.consecutive_navigations, 0);
}
