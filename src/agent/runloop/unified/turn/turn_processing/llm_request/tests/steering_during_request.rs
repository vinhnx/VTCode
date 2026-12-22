use super::*;
use futures::{StreamExt, stream};
use tokio::sync::Notify;
use vtcode_core::core::agent::steering::{FollowUpSteer, SteerOutcome, SteeringMessage};

struct GatedProvider {
    streaming: bool,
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

async fn assert_steer_admitted_during_request(streaming: bool) {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let mut backing = TestTurnProcessingBacking::new().await;
    backing.set_steering_receiver(receiver);
    backing.set_provider(Box::new(GatedProvider {
        streaming,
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
    let outcome = tokio::time::timeout(Duration::from_secs(1), receipt)
        .await
        .expect("steer receipt must resolve while the provider request is blocked")
        .expect("steer receipt sender dropped");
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

#[tokio::test]
async fn steer_receipt_resolves_while_streaming_request_is_blocked() {
    assert_steer_admitted_during_request(true).await;
}

#[tokio::test]
async fn steer_receipt_resolves_while_non_streaming_request_is_blocked() {
    assert_steer_admitted_during_request(false).await;
}
