//! A transient provider failure resends one request; it never restarts the task.

use super::*;

/// Replays queued results, so a request can fail between two that succeed.
#[derive(Clone)]
struct FlakyProvider {
    results: Arc<Mutex<VecDeque<Result<LLMResponse, LLMError>>>>,
    requests: Arc<Mutex<Vec<LLMRequest>>>,
}

#[async_trait]
impl LLMProvider for FlakyProvider {
    fn name(&self) -> &str {
        "flaky-test-provider"
    }

    async fn generate(&self, request: LLMRequest) -> Result<LLMResponse, LLMError> {
        self.requests.lock().push(request);
        self.results.lock().pop_front().unwrap_or_else(|| Err(dropped()))
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["gpt-5-codex".to_string()]
    }

    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }
}

fn dropped() -> LLMError {
    LLMError::Network {
        message: "connection reset by peer".to_string(),
        metadata: None,
    }
}

fn add_file(name: &str) -> LLMResponse {
    let patch = format!("*** Begin Patch\n*** Add File: {name}\n+x = 1\n*** End Patch\n");
    tool_call_response(tools::APPLY_PATCH, json!({ "input": patch }))
}

struct Run {
    temp: TempDir,
    result: crate::error::Result<TaskResults>,
    requests: Vec<LLMRequest>,
    elapsed: Duration,
}

/// `max_retries` of `None` runs the way subagents and skills do: through
/// `execute_task`, with the configured `agent.max_task_retries` of one.
async fn run(max_retries: Option<u32>, stop: bool, results: Vec<Result<LLMResponse, LLMError>>) -> Run {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.agent.harness.verification.default_verifier_override = Some("rustc --version".to_owned());
    cfg.automation.full_auto.max_turns = 8;
    cfg.agent.max_task_retries = 1;
    let mut runner = Box::pin(make_runner(&temp, cfg, "request-retry")).await;
    runner.enable_full_auto(&[tools::APPLY_PATCH.into()]).await;
    runner.tool_registry.allow_all_tools().await.unwrap();
    let provider = FlakyProvider {
        results: Arc::new(Mutex::new(results.into())),
        requests: Arc::new(Mutex::new(Vec::new())),
    };
    runner.provider_client = Box::new(provider.clone());
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    *runner.steering_receiver.lock() = Some(receiver);
    if stop {
        let requests = Arc::clone(&provider.requests);
        tokio::spawn(async move {
            while requests.lock().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(sender.send(SteeringMessage::SteerStop));
        });
    }
    let started = Instant::now();
    let task = task("Retry", "request-retry");
    let result = match max_retries {
        Some(max_retries) => Box::pin(runner.execute_task_with_retry(&task, &[], max_retries)).await,
        None => Box::pin(runner.execute_task(&task, &[])).await.map_err(Into::into),
    };
    let elapsed = started.elapsed();
    let requests = provider.requests.lock().clone();
    Run { temp, result, requests, elapsed }
}

#[tokio::test]
async fn a_dropped_request_is_resent_with_the_conversation_intact() {
    let run = run(
        Some(1),
        false,
        vec![
            Ok(add_file("one.py")),
            Ok(add_file("two.py")),
            Err(dropped()),
            Ok(text_response("The task is complete.")),
        ],
    )
    .await;

    assert!(run.result.is_ok(), "{:?}", run.result.err());
    assert!(workspace_root(&run.temp).join("two.py").exists());
    assert_eq!(run.requests[2].messages, run.requests[3].messages, "the same request is sent again");
    let tool_results = |request: &LLMRequest| {
        let results = request.messages.iter().filter(|message| message.tool_call_id.is_some());
        results.count()
    };
    assert_eq!(tool_results(&run.requests[3]), 2, "work done before the failure stays in the conversation");
}

#[tokio::test]
async fn exhausted_retries_end_the_task_without_restarting_it() {
    let run = run(Some(1), false, vec![Ok(add_file("one.py"))]).await;

    assert!(run.result.is_err());
    assert_eq!(run.requests.len(), 3, "one success, then the failed request and its single retry");
    assert_eq!(run.requests[1].messages, run.requests[2].messages);
}

#[tokio::test]
async fn zero_retries_and_permanent_errors_send_the_request_once() {
    let denied = LLMError::Authentication {
        message: "invalid api key".to_string(),
        metadata: None,
    };
    for (max_retries, error) in [(0, dropped()), (2, denied)] {
        let run = run(Some(max_retries), false, vec![Err(error), Ok(text_response("The task is complete."))]).await;
        assert!(run.result.is_err());
        assert_eq!(run.requests.len(), 1);
    }
}

#[tokio::test]
async fn a_stop_during_the_backoff_cancels_the_run() {
    // The first backoff lasts two seconds.
    let run = run(Some(2), true, vec![Err(dropped()), Ok(text_response("The task is complete."))]).await;

    assert_eq!(run.result.unwrap().outcome, TaskOutcome::Cancelled);
    assert_eq!(run.requests.len(), 1);
    assert!(run.elapsed < Duration::from_millis(1900), "{:?}", run.elapsed);
}

#[tokio::test]
async fn a_task_without_its_own_allowance_uses_the_configured_retries() {
    let run = run(None, false, vec![Ok(add_file("one.py"))]).await;

    assert!(run.result.is_err());
    assert_eq!(run.requests.len(), 3, "one success, then the failed request and its configured retry");
}
