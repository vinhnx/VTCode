//! Loop limits stop real loops without ending runs that are making progress.

use super::*;
use crate::core::loop_detector::HARD_STOP_PREFIX;

async fn run_calls(calls: Vec<(&str, serde_json::Value)>) -> (TempDir, TaskResults, Vec<LLMRequest>) {
    run_responses(calls.into_iter().map(|(name, args)| tool_call_response(name, args)).collect()).await
}

async fn run_responses(mut responses: Vec<LLMResponse>) -> (TempDir, TaskResults, Vec<LLMRequest>) {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.verification.default_verifier_override = Some("rustc --version".to_owned());
    cfg.automation.full_auto.max_turns = responses.len() + 4;
    let mut runner = Box::pin(make_runner(&temp, cfg, "loop-limits")).await;
    runner
        .enable_full_auto(&[
            tools::APPLY_PATCH.into(),
            tools::EXEC_COMMAND.into(),
            tools::TASK_TRACKER.into(),
        ])
        .await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    for index in 0..40 {
        fs::write(workspace_root(&temp).join(format!("in{index}.txt")), format!("body-{index}-end\n")).unwrap();
    }
    responses.extend((0..4).map(|_| text_response("The task is complete.")));
    let provider = RecordingQueuedProvider::new(responses);
    runner.provider_client = Box::new(provider.clone());
    let result = Box::pin(runner.execute_task(&task("Loop limits", "loop-limits"), &[]))
        .await
        .unwrap();
    (temp, result, provider.recorded_requests())
}

fn add_file(name: &str) -> (&'static str, serde_json::Value) {
    (
        tools::APPLY_PATCH,
        json!({"input": format!("*** Begin Patch\n*** Add File: {name}\n+x = 1\n*** End Patch\n")}),
    )
}

fn read(index: usize) -> (&'static str, serde_json::Value) {
    (tools::EXEC_COMMAND, json!({"cmd": format!("cat in{index}.txt")}))
}

