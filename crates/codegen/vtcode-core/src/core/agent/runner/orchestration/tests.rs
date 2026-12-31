use super::json_payload::{PLANNER_PARSE_FAILURE_SAMPLE_BYTES, bounded_failure_sample, parse_json_response};
use super::structured_response::output_limits;
use super::*;
use serde::Deserialize;

#[test]
fn evaluator_tool_evidence_pairs_prior_calls_and_bounds_redacted_results() {
    use crate::llm::provider::{Message, ToolCall};

    let task = Task {
        id: "evidence".into(),
        title: "Current task".into(),
        description: "Check bytes".into(),
        instructions: None,
    };
    let mut private = Message::assistant("builder prose is not tool evidence".into());
    private.reasoning = Some("private reasoning marker".into());
    private.tool_calls = Some(vec![ToolCall::function(
        "check".into(),
        "exec_command".into(),
        r#"{"cmd":"cmp expected actual"}"#.into(),
    )]);
    let mut messages = vec![
        Message::tool_response("stale".into(), "stale-before-task-marker".into()),
        Message::user("Task: Current task\nDescription: Check bytes".into()),
        private,
        Message::tool_response("check".into(), r#"{"exit_code":7,"output":"different bytes"}"#.into()),
        Message::assistant("future invocation".into()).with_tool_calls(vec![ToolCall::function(
            "check".into(),
            "exec_command".into(),
            r#"{"cmd":"incorrect future match"}"#.into(),
        )]),
    ];
    let evidence = format_evaluator_tool_evidence(&messages, &task);
    assert!(evidence.contains("cmp expected actual"));
    assert!(evidence.contains("\"exit_code\":7"));
    assert!(!evidence.contains("incorrect future match"));
    assert!(!evidence.contains("private reasoning marker"));
    assert!(!evidence.contains("builder prose"));
    assert!(!evidence.contains("stale-before-task-marker"));
    assert!(format_evaluator_tool_evidence(&messages[..1], &task).contains("current task boundary not retained"));
    messages.push(Message::tool_response(
        "pending".into(),
        r#"{"exit_code":null,"session_id":"still-running"}"#.into(),
    ));
    assert!(format_evaluator_tool_evidence(&messages, &task).contains("\"exit_code\":null"));
    messages.push(Message::tool_response("unknown".into(), format!("password=1234567890123456 {}", "é".repeat(2048))));
    let evidence = format_evaluator_tool_evidence(&messages, &task);
    assert!(evidence.contains("no retained matching function call"));
    assert!(evidence.contains("[truncated]"));
    assert!(!evidence.contains("1234567890123456"));
    assert!(evidence.len() <= 16 * 1024);
    for index in 0..20 {
        messages.push(Message::tool_response(format!("new-{index}"), format!("latest-result-{index}")));
    }
    let evidence = format_evaluator_tool_evidence(&messages, &task);
    assert!(!evidence.contains("different bytes"));
    assert!(evidence.contains("latest-result-19"));
    assert!(!evidence.contains("latest-result-7"));
}

#[derive(Debug, Deserialize, PartialEq)]
struct Probe {
    ok: bool,
}

/// Asymmetric both directions: a JSON-only response parses without any
/// warning-worthy detour, while the same payload wrapped in a fenced
/// block must still parse through the fence-strip fallback.
#[test]
fn direct_json_matches_fenced_json_result() {
    let direct: Probe = parse_json_response(r#"{"ok":true}"#).expect("direct json parses");
    let fenced: Probe = parse_json_response("```json\n{\"ok\":true}\n```").expect("fenced json parses");
    assert_eq!(direct, fenced);
    assert!(direct.ok);
}

#[test]
fn evaluator_count_remains_strict_and_nonzero_counts_reject_a_pass_verdict() {
    let mut payload = json!({
        "verdict":"pass", "summary":"checked", "high_severity_findings":0,
        "scorecard":{"contract_fidelity":5,"functionality":5,"code_quality":5,"verification_integrity":5}
    });
    let passing: EvaluatorResponse = parse_json_response(&payload.to_string()).unwrap();
    assert!(passing.passed());
    payload["high_severity_findings"] = json!(2);
    let failing: EvaluatorResponse = parse_json_response(&payload.to_string()).unwrap();
    assert!(!failing.passed());
    for invalid_count in [json!([]), json!([{"severity":"high","title":"missing evidence"}])] {
        payload["high_severity_findings"] = invalid_count;
        let error = parse_json_response::<EvaluatorResponse>(&payload.to_string()).unwrap_err();
        assert!(format!("{error:#}").contains("expected usize"), "{error:#}");
    }
}

#[test]
fn evaluator_accepts_finding_as_a_title_alias() {
    let response: EvaluatorResponse = parse_json_response(
        r#"{"verdict":"fail","summary":"Needs more evidence","findings":[{"severity":"high","finding":"Verification evidence is missing"}]}"#,
    )
    .expect("provider finding field parses");

    let finding = response.findings.first().expect("one evaluator finding");
    assert_eq!(finding.title, "Verification evidence is missing");
    assert_eq!(finding.severity, "high");
}

/// The planner-response failure that terminated a harness thread
/// (session 20261016T033259Z) must remain an error, and the failure
/// path must not mutate the payload it reports.
#[test]
fn prose_payload_is_rejected_as_a_parse_error() {
    let error = parse_json_response::<Probe>("Sure! Here is the plan:\n\n1. Do the task").unwrap_err();
    assert!(error.to_string().contains("decode json payload"), "{error}");
}

/// Empty responses keep their dedicated message so callers can
/// distinguish an absent payload from a malformed one.
#[test]
fn empty_payload_error_differs_from_malformed_payload_error() {
    assert_eq!(parse_json_response::<Probe>("   ").unwrap_err().to_string(), "empty model response");
    let malformed = parse_json_response::<Probe>("{").unwrap_err().to_string();
    assert_ne!(malformed, "empty model response", "{malformed}");
}

/// The diagnostic sample is bounded, keeps its full length when under
/// the cap, and stops before splitting a multi-byte character.
#[test]
fn failure_sample_redacts_secrets() {
    let secret = format!("sk-{}", "test1234567890abcdef");
    let sample = redacted_failure_sample(&format!("response contained {secret}"));
    assert!(!sample.contains(&secret), "{sample}");
    assert!(sample.contains("[REDACTED_SECRET]"), "{sample}");
}

#[test]
fn failure_sample_redacts_secrets_crossing_the_display_cap() {
    let secret = format!("sk-{}", "test1234567890abcdef");
    let input = format!("{}{secret}", "x".repeat(PLANNER_PARSE_FAILURE_SAMPLE_BYTES - 8));
    let sample = redacted_failure_sample(&input);
    assert!(!sample.contains("sk-test"), "partial secret crossed the display cap: {sample}");
    assert!(sample.contains("[REDACT"), "the display cap must retain a redaction marker: {sample}");
    assert!(sample.ends_with('…'), "the bounded display marker must remain: {sample}");
}

#[test]
fn bounded_failure_sample_respects_cap_and_char_boundaries() {
    let short = "short";
    assert_eq!(bounded_failure_sample(short), short);

    let long = "a".repeat(PLANNER_PARSE_FAILURE_SAMPLE_BYTES + 500);
    let sample = bounded_failure_sample(&long);
    assert!(sample.ends_with('…'), "truncated samples carry a marker");
    assert_eq!(sample.chars().count(), PLANNER_PARSE_FAILURE_SAMPLE_BYTES + 1);

    let multibyte = "嗯".repeat(PLANNER_PARSE_FAILURE_SAMPLE_BYTES);
    let sample = bounded_failure_sample(&multibyte);
    assert!(sample.is_char_boundary(sample.len()), "sample never splits a character");
    assert_eq!(sample.chars().position(|c| c != '嗯'), Some(sample.chars().count() - 1));
}

#[test]
fn structured_output_limits_give_thinking_room_without_passing_the_model_cap() {
    // An over-cap limit makes the provider reject the request outright, so an
    // unknown model that is not known to think starts small.
    assert_eq!(output_limits(None, false), (4096, 8192), "unknown model");
    assert_eq!(output_limits(None, true), (8192, 8192), "unknown cap, thinks");
    assert_eq!(output_limits(Some(262_144), false), (8192, 8192), "stated roomy cap");
    assert_eq!(output_limits(Some(6000), true), (6000, 6000), "clamped to the cap");
    assert_eq!(output_limits(Some(1000), true), (4096, 4096), "never below the small limit");
}

#[cfg(unix)]
#[tokio::test]
async fn changed_file_snapshots_stay_inside_the_workspace() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("private.txt"), "outside contents").unwrap();
    std::os::unix::fs::symlink(outside.path().join("private.txt"), workspace.path().join("link.txt")).unwrap();
    std::fs::write(workspace.path().join("kept.txt"), "inside contents").unwrap();
    let absolute = outside.path().join("private.txt").display().to_string();

    let files = ["kept.txt".to_string(), "link.txt".to_string(), absolute];
    let snapshots = load_changed_file_snapshots(workspace.path(), &files).await;

    assert!(snapshots.contains("### kept.txt\ninside contents"), "{snapshots}");
    assert!(snapshots.contains("### link.txt\n(outside the workspace; contents not shown)"), "{snapshots}");
    assert!(!snapshots.contains("outside contents"), "{snapshots}");
}

#[test]
fn verification_results_mark_who_ran_each_check_and_keep_failures() {
    let harness = [VerificationResult {
        command: "cargo check".into(),
        success: true,
        exit_code: Some(0),
        output: String::new(),
    }];
    let agent = [("cargo check".to_string(), 0), ("pytest -q".to_string(), 3)];
    assert_eq!(
        format_verification_results(&harness, &agent),
        "- [PASS] cargo check (exit 0)\n- [FAIL] pytest -q (exit 3, run by the agent after its last code change)"
    );
    assert!(format_verification_results(&[], &[]).contains("no verification commands ran"));
}
