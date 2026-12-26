//! A run whose work is done ends on the model's answer, and says so in time.

use super::*;

const ANSWER: &str = "Fixed the counter in `app.py`. Four tests pass.";

async fn run(max_turns: usize, verifier: Option<&str>, responses: Vec<LLMResponse>) -> (TaskResults, Vec<LLMRequest>) {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.verification.default_verifier_override = verifier.map(str::to_owned);
    cfg.automation.full_auto.max_turns = max_turns;
    let mut runner = Box::pin(make_runner(&temp, cfg, "run-endings")).await;
    runner
        .enable_full_auto(&[tools::APPLY_PATCH.into(), tools::TASK_TRACKER.into()])
        .await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    let provider = RecordingQueuedProvider::new(responses);
    runner.provider_client = Box::new(provider.clone());
    let result = Box::pin(runner.execute_task(&task("Run endings", "run-endings"), &[]))
        .await
        .unwrap();
    (result, provider.recorded_requests())
}

fn tracker(args: serde_json::Value) -> LLMResponse {
    tool_call_response(tools::TASK_TRACKER, args)
}

fn checklist(second_status: &str) -> Vec<LLMResponse> {
    vec![
        tracker(json!({"action": "create", "title": "Fix", "items": ["one", "two"]})),
        tracker(json!({"action": "update", "index": 1, "status": "completed"})),
        tracker(json!({"action": "update", "index": 2, "status": second_status})),
    ]
}

fn add_file(name: &str) -> LLMResponse {
    let patch = format!("*** Begin Patch\n*** Add File: {name}\n+x = 1\n*** End Patch\n");
    tool_call_response(tools::APPLY_PATCH, json!({ "input": patch }))
}

fn harness_notes(request: &LLMRequest) -> String {
    let notes = request
        .messages
        .iter()
        .filter(|message| message.role == crate::llm::provider::MessageRole::User);
    notes
        .map(|message| message.content.as_text().into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The answer names what was fixed instead of using a stock completion phrase.
/// It used to be ignored, so the model spent its remaining turns re-checking.
#[tokio::test]
async fn an_answer_after_a_finished_checklist_ends_the_run() {
    let mut responses = checklist("completed");
    responses.push(text_response(ANSWER));
    responses.push(text_response("Checking once more."));
    let (result, requests) = run(12, None, responses).await;

    assert_eq!(result.outcome, TaskOutcome::Success, "{:?}", result.warnings);
    assert_eq!(requests.len(), 4, "nothing may be requested after the answer");
}

#[tokio::test]
async fn an_answer_with_open_checklist_steps_does_not_end_the_run() {
    let mut responses = checklist("in_progress");
    responses.push(text_response(ANSWER));
    responses.push(tracker(json!({"action": "update", "index": 2, "status": "completed"})));
    responses.push(text_response("The second step is done too."));
    let (result, requests) = run(12, None, responses).await;

    assert_eq!(result.outcome, TaskOutcome::Success, "{:?}", result.warnings);
    assert_eq!(requests.len(), 6);
}

#[tokio::test]
async fn a_reply_that_announces_work_does_not_end_the_run() {
    let mut responses = checklist("completed");
    responses.push(text_response("I'll run the tests once more."));
    responses.push(text_response(ANSWER));
    let (result, requests) = run(12, None, responses).await;

    assert_eq!(result.outcome, TaskOutcome::Success, "{:?}", result.warnings);
    assert_eq!(requests.len(), 5);
}

/// Deleting a passing test is a code change that discards its result.
#[tokio::test]
async fn the_request_for_a_check_says_to_keep_an_added_test() {
    let mut responses = checklist("completed");
    responses.push(add_file("app.py"));
    responses.extend((0..4).map(|_| text_response(ANSWER)));
    let (result, requests) = run(12, None, responses).await;

    assert_ne!(result.outcome, TaskOutcome::Success, "unverified code must not succeed");
    let notes = harness_notes(requests.last().unwrap());
    assert!(notes.contains("no current-generation verifier evidence"), "{notes}");
    assert!(notes.contains("Keep any test you add"), "{notes}");
}

#[tokio::test]
async fn the_model_is_told_once_when_few_turns_are_left() {
    let edits = (0..12).map(|index| add_file(&format!("f{index}.py"))).collect();
    let (_, requests) = run(12, Some("rustc --version"), edits).await;

    // Requests 0 to 6 leave more than five turns, counting the request itself.
    assert!(!harness_notes(&requests[6]).contains("turns are left"));
    assert!(harness_notes(&requests[7]).contains("5 of 12 turns are left"), "{}", harness_notes(&requests[7]));
    assert_eq!(harness_notes(&requests[11]).matches("turns are left").count(), 1);
}

#[tokio::test]
async fn a_run_with_a_small_turn_limit_gets_no_turn_note() {
    let edits = (0..9).map(|index| add_file(&format!("f{index}.py"))).collect();
    let (_, requests) = run(9, Some("rustc --version"), edits).await;

    assert_eq!(requests.len(), 9);
    assert!(!harness_notes(&requests[8]).contains("turns are left"));
}
