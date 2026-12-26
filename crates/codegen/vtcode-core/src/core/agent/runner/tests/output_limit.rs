//! Output-token limit chosen for each headless request.

use super::*;

/// Reports whether the model reasons, and which efforts it accepts.
#[derive(Clone)]
struct ReasoningProvider {
    inner: RecordingQueuedProvider,
    reasons: bool,
    efforts: &'static [&'static str],
}

#[async_trait::async_trait]
impl LLMProvider for ReasoningProvider {
    fn name(&self) -> &str {
        self.inner.name()
    }

    async fn generate(&self, request: LLMRequest) -> Result<LLMResponse, LLMError> {
        self.inner.generate(request).await
    }

    fn supported_models(&self) -> Vec<String> {
        self.inner.supported_models()
    }

    fn supports_reasoning(&self, _model: &str) -> bool {
        self.reasons
    }

    fn supports_reasoning_effort(&self, _model: &str) -> bool {
        !self.efforts.is_empty()
    }

    fn supported_reasoning_efforts(&self, _model: &str) -> &'static [&'static str] {
        self.efforts
    }

    fn validate_request(&self, request: &LLMRequest) -> Result<(), LLMError> {
        self.inner.validate_request(request)
    }
}

async fn first_request_limit(reasons: bool, efforts: &'static [&'static str], simple: bool) -> Option<u32> {
    let temp = TempDir::new().unwrap();
    let mut cfg = VTCodeConfig::default();
    cfg.agent.harness.orchestration_mode = vtcode_config::core::agent::HarnessOrchestrationMode::Single;
    cfg.automation.full_auto.max_turns = 1;
    let mut runner = Box::pin(make_runner(&temp, cfg, "output-limit")).await;
    let inner = RecordingQueuedProvider::with_name("queued-test-provider", vec![text_response("Task complete.")]);
    runner.provider_client = Box::new(ReasoningProvider { inner: inner.clone(), reasons, efforts });
    let mut work = task("Report status", "output-limit");
    if !simple {
        work.description =
            "Compare the retained observations across every module and reconcile them in detail. ".repeat(5);
    }
    assert_eq!(AgentRunner::is_simple_task(&work, &[]), simple, "fixture must select the intended route");
    Box::pin(runner.execute_task(&work, &[])).await.unwrap();
    inner.recorded_requests()[0].max_tokens
}

#[tokio::test]
async fn reasoning_requests_leave_the_output_limit_to_the_provider() {
    // Thinking counts against the limit, so a small one can end the turn before any action.
    assert_eq!(first_request_limit(true, &["low", "medium", "high", "max"], false).await, None);
    // No minimal effort on this route, so even a simple task reasons at the configured effort.
    assert_eq!(first_request_limit(true, &["low", "medium", "high", "max"], true).await, None);
}

#[tokio::test]
async fn requests_with_little_or_no_reasoning_keep_a_small_output_limit() {
    assert_eq!(first_request_limit(false, &[], false).await, Some(2_000));
    assert_eq!(first_request_limit(false, &[], true).await, Some(800));
    assert_eq!(first_request_limit(true, &["minimal", "medium"], true).await, Some(800));
}