fn transcript(requests: &[LLMRequest]) -> String {
    let last = requests.last().unwrap();
    last.messages
        .iter()
        .map(|message| message.content.as_text().into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn a_repeated_tracker_update_does_not_end_the_run() {
    let update = || (tools::TASK_TRACKER, json!({"action": "update", "index": 1, "status": "in_progress"}));
    let create = (tools::TASK_TRACKER, json!({"action": "create", "title": "Fix", "items": ["one", "two"]}));
    let (temp, result, requests) = run_calls(vec![create, update(), update(), add_file("fixed.py")]).await;

    assert!(workspace_root(&temp).join("fixed.py").exists(), "{}", transcript(&requests));
    assert!(!result.warnings.iter().any(|warning| warning.contains(HARD_STOP_PREFIX)), "{:?}", result.warnings);
}

#[tokio::test]
async fn different_successful_edits_never_reach_the_edit_limit() {
    let names: Vec<_> = (0..9).map(|index| format!("f{index}.py")).collect();
    let (temp, result, requests) = run_calls(names.iter().map(|name| add_file(name)).collect()).await;

    for name in &names {
        assert!(workspace_root(&temp).join(name).exists(), "{name} missing: {}", transcript(&requests));
    }
    assert_ne!(result.outcome, TaskOutcome::LoopDetected);
}

#[tokio::test]
async fn failing_edits_still_stop_the_run() {
    let failing = |index: usize| {
        let patch = format!("*** Begin Patch\n*** Update File: in0.txt\n@@\n-absent {index}\n+new\n*** End Patch\n");
        (tools::APPLY_PATCH, json!({ "input": patch }))
    };
    let mut calls: Vec<_> = (0..6).map(failing).collect();
    calls.push(add_file("late.py"));
    let (temp, result, _) = run_calls(calls).await;

    assert_eq!(result.outcome, TaskOutcome::LoopDetected);
    assert!(!workspace_root(&temp).join("late.py").exists());
}

#[tokio::test]
async fn undoing_and_redoing_the_same_edit_still_stops_the_run() {
    let delete = || (tools::APPLY_PATCH, json!({"input": "*** Begin Patch\n*** Delete File: f.py\n*** End Patch\n"}));
    let mut calls = Vec::new();
    for _ in 0..6 {
        calls.push(add_file("f.py"));
        calls.push(delete());
    }
    calls.push(add_file("late.py"));
    let (temp, result, _) = run_calls(calls).await;

    assert_eq!(result.outcome, TaskOutcome::LoopDetected);
    assert!(!workspace_root(&temp).join("late.py").exists());
}

#[tokio::test]
async fn the_read_limit_pauses_reading_and_an_edit_lifts_it() {
    let mut calls: Vec<_> = (0..8).map(read).collect();
    calls.push(add_file("fixed.py"));
    calls.push(read(7));
    let (temp, result, requests) = run_calls(calls).await;

    assert!(workspace_root(&temp).join("fixed.py").exists(), "{}", transcript(&requests));
    let text = transcript(&requests);
    assert!(text.contains("body-5-end"), "the sixth read is still allowed");
    assert!(!text.contains("body-6-end"), "the seventh read must not run");
    assert_eq!(text.matches("body-7-end").count(), 1, "only the read after the edit runs: {text}");
    assert_ne!(result.outcome, TaskOutcome::LoopDetected);
}

#[tokio::test]
async fn reading_on_through_the_pause_stops_the_run() {
    let mut calls: Vec<_> = (0..10).map(read).collect();
    calls.push(add_file("late.py"));
    let (temp, result, _) = run_calls(calls).await;

    assert_eq!(result.outcome, TaskOutcome::LoopDetected);
    assert!(!workspace_root(&temp).join("late.py").exists());
}

fn check(index: usize) -> (&'static str, serde_json::Value) {
    (tools::EXEC_COMMAND, json!({"cmd": format!("echo checked-{index}")}))
}

#[tokio::test]
async fn reads_between_edits_do_not_spend_the_whole_run_s_budget() {
    let mut calls = Vec::new();
    for index in 0..35 {
        calls.push(read(index));
        if index % 5 == 4 {
            calls.push(add_file(&format!("f{index}.py")));
        }
    }
    let (temp, result, requests) = run_calls(calls).await;

    assert!(workspace_root(&temp).join("f34.py").exists(), "{}", transcript(&requests));
    assert!(transcript(&requests).contains("body-34-end"));
    assert_ne!(result.outcome, TaskOutcome::LoopDetected);
}

#[tokio::test]
async fn an_exhausted_read_budget_still_lets_the_edit_land() {
    let mut calls = Vec::new();
    for index in 0..30 {
        calls.push(read(index));
        if index % 5 == 4 {
            calls.push(check(index));
        }
    }
    calls.push(add_file("fixed.py"));
    calls.push(read(30));
    let (temp, result, requests) = run_calls(calls).await;

    let text = transcript(&requests);
    assert!(workspace_root(&temp).join("fixed.py").exists(), "{text}");
    assert!(text.contains("body-28-end"), "the 29th read is still allowed");
    assert!(!text.contains("body-29-end"), "the 30th read must not run");
    assert!(text.contains("body-30-end"), "the edit refills the budget");
    assert_ne!(result.outcome, TaskOutcome::LoopDetected);
}

#[tokio::test]
async fn a_call_cut_off_by_the_output_limit_does_not_run() {
    let mut cut = tool_call_response(tools::EXEC_COMMAND, json!({}));
    cut.finish_reason = FinishReason::Length;
    let function = cut.tool_calls.as_mut().unwrap()[0].function.as_mut().unwrap();
    function.arguments = r#"{"cmd":"cat in0.txt"#.to_owned();
    let whole = tool_call_response(tools::EXEC_COMMAND, json!({"cmd": "cat in1.txt"}));
    let (_temp, _, requests) = run_responses(vec![cut, whole]).await;

    let transcript = transcript(&requests);
    assert!(!transcript.contains("body-0-end"), "{transcript}");
    assert!(transcript.contains("cut off inside a text value"), "{transcript}");
    let sent = requests.iter().flat_map(|request| request.messages.iter());
    for call in sent.flat_map(|message| message.tool_calls.iter().flatten()) {
        call.validate().expect("a provider refuses a request with an unreadable call");
    }
    assert!(transcript.contains("body-1-end"), "{transcript}");
}
