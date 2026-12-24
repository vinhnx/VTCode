use super::*;
use futures::{StreamExt, stream};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;
use vtcode_core::core::agent::steering::{FollowUpSteer, SteerOutcome, SteerRejection, SteeringMessage};

struct GatedProvider {
    streaming: bool,
    block_before_stream: bool,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait::async_trait]
impl uni::LLMProvider for GatedProvider {
    fn name(&self) -> &str {
        "openai"
    }

    fn supports_streaming(&self) -> bool {
        self.streaming
    }

    async fn generate(&self, _request: uni::LLMRequest) -> std::result::Result<uni::LLMResponse, uni::LLMError> {
        self.entered.notify_one();
        self.release.notified().await;
        Ok(Self::response())
    }

    async fn stream_normalized(
        &self,
        _request: uni::LLMRequest,
    ) -> std::result::Result<uni::LLMNormalizedStream, uni::LLMError> {
        if self.block_before_stream {
            self.entered.notify_one();
            self.release.notified().await;
            return Ok(Box::pin(stream::once(async {
                Ok::<_, uni::LLMError>(uni::NormalizedStreamEvent::Done { response: Box::new(Self::response()) })
            })));
        }
        let entered = self.entered.clone();
        let release = self.release.clone();
        let first = stream::once(async move {
            entered.notify_one();
            Ok::<_, uni::LLMError>(uni::NormalizedStreamEvent::TextDelta { delta: "working".to_string() })
        });
        let completion = stream::once(async move {
            release.notified().await;
            Ok::<_, uni::LLMError>(uni::NormalizedStreamEvent::Done { response: Box::new(Self::response()) })
        });
        Ok(Box::pin(first.chain(completion)))
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["noop-model".to_string()]
    }

    fn validate_request(&self, _request: &uni::LLMRequest) -> std::result::Result<(), uni::LLMError> {
        Ok(())
    }
}

impl GatedProvider {
    fn response() -> uni::LLMResponse {
        uni::LLMResponse {
            content: Some("done".to_string()),
            model: "noop-model".to_string(),
            tool_calls: None,
            usage: None,
            finish_reason: uni::FinishReason::Stop,
            reasoning: None,
            reasoning_details: None,
            organization_id: None,
            request_id: None,
            tool_references: Vec::new(),
            compaction: None,
        }
    }
}

async fn assert_steer_admitted_during_request(streaming: bool, block_before_stream: bool) {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.set_steering_receiver(receiver);
    backing.set_provider(Box::new(GatedProvider {
        streaming,
        block_before_stream,
        entered: entered.clone(),
        release: release.clone(),
    }));
    let mut ctx = backing.turn_processing_context();
    let request = async {
        let response = ctx
            .execute_llm_request_with_options(0, "noop-model", None, false, None, false, None)
            .await;
        (response, ctx)
    };
    tokio::pin!(request);

    tokio::select! {
        _ = &mut request => panic!("provider request must remain blocked"),
        _ = entered.notified() => {}
    }

    let (steer, receipt) = FollowUpSteer::channel("change course".to_string());
    sender.send(SteeringMessage::FollowUpInput(steer)).expect("queue steer");
    let receipt_wait = async move {
        tokio::time::timeout(Duration::from_secs(1), receipt)
            .await
            .expect("steer receipt must resolve while the provider request is blocked")
            .expect("steer receipt sender dropped")
    };
    tokio::pin!(receipt_wait);
    let outcome = tokio::select! {
        _ = &mut request => panic!("provider request must remain blocked until released"),
        outcome = &mut receipt_wait => outcome,
    };
    assert!(
        matches!(outcome, SteerOutcome::Accepted { .. }),
        "a live steer during a blocked request must be admitted, got {outcome:?}"
    );
    assert!(futures::poll!(&mut request).is_pending(), "admitting steering must not cancel the provider request");

    release.notify_one();
    let (response, ctx) = request.await;
    assert_eq!(response.expect("provider request").0.content.as_deref(), Some("done"));
    let pending: Vec<String> = ctx
        .runtime_steering
        .pending_follow_up_intents_snapshot()
        .into_iter()
        .map(|intent| intent.into_parts().1)
        .collect();
    assert_eq!(pending, vec!["change course".to_string()]);
}

struct RetryStopProvider {
    entered: Arc<Notify>,
    release: Arc<Notify>,
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl uni::LLMProvider for RetryStopProvider {
    fn name(&self) -> &str {
        "openai"
    }

    async fn generate(&self, _request: uni::LLMRequest) -> std::result::Result<uni::LLMResponse, uni::LLMError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.entered.notify_one();
        self.release.notified().await;
        Err(uni::LLMError::Provider {
            message: "Provider error: Internal Server Error".to_string(),
            metadata: None,
        })
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["noop-model".to_string()]
    }

    fn validate_request(&self, _request: &uni::LLMRequest) -> std::result::Result<(), uni::LLMError> {
        Ok(())
    }
}

