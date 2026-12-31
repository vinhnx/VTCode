use super::*;
use crate::exec::events::{ItemCompletedEvent, ItemStartedEvent, ItemUpdatedEvent, ThreadItemDetails};

/// Streams a partial thought and answer and drops the connection, then answers
/// with `answer` and no thought.
struct DropsOnceProvider {
    dropped: std::sync::atomic::AtomicBool,
    answer: &'static str,
}

#[async_trait]
impl LLMProvider for DropsOnceProvider {
    fn name(&self) -> &str {
        "drops-once-provider"
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    async fn generate(&self, _request: LLMRequest) -> Result<LLMResponse, LLMError> {
        Err(LLMError::Provider {
            message: "generate is unused".to_string(),
            metadata: None,
        })
    }

    async fn stream_normalized(&self, _request: LLMRequest) -> Result<LLMNormalizedStream, LLMError> {
        let text = |delta: &str| Ok(NormalizedStreamEvent::TextDelta { delta: delta.to_string() });
        if !self.dropped.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let thought = Ok(NormalizedStreamEvent::ReasoningDelta {
                delta: "Thinking. ".to_string(),
                source: ReasoningSource::ProviderSummary,
            });
            return Ok(Box::pin(stream::iter(vec![thought, text("Partial. ")])));
        }
        let response = Box::new(LLMResponse::new("test-model", self.answer));
        Ok(Box::pin(stream::iter(vec![text(self.answer), Ok(NormalizedStreamEvent::Done { response })])))
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["test-model".to_string()]
    }

    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }
}

/// Every text event of a cut-off attempt and its resend: item id, text, and
/// whether the event completed the item.
async fn events_of_a_resent_request(answer: &'static str) -> (Vec<TextEvent>, Vec<TextEvent>) {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    let mut provider: Box<dyn LLMProvider> = Box::new(DropsOnceProvider { dropped: false.into(), answer });

    let error = runtime
        .run_turn_once(&mut provider, LLMRequest::default(), None)
        .await
        .err()
        .expect("the first attempt is cut off");
    assert!(
        vtcode_commons::classify_anyhow_error(&error).is_retryable(),
        "a cut-off stream is a transient failure: {error:#}"
    );
    runtime
        .run_turn_once(&mut provider, LLMRequest::default(), None)
        .await
        .expect("the second attempt completes");

    let (mut answers, mut thoughts) = (Vec::new(), Vec::new());
    for event in runtime.take_emitted_events() {
        let (item, completed) = match event {
            ThreadEvent::ItemStarted(ItemStartedEvent { item })
            | ThreadEvent::ItemUpdated(ItemUpdatedEvent { item }) => (item, false),
            ThreadEvent::ItemCompleted(ItemCompletedEvent { item }) => (item, true),
            _ => continue,
        };
        match item.details {
            ThreadItemDetails::AgentMessage(message) => answers.push((item.id, message.text, completed)),
            ThreadItemDetails::Reasoning(reasoning) => thoughts.push((item.id, reasoning.text, completed)),
            _ => {}
        }
    }
    (answers, thoughts)
}

type TextEvent = (String, String, bool);

/// The first event shows `partial`; the last completes the same item with `end`.
fn assert_replaced(events: &[TextEvent], partial: &str, end: &str) {
    let (Some(first), Some(last)) = (events.first(), events.last()) else {
        panic!("no events for {partial:?}");
    };
    assert_eq!((first.1.as_str(), first.2), (partial, false), "{events:?}");
    assert_eq!((last.1.as_str(), last.2), (end, true), "{events:?}");
    assert!(events.iter().skip(1).all(|(id, text, _)| *id == first.0 && text == end), "{events:?}");
}

#[tokio::test]
async fn a_resent_request_replaces_the_text_its_failed_attempt_streamed() {
    let (answers, thoughts) = events_of_a_resent_request("Whole answer.").await;
    assert_replaced(&answers, "Partial. ", "Whole answer.");
    assert_replaced(&thoughts, "Thinking. ", "");
}

#[tokio::test]
async fn a_resent_request_without_text_closes_the_partial_answer() {
    let (answers, _) = events_of_a_resent_request("").await;
    assert_replaced(&answers, "Partial. ", "");
}