struct RetryBackoffStopProvider {
    first_call: Arc<Notify>,
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl uni::LLMProvider for RetryBackoffStopProvider {
    fn name(&self) -> &str {
        "openai"
    }

    async fn generate(&self, _request: uni::LLMRequest) -> std::result::Result<uni::LLMResponse, uni::LLMError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.first_call.notify_one();
        Err(uni::LLMError::Provider {
            message: "Provider error: Internal Server Error".to_string(),
            metadata: None,
        })
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["noop-model".to_string()]
    }

    fn validate_request(&self, _request: &uni::LLMRequest) -> std::result::Result<(), uni::LLMError> {
        Ok(())
    }
}

#[tokio::test]
async fn stop_interrupts_retry_backoff() {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let first_call = Arc::new(Notify::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.set_steering_receiver(receiver);
    backing.set_provider(Box::new(RetryBackoffStopProvider {
        first_call: first_call.clone(),
        calls: calls.clone(),
    }));
    let mut ctx = backing.turn_processing_context();
    let request = ctx.execute_llm_request_with_options(0, "noop-model", None, false, None, false, None);
    tokio::pin!(request);

    tokio::select! {
        _ = &mut request => panic!("provider attempt must start"),
        _ = first_call.notified() => {}
    }
    for _ in 0..10 {
        task::yield_now().await;
    }
    let (steer, steer_receipt) = FollowUpSteer::channel("too late".to_string());
    sender.send(SteeringMessage::FollowUpInput(steer)).expect("queue follow-up");
    sender.send(SteeringMessage::SteerStop).expect("queue stop");
    for _ in 0..10 {
        task::yield_now().await;
    }
    let error = match futures::poll!(&mut request) {
        std::task::Poll::Ready(Err(error)) => error,
        std::task::Poll::Ready(Ok(_)) => panic!("stop must cancel the retry loop"),
        std::task::Poll::Pending => panic!("stop must interrupt retry backoff without advancing time"),
    };
    assert!(format!("{error:#}").contains("Interrupted by user"), "got {error:#}");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "no retry may dispatch after a stop");
    assert_eq!(
        steer_receipt.await.expect("follow-up receipt"),
        SteerOutcome::Rejected { reason: SteerRejection::CancellationPrecedence }
    );
}

#[tokio::test]
async fn deferred_stop_prevents_provider_retry() {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.set_steering_receiver(receiver);
    backing.set_provider(Box::new(RetryStopProvider {
        entered: entered.clone(),
        release: release.clone(),
        calls: calls.clone(),
    }));
    let mut ctx = backing.turn_processing_context();
    let request = ctx.execute_llm_request_with_options(0, "noop-model", None, false, None, false, None);
    tokio::pin!(request);

    tokio::select! {
        _ = &mut request => panic!("provider attempt must remain blocked"),
        _ = entered.notified() => {}
    }
    sender.send(SteeringMessage::SteerStop).expect("queue stop");
    release.notify_one();
    let error = request.await.expect_err("stop must cancel the retry loop");
    assert!(format!("{error:#}").contains("Interrupted by user"), "got {error:#}");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "no retry may dispatch after a stop");
}

#[tokio::test]
async fn steering_during_non_streaming_wait_does_not_emit_keepalive() {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.set_steering_receiver(receiver);
    backing.set_provider(Box::new(GatedProvider {
        streaming: false,
        block_before_stream: false,
        entered: entered.clone(),
        release: release.clone(),
    }));
    {
        let mut ctx = backing.turn_processing_context();
        let request = async {
            let response = ctx
                .execute_llm_request_with_options(0, "noop-model", None, false, None, false, None)
                .await;
            (response, ctx)
        };
        tokio::pin!(request);
        tokio::select! {
            _ = &mut request => panic!("provider request must remain blocked"),
            _ = entered.notified() => {}
        }

        tokio::time::sleep(Duration::from_millis(1_100)).await;
        let (steer, receipt) = FollowUpSteer::channel("change course".to_string());
        sender.send(SteeringMessage::FollowUpInput(steer)).expect("queue steer");
        let receipt_wait = async move {
            tokio::time::timeout(Duration::from_secs(1), receipt)
                .await
                .expect("steer receipt must resolve while the provider request is blocked")
                .expect("steer receipt sender dropped")
        };
        tokio::pin!(receipt_wait);
        let outcome = tokio::select! {
            _ = &mut request => panic!("provider request must remain blocked until released"),
            outcome = &mut receipt_wait => outcome,
        };
        assert!(matches!(outcome, SteerOutcome::Accepted { .. }), "got {outcome:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
        release.notify_one();
        let (response, ctx) = request.as_mut().await;
        drop(ctx);
        response.expect("provider request");
    }

    let output = backing.rendered_inline_output();
    assert!(!output.contains("still running"), "steering must not reset or emit keepalive status: {output}");
}

#[tokio::test]
async fn steer_receipt_resolves_while_streaming_request_is_blocked() {
    assert_steer_admitted_during_request(true, false).await;
}

#[tokio::test]
async fn steer_receipt_resolves_while_stream_acquisition_is_blocked() {
    assert_steer_admitted_during_request(true, true).await;
}

#[tokio::test]
async fn steer_receipt_resolves_while_non_streaming_request_is_blocked() {
    assert_steer_admitted_during_request(false, false).await;
}
