use super::*;
use crate::core::agent::steering::{SteerOutcome, SteerRejection};
use async_trait::async_trait;
use futures::stream;
use std::time::Duration;

use crate::llm::provider::{
    LLMError, LLMNormalizedStream, LLMStream, LLMStreamEvent, NormalizedStreamEvent, ReasoningSource,
};

#[derive(Clone)]
struct CompletedOnlyStreamProvider {
    response: LLMResponse,
}

#[derive(Clone)]
struct DeltaStreamProvider {
    response: LLMResponse,
    text_delta: String,
    reasoning_delta: String,
    reasoning_source: ReasoningSource,
    tool_call_start: bool,
}

#[async_trait]
impl LLMProvider for CompletedOnlyStreamProvider {
    fn name(&self) -> &str {
        "test-provider"
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    async fn generate(&self, _request: LLMRequest) -> Result<LLMResponse, LLMError> {
        Ok(self.response.clone())
    }

    async fn stream(&self, _request: LLMRequest) -> Result<LLMStream, LLMError> {
        Ok(Box::pin(stream::iter(vec![Ok(LLMStreamEvent::Completed {
            response: Box::new(self.response.clone()),
        })])))
    }

    async fn stream_normalized(&self, _request: LLMRequest) -> Result<LLMNormalizedStream, LLMError> {
        Ok(Box::pin(stream::iter(vec![Ok(NormalizedStreamEvent::Done {
            response: Box::new(self.response.clone()),
        })])))
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["test-model".to_string()]
    }

    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }
}

#[async_trait]
impl LLMProvider for DeltaStreamProvider {
    fn name(&self) -> &str {
        "delta-provider"
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    async fn generate(&self, _request: LLMRequest) -> Result<LLMResponse, LLMError> {
        Ok(self.response.clone())
    }

    async fn stream(&self, _request: LLMRequest) -> Result<LLMStream, LLMError> {
        Ok(Box::pin(stream::iter(vec![Ok(LLMStreamEvent::Completed {
            response: Box::new(self.response.clone()),
        })])))
    }

    async fn stream_normalized(&self, _request: LLMRequest) -> Result<LLMNormalizedStream, LLMError> {
        let mut events = vec![Ok(NormalizedStreamEvent::ReasoningDelta {
            delta: self.reasoning_delta.clone(),
            source: self.reasoning_source,
        })];
        if self.tool_call_start {
            events.push(Ok(NormalizedStreamEvent::ToolCallStart {
                call_id: "call_test".to_string(),
                name: Some("read_file".to_string()),
            }));
        }
        events.extend([
            Ok(NormalizedStreamEvent::TextDelta { delta: self.text_delta.clone() }),
            Ok(NormalizedStreamEvent::Done { response: Box::new(self.response.clone()) }),
        ]);
        Ok(Box::pin(stream::iter(events)))
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["test-model".to_string()]
    }

    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }
}

/// A provider whose stream delivers deltas but never the terminal `Done`
/// event, modelling a truncated connection that ends without an error.
#[derive(Clone)]
struct IncompleteStreamProvider;

#[async_trait]
impl LLMProvider for IncompleteStreamProvider {
    fn name(&self) -> &str {
        "incomplete-provider"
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

    async fn stream(&self, _request: LLMRequest) -> Result<LLMStream, LLMError> {
        Ok(Box::pin(stream::iter(Vec::<Result<LLMStreamEvent, LLMError>>::new())))
    }

    async fn stream_normalized(&self, _request: LLMRequest) -> Result<LLMNormalizedStream, LLMError> {
        Ok(Box::pin(stream::iter(vec![Ok(NormalizedStreamEvent::TextDelta {
            delta: "partial output".to_string(),
        })])))
    }

    fn supported_models(&self) -> Vec<String> {
        vec!["test-model".to_string()]
    }

    fn validate_request(&self, _request: &LLMRequest) -> Result<(), LLMError> {
        Ok(())
    }
}

#[tokio::test]
async fn truncated_stream_is_reported_as_failure_not_partial_success() {
    let mut provider_box: Box<dyn LLMProvider> = Box::new(IncompleteStreamProvider);
    let mut steering = RuntimeSteering::default();
    let mut seen_progress = Vec::new();
    let mut callback = |event| seen_progress.push(event);

    let error = ProviderRuntimeModelAdapter::new(&mut provider_box, &mut steering)
        .execute(LLMRequest::default(), None, &mut callback)
        .await
        .expect_err("a stream without Done must not become a successful response");

    assert!(
        error.to_string().contains("ended before the provider reported completion"),
        "unexpected error text: {error}"
    );
    // The deltas still reached the UI; only the success claim is refused.
    assert_eq!(seen_progress, vec![RuntimeModelProgress::OutputDelta("partial output".to_string())]);
}

#[tokio::test]
async fn run_turn_once_fails_closed_and_keeps_no_partial_turn_on_truncated_stream() {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    let mut provider_box: Box<dyn LLMProvider> = Box::new(IncompleteStreamProvider);

    let result = runtime.run_turn_once(&mut provider_box, LLMRequest::default(), None).await;

    assert!(result.is_err(), "a truncated stream must fail the turn");
    assert!(runtime.state.messages.is_empty(), "no partial assistant turn may be committed");
}

#[tokio::test]
async fn queued_follow_up_inputs_are_applied_one_at_a_time() {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut runtime = AgentRuntime::new(state, None, Some(receiver));

    sender
        .send(SteeringMessage::FollowUpInput(FollowUpSteer::new("first".to_string())))
        .expect("first follow-up should queue");
    sender
        .send(SteeringMessage::FollowUpInput(FollowUpSteer::new("second".to_string())))
        .expect("second follow-up should queue");

    assert_eq!(runtime.poll_turn_control().await, RuntimeControl::Continue);
    assert!(runtime.has_pending_follow_up_inputs());
    assert!(runtime.state.messages.is_empty());

    assert_eq!(runtime.run_until_idle().as_deref(), Some("first"));
    assert_eq!(
        runtime
            .state
            .messages
            .last()
            .map(|message| message.get_text_content().into_owned()),
        Some("first".to_string())
    );
    assert!(runtime.has_pending_follow_up_inputs());

    assert_eq!(runtime.run_until_idle().as_deref(), Some("second"));
    assert_eq!(
        runtime
            .state
            .messages
            .last()
            .map(|message| message.get_text_content().into_owned()),
        Some("second".to_string())
    );
    assert!(!runtime.has_pending_follow_up_inputs());
}

#[test]
fn follow_up_queue_has_bounded_identity_preserving_fifo() {
    let mut steering = RuntimeSteering::default();
    let total_capacity = MAX_QUEUED_FOLLOW_UP_INTENTS + MAX_OVERFLOW_FOLLOW_UP_INTENTS;
    for index in 0..total_capacity {
        assert!(
            steering.try_queue_follow_up_input(format!("input-{index}")).is_ok(),
            "input {index} must be accepted within the combined capacity"
        );
    }
    let error = steering
        .try_queue_follow_up_input("overflow".to_string())
        .expect_err("overflow must be reported once both buffers are full");
    assert_eq!(error.capacity, total_capacity);

    // Primary FIFO drains first in order; overflow parks then refill.
    let first = steering.pop_follow_up_intent().expect("first intent should exist");
    let second = steering.pop_follow_up_intent().expect("second intent should exist");
    assert_ne!(first.id(), second.id());
    assert_eq!(first.text(), "input-0");
    assert_eq!(second.text(), "input-1");
}

#[test]
fn retain_pending_follow_ups_filters_queued_but_not_model_facing_intents() {
    let mut steering = RuntimeSteering::default();
    steering
        .try_queue_follow_up_input("already applied".to_string())
        .expect("queue applied");
    assert_eq!(steering.drain_follow_up_intents_to_in_flight().len(), 1);
    for index in 0..MAX_QUEUED_FOLLOW_UP_INTENTS {
        steering
            .try_queue_follow_up_input(format!("primary-{index}"))
            .expect("fill primary");
    }
    steering
        .try_queue_follow_up_input("stale overflow".to_string())
        .expect("park stale");
    steering
        .try_queue_follow_up_input("keep overflow".to_string())
        .expect("park keep");

    steering.retain_pending_follow_up_intents(|intent| intent.text() != "stale overflow");

    let pending: Vec<_> = steering
        .pending_follow_up_intents_snapshot()
        .into_iter()
        .map(|intent| intent.text().to_string())
        .collect();
    assert_eq!(pending.first().map(String::as_str), Some("already applied"));
    assert_eq!(pending.last().map(String::as_str), Some("keep overflow"));
    assert!(!pending.iter().any(|text| text == "stale overflow"));
    assert_eq!(pending.len(), MAX_QUEUED_FOLLOW_UP_INTENTS + 2);
}

#[test]
fn follow_up_overflow_parks_instead_of_dropping_bursts() {
    let mut steering = RuntimeSteering::default();
    // Fill the primary FIFO.
    for index in 0..MAX_QUEUED_FOLLOW_UP_INTENTS {
        assert!(steering.try_queue_follow_up_input(format!("primary-{index}")).is_ok());
    }
    // Burst beyond primary parks in overflow rather than dropping.
    for index in 0..5 {
        assert!(steering.try_queue_follow_up_input(format!("overflow-{index}")).is_ok());
    }
    assert!(steering.has_pending_follow_up_inputs());

    // Drain the primary; overflow items must arrive afterwards in order.
    for index in 0..MAX_QUEUED_FOLLOW_UP_INTENTS {
        let intent = steering.pop_follow_up_intent().expect("primary intent");
        assert_eq!(intent.text(), format!("primary-{index}"));
    }
    for index in 0..5 {
        let intent = steering.pop_follow_up_intent().expect("overflow intent");
        assert_eq!(intent.text(), format!("overflow-{index}"));
    }
    assert!(!steering.has_pending_follow_up_inputs());
}

#[test]
fn pop_yields_overflow_when_primary_is_empty() {
    // In-flight occupancy can park new intents in overflow while the
    // primary FIFO is empty (admission counts in-flight). `has_pending`
    // staying true must never race a `None` pop.
    let mut steering = RuntimeSteering::default();
    for index in 0..MAX_QUEUED_FOLLOW_UP_INTENTS {
        assert!(steering.try_queue_follow_up_input(format!("inflight-{index}")).is_ok());
    }
    assert_eq!(steering.drain_follow_up_intents_to_in_flight().len(), MAX_QUEUED_FOLLOW_UP_INTENTS);
    assert!(steering.queued_follow_up_inputs.is_empty(), "primary must be empty after a full in-flight drain");
    assert!(steering.try_queue_follow_up_input("parked".to_string()).is_ok());
    assert!(steering.has_pending_follow_up_inputs());
    let intent = steering
        .pop_follow_up_intent()
        .expect("pop must yield overflow when primary is empty");
    assert_eq!(intent.text(), "parked");
}

#[test]
fn new_follow_up_does_not_overtake_parked_overflow() {
    let mut steering = RuntimeSteering::default();
    for index in 0..MAX_QUEUED_FOLLOW_UP_INTENTS {
        steering.try_queue_follow_up_input(format!("primary-{index}")).unwrap();
    }
    steering.try_queue_follow_up_input("older overflow".into()).unwrap();
    assert_eq!(steering.pop_follow_up_input().as_deref(), Some("primary-0"));
    steering.try_queue_follow_up_input("new input".into()).unwrap();
    for index in 1..MAX_QUEUED_FOLLOW_UP_INTENTS {
        assert_eq!(steering.pop_follow_up_input().as_deref(), Some(format!("primary-{index}").as_str()));
    }
    assert_eq!(steering.pop_follow_up_input().as_deref(), Some("older overflow"));
    assert_eq!(steering.pop_follow_up_input().as_deref(), Some("new input"));
}

#[test]
fn recovered_follow_up_releases_capacity_without_overtaking() {
    let mut steering = RuntimeSteering::default();
    let capacity = MAX_QUEUED_FOLLOW_UP_INTENTS + MAX_OVERFLOW_FOLLOW_UP_INTENTS;
    for index in 0..capacity {
        steering.try_queue_follow_up_input(format!("queued-{index}")).unwrap();
    }
    steering
        .try_queue_recovered_follow_up(QueuedFollowUpIntent::from_parts("id", "recovered"))
        .unwrap();
    assert_eq!(steering.pop_follow_up_input().as_deref(), Some("queued-0"));
    assert!(steering.try_queue_follow_up_input("too-soon".into()).is_err());
    assert_eq!(steering.pop_follow_up_input().as_deref(), Some("queued-1"));
    steering.try_queue_follow_up_input("newer".into()).unwrap();
    for index in 2..capacity {
        assert_eq!(steering.pop_follow_up_input().as_deref(), Some(format!("queued-{index}").as_str()));
    }
    assert_eq!(steering.pop_follow_up_input().as_deref(), Some("recovered"));
    assert_eq!(steering.pop_follow_up_input().as_deref(), Some("newer"));
}

#[test]
fn recovered_follow_up_stays_ordered_and_drains_mid_turn() {
    let mut steering = RuntimeSteering::default();
    let capacity = MAX_QUEUED_FOLLOW_UP_INTENTS + MAX_OVERFLOW_FOLLOW_UP_INTENTS;
    for index in 0..capacity {
        steering.try_queue_follow_up_input(format!("queued-{index}")).unwrap();
    }
    steering
        .try_queue_recovered_follow_up(QueuedFollowUpIntent::from_parts("recovered-id", "interrupted"))
        .unwrap();
    assert!(steering.try_queue_follow_up_input("newer".into()).is_err());
    let mut delivered = Vec::new();
    while steering.has_pending_follow_up_inputs() {
        delivered.extend(steering.drain_follow_up_intents_to_in_flight());
    }
    assert_eq!(delivered.len(), capacity + 1);
    for (index, intent) in delivered[..capacity].iter().enumerate() {
        assert_eq!(intent.text(), format!("queued-{index}"));
    }
    assert_eq!(delivered.last().unwrap().id(), "recovered-id");
}

#[test]
fn pending_snapshot_restores_in_flight_before_queued_intents() {
    let state = AgentSessionState::new("session".into(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    runtime.try_queue_follow_up_input("first".into()).unwrap();
    runtime.try_queue_follow_up_input("second".into()).unwrap();
    assert_eq!(runtime.run_until_idle().as_deref(), Some("first"));
    let snapshot = runtime.steering.pending_follow_up_intents_snapshot();
    let mut restored = AgentRuntime::new(AgentSessionState::new("restored".into(), 16, 128_000), None, None);
    restored.restore_follow_up_state(snapshot, Vec::new()).unwrap();
    assert_eq!(restored.run_until_idle().as_deref(), Some("first"));
    assert_eq!(restored.run_until_idle().as_deref(), Some("second"));
}

#[test]
fn run_until_idle_tags_and_acknowledges_follow_up_intent() {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    runtime
        .try_queue_follow_up_input("steer me".to_string())
        .expect("intent should be accepted");

    assert_eq!(runtime.run_until_idle().as_deref(), Some("steer me"));
    let message = runtime.state.messages.last().expect("tagged message should exist");
    let intent_id = message
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.intent_id())
        .expect("follow-up message should carry intent identity")
        .to_string();
    assert_eq!(
        message.metadata.as_ref().and_then(|metadata| metadata.source()),
        Some("user_input"),
        "ordinary steering input must remain attributed to the user"
    );
    assert!(runtime.applied_follow_up_intent_ids().is_empty());
    assert_eq!(runtime.steering.pending_follow_up_intents_snapshot().len(), 1);
    runtime.steering.acknowledge_durable_follow_up_intents();
    assert_eq!(runtime.applied_follow_up_intent_ids().back(), Some(&intent_id));
}

#[test]
fn run_until_idle_preserves_synthetic_follow_up_provenance_at_turn_boundary() {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    runtime
        .try_queue_synthetic_follow_up_input("continue the saved plan".to_string())
        .expect("harness intent should be accepted");

    assert_eq!(runtime.run_until_idle().as_deref(), Some("continue the saved plan"));

    let message = runtime.state.messages.last().expect("turn-boundary message should be present");
    let metadata = message.metadata.as_ref().expect("turn-boundary message should have metadata");
    assert_eq!(metadata.source(), Some("synthetic"));
    assert!(metadata.is_synthetic());
    assert!(metadata.intent_id().is_some(), "synthetic message must retain its recovery identity");

    let pending = runtime.steering.pending_follow_up_intents_snapshot();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].provenance(), FollowUpProvenance::Synthetic);
}

#[test]
fn follow_up_provenance_round_trips_and_legacy_intents_default_to_user_input() {
    let synthetic =
        QueuedFollowUpIntent::new_with_provenance("auto continue".to_string(), FollowUpProvenance::Synthetic);
    let encoded = serde_json::to_value(&synthetic).expect("intent should serialize");
    assert_eq!(encoded["provenance"], "synthetic");
    let restored: QueuedFollowUpIntent = serde_json::from_value(encoded).expect("intent should deserialize");
    assert_eq!(restored.provenance(), FollowUpProvenance::Synthetic);

    let legacy = serde_json::json!({"id": "legacy", "text": "continue"});
    let restored_legacy: QueuedFollowUpIntent =
        serde_json::from_value(legacy).expect("legacy intent without provenance should deserialize");
    assert_eq!(restored_legacy.provenance(), FollowUpProvenance::UserInput);
}

#[test]
fn recovery_replays_only_unrepresented_intent_ids() {
    let pending = QueuedFollowUpIntent::from_parts_with_provenance(
        "intent-pending",
        "finish the request",
        FollowUpProvenance::Synthetic,
    );
    let same_text_different_id = QueuedFollowUpIntent::from_parts("intent-distinct", pending.text());

    let mut interrupted = AgentRuntime::new(AgentSessionState::new("session".to_string(), 16, 128_000), None, None);
    interrupted
        .restore_follow_up_state([pending.clone(), same_text_different_id.clone()], Vec::new())
        .expect("unwritten intents should be recoverable");
    assert_eq!(interrupted.steering.pending_follow_up_intents().len(), 2);
    assert_eq!(interrupted.steering.pending_follow_up_intents()[0], pending);
    assert_eq!(interrupted.steering.pending_follow_up_intents()[1], same_text_different_id);
    interrupted
        .restore_follow_up_state([pending.clone(), pending.clone(), same_text_different_id.clone()], Vec::new())
        .expect("repeated restore should not duplicate queued IDs");
    assert_eq!(interrupted.steering.pending_follow_up_intents().len(), 2);

    let mut duplicate_envelope = AgentRuntime::new(AgentSessionState::new("other".into(), 16, 128_000), None, None);
    duplicate_envelope
        .restore_follow_up_state([pending.clone(), pending.clone(), same_text_different_id.clone()], Vec::new())
        .unwrap();
    assert_eq!(duplicate_envelope.steering.pending_follow_up_intents().len(), 2);

    let mut acknowledged = AgentRuntime::new(AgentSessionState::new("acknowledged".into(), 16, 128_000), None, None);
    acknowledged.steering.acknowledge_follow_up_intent(pending.id());
    acknowledged
        .restore_follow_up_state([pending.clone(), same_text_different_id.clone()], Vec::new())
        .unwrap();
    assert_eq!(acknowledged.steering.pending_follow_up_intents().len(), 1);
    assert_eq!(acknowledged.steering.pending_follow_up_intents()[0].id(), "intent-distinct");

    let mut restarted_state = AgentSessionState::new("session".to_string(), 16, 128_000);
    restarted_state.add_user_message_with_intent(pending.text().to_string(), Some(pending.id().to_string()));
    let mut restarted = AgentRuntime::new(restarted_state, None, None);
    restarted
        .restore_follow_up_state([pending.clone(), same_text_different_id], Vec::new())
        .expect("distinct pending intent should fit the recovery queue");

    assert_eq!(restarted.steering.pending_follow_up_intents().len(), 1);
    assert_eq!(restarted.steering.pending_follow_up_intents()[0].id(), "intent-distinct");
    assert_eq!(restarted.steering.pending_follow_up_intents()[0].provenance(), FollowUpProvenance::UserInput);
}

#[test]
fn no_archive_release_reuses_follow_up_capacity_without_applied_ids() {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    let total_capacity = MAX_QUEUED_FOLLOW_UP_INTENTS + MAX_OVERFLOW_FOLLOW_UP_INTENTS;
    for index in 0..total_capacity {
        runtime
            .try_queue_follow_up_input(format!("input-{index}"))
            .expect("intent should be accepted");
    }

    for _ in 0..total_capacity {
        runtime.run_until_idle().expect("queued intent should become a user message");
    }
    // In-flight holds every accepted intent, so the primary FIFO is full
    // and a new intent parks in overflow instead of failing.
    assert!(runtime.try_queue_follow_up_input("parked-0".to_string()).is_ok());
    for index in 1..MAX_OVERFLOW_FOLLOW_UP_INTENTS {
        assert!(runtime.try_queue_follow_up_input(format!("parked-{index}")).is_ok());
    }
    assert!(runtime.try_queue_follow_up_input("rejected".to_string()).is_err());

    runtime.steering.release_in_flight_follow_up_intents_without_persistence();
    assert!(runtime.try_queue_follow_up_input("after-release".to_string()).is_ok());
    assert!(runtime.applied_follow_up_intent_ids().is_empty());
}

#[tokio::test]
async fn paused_runtime_resumes_and_preserves_follow_up_inputs() {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut runtime = AgentRuntime::new(state, None, Some(receiver));

    sender.send(SteeringMessage::Pause).expect("pause should send");
    sender
        .send(SteeringMessage::FollowUpInput(FollowUpSteer::new("queued while paused".to_string())))
        .expect("follow-up should send");
    sender.send(SteeringMessage::Resume).expect("resume should send");

    assert_eq!(runtime.poll_turn_control().await, RuntimeControl::Resumed);
    assert!(runtime.has_pending_follow_up_inputs());
    assert_eq!(runtime.run_until_idle().as_deref(), Some("queued while paused"));
}

#[tokio::test]
async fn paused_runtime_stop_request_wins() {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut runtime = AgentRuntime::new(state, None, Some(receiver));

    sender.send(SteeringMessage::Pause).expect("pause should send");
    sender.send(SteeringMessage::SteerStop).expect("stop should send");

    assert_eq!(runtime.poll_turn_control().await, RuntimeControl::StopRequested);
    assert!(!runtime.has_pending_follow_up_inputs());
}

#[tokio::test]
async fn run_turn_once_uses_completed_payload_when_no_deltas_exist() {
    let response = LLMResponse {
        content: Some("### Header\n- item".to_string()),
        model: "test-model".to_string(),
        finish_reason: FinishReason::Stop,
        reasoning: Some("**why** this works".to_string()),
        reasoning_details: Some(vec!["continuation detail".to_string()]),
        ..Default::default()
    };
    let provider = CompletedOnlyStreamProvider { response: response.clone() };
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    let mut provider_box: Box<dyn LLMProvider> = Box::new(provider);
    let request = LLMRequest {
        model: "test-model".to_string(),
        ..Default::default()
    };

    let turn = runtime
        .run_turn_once(&mut provider_box, request, None)
        .await
        .expect("run_turn_once should succeed");

    assert_eq!(turn.content, "### Header\n- item");
    assert_eq!(turn.reasoning, None);
    assert_eq!(turn.response.content.as_deref(), Some("### Header\n- item"));
    assert_eq!(turn.response.reasoning.as_deref(), Some("**why** this works"));
    assert_eq!(turn.response.reasoning_details.as_deref(), Some(["continuation detail".to_string()].as_slice()));
}

#[tokio::test]
async fn provider_runtime_model_adapter_emits_delta_progress() {
    let response = LLMResponse {
        content: Some("hello world".to_string()),
        model: "test-model".to_string(),
        finish_reason: FinishReason::Stop,
        reasoning: Some("trace".to_string()),
        ..Default::default()
    };
    let provider = DeltaStreamProvider {
        response,
        text_delta: "hello world".to_string(),
        reasoning_delta: "trace".to_string(),
        reasoning_source: ReasoningSource::ProviderSummary,
        tool_call_start: false,
    };
    let mut steering = RuntimeSteering::default();
    let mut provider_box: Box<dyn LLMProvider> = Box::new(provider);
    let request = LLMRequest {
        model: "test-model".to_string(),
        ..Default::default()
    };

    let mut adapter = ProviderRuntimeModelAdapter::new(&mut provider_box, &mut steering);
    let mut seen_progress = Vec::new();
    let mut callback = |event| seen_progress.push(event);
    let output = adapter
        .execute(request, None, &mut callback)
        .await
        .expect("adapter execution should succeed");

    assert_eq!(output.response.content.as_deref(), Some("hello world"));
    assert_eq!(output.response.reasoning.as_deref(), Some("trace"));
    assert_eq!(
        seen_progress,
        vec![
            RuntimeModelProgress::ReasoningDelta("trace".to_string()),
            RuntimeModelProgress::OutputDelta("hello world".to_string()),
        ]
    );
}

#[tokio::test]
async fn adapter_hides_unclassified_reasoning_but_keeps_text_and_metadata() {
    let response = LLMResponse {
        content: Some("hello".to_string()),
        model: "test-model".to_string(),
        finish_reason: FinishReason::Stop,
        reasoning: Some("private trace".to_string()),
        reasoning_details: Some(vec!["continuation detail".to_string()]),
        ..Default::default()
    };
    let provider = DeltaStreamProvider {
        response,
        text_delta: "hello".to_string(),
        reasoning_delta: "private trace".to_string(),
        reasoning_source: ReasoningSource::Unknown,
        tool_call_start: false,
    };
    let mut steering = RuntimeSteering::default();
    let mut provider_box: Box<dyn LLMProvider> = Box::new(provider);
    let mut seen_progress = Vec::new();
    let mut callback = |event| seen_progress.push(event);
    let output = ProviderRuntimeModelAdapter::new(&mut provider_box, &mut steering)
        .execute(LLMRequest::default(), None, &mut callback)
        .await
        .expect("adapter execution should succeed");

    assert_eq!(output.response.reasoning.as_deref(), Some("private trace"));
    assert_eq!(output.response.reasoning_details.as_deref(), Some(["continuation detail".to_string()].as_slice()));
    assert_eq!(
        seen_progress,
        vec![
            RuntimeModelProgress::ProviderActivity,
            RuntimeModelProgress::OutputDelta("hello".to_string())
        ]
    );
    assert!(
        !seen_progress
            .iter()
            .any(|event| matches!(event, RuntimeModelProgress::ToolCallStarted { .. }))
    );
}

#[tokio::test]
async fn adapter_emits_structured_tool_call_status_without_textual_trigger() {
    let provider = DeltaStreamProvider {
        response: LLMResponse {
            model: "test-model".to_string(),
            finish_reason: FinishReason::ToolCalls,
            ..Default::default()
        },
        text_delta: String::new(),
        reasoning_delta: String::new(),
        reasoning_source: ReasoningSource::Unknown,
        tool_call_start: true,
    };
    let mut steering = RuntimeSteering::default();
    let mut provider_box: Box<dyn LLMProvider> = Box::new(provider);
    let mut seen_progress = Vec::new();
    let mut callback = |event| seen_progress.push(event);
    ProviderRuntimeModelAdapter::new(&mut provider_box, &mut steering)
        .execute(LLMRequest::default(), None, &mut callback)
        .await
        .expect("adapter execution should succeed");

    assert!(seen_progress.iter().any(|event| matches!(
        event,
        RuntimeModelProgress::ToolCallStarted { call_id, name }
            if call_id == "call_test" && name.as_deref() == Some("read_file")
    )));
}

#[test]
fn streaming_lifecycle_bridge_tracks_tool_call_item_ids() {
    let mut bridge = StreamingLifecycleBridge::new(None, "turn_tool_map", 5, 2);
    bridge.on_progress(RuntimeModelProgress::ToolCallStarted {
        call_id: "call_42".to_string(),
        name: Some("shell".to_string()),
    });

    let item_ids = bridge.take_streamed_tool_call_items();
    assert_eq!(
        item_ids.get("call_42").map(|(item_id, _)| item_id.as_str()),
        Some("turn_tool_map-step-5-assistant-stream-2-tool-call-call_42")
    );
    assert_eq!(item_ids.get("call_42").map(|(_, name)| name.as_str()), Some("shell"));
}

#[test]
fn update_throttle_first_update_is_eager() {
    let mut throttle = UpdateThrottle::new();
    let now = Instant::now();
    assert!(throttle.is_first());
    // No new bytes, but eager (first update) should still emit.
    assert!(throttle.should_emit(0, throttle.is_first(), 1024, None, now));
    throttle.record_at(0, now, true);
    assert!(!throttle.is_first());
}

#[test]
fn update_throttle_requires_min_bytes_after_first() {
    let mut throttle = UpdateThrottle::new();
    let now = Instant::now();
    throttle.record_at(0, now, true);
    // 500 bytes is below the 1024 threshold and not eager -> no emit.
    assert!(!throttle.should_emit(500, false, 1024, None, now));
    // 1024 bytes meets the absolute threshold.
    assert!(throttle.should_emit(1024, false, 1024, None, now));
}

#[test]
fn update_throttle_requires_proportional_growth_after_large_snapshots() {
    let mut throttle = UpdateThrottle::new();
    let now = Instant::now();
    throttle.record_at(80_000, now, true);
    // A fixed 1 KiB threshold would emit a nearly complete 80 KiB body again
    // for almost every small delta.
    assert!(!throttle.should_emit(80_999, false, 1024, None, now));
    assert!(throttle.should_emit(90_000, false, 1024, None, now));
}

#[test]
fn update_throttle_heartbeat_keeps_slow_content_moving_without_duplicate_snapshots() {
    let mut throttle = UpdateThrottle::new();
    let start = Instant::now();
    throttle.record_at(10_000, start, true);

    assert!(!throttle.should_emit(11_024, false, 1024, None, start + Duration::from_millis(499)));
    assert!(throttle.should_emit(11_024, false, 1024, None, start + Duration::from_millis(500)));
    throttle.record_at(11_024, start + Duration::from_millis(500), false);

    // Once the heartbeat snapshot is recorded, an unchanged body must not emit
    // again just because another interval elapsed.
    assert!(!throttle.should_emit(11_024, false, 1024, None, start + Duration::from_secs(1)));
    assert!(throttle.should_emit(12_048, false, 1024, None, start + Duration::from_secs(1)));
}

#[test]
fn update_throttle_heartbeat_has_a_per_turn_budget() {
    let mut throttle = UpdateThrottle::new();
    let start = Instant::now();
    throttle.record_at(10_000, start, true);
    let mut now = start;
    let mut len = 10_000usize;
    for _ in 0..16 {
        now += Duration::from_millis(500);
        len += 1024;
        assert!(throttle.should_emit(len, false, 1024, None, now));
        throttle.record_at(len, now, false);
    }

    now += Duration::from_millis(500);
    len += 1024;
    assert!(!throttle.should_emit(len, false, 1024, None, now), "heartbeats must stop at the per-turn budget");
    // Proportional growth still advances after the heartbeat budget is gone.
    len += 8 * 1024;
    assert!(throttle.should_emit(len, false, 1024, None, now));
}

#[test]
fn update_throttle_sparse_large_deltas_keep_snapshot_bytes_bounded() {
    let mut throttle = UpdateThrottle::new();
    let start = Instant::now();
    throttle.record_at(0, start, true);

    let final_len = 1024 * 1024;
    let mut now = start;
    let mut last_emitted_len = 0usize;
    let mut snapshot_bytes = 0usize;
    for index in 1..=1024 {
        now += Duration::from_millis(2100);
        let len = index * 1024;
        if throttle.should_emit(len, false, 1024, None, now) {
            throttle.record_at(len, now, false);
            last_emitted_len = len;
            snapshot_bytes += len;
        }
    }

    assert!(
        last_emitted_len >= final_len * 95 / 100,
        "sparse output must keep advancing near completion: last={last_emitted_len}"
    );
    assert!(
        final_len - last_emitted_len <= final_len / 8 + 1024,
        "sparse output must bound the un-emitted backlog: tail={}",
        final_len - last_emitted_len
    );
    assert!(
        snapshot_bytes <= final_len * 16,
        "sparse full snapshots must stay near body scale: bytes={snapshot_bytes}, body={final_len}"
    );
}

#[test]
fn update_throttle_slow_stream_stays_live_without_snapshot_blowup() {
    let mut throttle = UpdateThrottle::new();
    let start = Instant::now();
    throttle.record_at(0, start, true);

    let step = Duration::from_millis(100);
    let final_len = 320_000usize;
    let mut now = start;
    let mut last_emit_at = start;
    let mut last_emit_len = 0usize;
    let mut snapshot_bytes = 0usize;
    let mut max_gap = Duration::ZERO;
    let mut emitted = 0usize;

    for step_index in 1..=400 {
        now += step;
        let len = step_index * 800;
        if throttle.should_emit(len, false, 1024, None, now) {
            max_gap = max_gap.max(now.saturating_duration_since(last_emit_at));
            throttle.record_at(len, now, false);
            snapshot_bytes += len;
            last_emit_len = len;
            last_emit_at = now;
            emitted += 1;
        }
    }

    assert!(
        last_emit_len >= final_len * 85 / 100,
        "updates must continue near the end of the response; completion flushes the final tail: last={last_emit_len}"
    );
    assert!(emitted >= 20, "a 40-second response must visibly advance: {emitted} updates");
    assert!(
        max_gap <= Duration::from_secs(5) + step,
        "large slow content must advance well inside the old multi-second freeze: {max_gap:?}"
    );
    assert!(
        snapshot_bytes <= final_len * 16,
        "slow full snapshots must stay near body scale: bytes={snapshot_bytes}, body={final_len}"
    );
}

#[test]
fn update_throttle_stops_at_max_events() {
    let mut throttle = UpdateThrottle::new();
    let now = Instant::now();
    for _ in 0..2 {
        assert!(throttle.should_emit(0, true, 256, Some(2), now));
        throttle.record_at(0, now, true);
    }
    // Cap reached; even an eager signal cannot emit.
    assert!(!throttle.should_emit(0, true, 256, Some(2), now));
}

#[test]
fn update_throttle_without_budget_keeps_emitting_after_64kb_with_bounded_snapshot_bytes() {
    let mut throttle = UpdateThrottle::new();
    let mut now = Instant::now();
    assert!(throttle.should_emit(0, true, 1024, None, now));
    throttle.record_at(0, now, true);

    let final_len = 128 * 1024;
    let mut emitted = 1;
    let mut last_emitted_len = 0usize;
    let mut snapshot_bytes = 0usize;
    let mut len = 0usize;
    while len < final_len {
        len += 1024;
        now += Duration::from_millis(50);
        if throttle.should_emit(len, false, 1024, None, now) {
            throttle.record_at(len, now, false);
            emitted += 1;
            last_emitted_len = len;
            snapshot_bytes += len;
        }
    }

    assert!(
        last_emitted_len >= 120 * 1024,
        "updates must continue near the end of the response, not freeze at 64 KB: last={last_emitted_len}"
    );
    assert!(
        snapshot_bytes <= final_len * 10,
        "full snapshots must not amplify the body quadratically: bytes={snapshot_bytes}, body={final_len}"
    );
    assert!(emitted >= 20, "the response should visibly advance more than a handful of times: {emitted}");
}

#[test]
fn update_throttle_advance_to_does_not_count_event() {
    let mut throttle = UpdateThrottle::new();
    let now = Instant::now();
    throttle.advance_to(100);
    assert!(throttle.is_first());
    // last_emit_len is now 100; 100 new bytes is below 256 threshold.
    assert!(!throttle.should_emit(200, false, 256, Some(2), now));
    // 256 new bytes past 100 meets the threshold.
    assert!(throttle.should_emit(356, false, 256, Some(2), now));
}

#[tokio::test]
async fn admitted_steer_receives_one_accepted_outcome_with_a_stable_intent_id() {
    let mut steering = RuntimeSteering::default();
    let (steer, receipt) = FollowUpSteer::channel("ship it".to_string());

    let intent = steering.admit_follow_up_steer(steer).expect("steer should be admitted");
    let outcome = receipt.await.expect("receipt must be resolved");

    assert_eq!(outcome, SteerOutcome::Accepted { intent_id: intent.id().to_string() });
    assert_eq!(intent.text(), "ship it");
    assert!(steering.has_pending_follow_up_inputs());
    // The receipt resolves once: dropping the outcome cannot produce a second.
    assert_eq!(steering.pending_follow_up_intents().len(), 1);
}

#[test]
fn pop_follow_up_for_turn_returns_client_identity_for_row_retirement() {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    let mut steer = FollowUpSteer::new("row linked".to_string());
    steer.client_id = Some(7);
    let intent = runtime.admit_follow_up_steer(steer).expect("steer should be admitted");
    let intent_id = intent.id().to_string();
    assert!(!intent_id.is_empty());
    assert!(runtime.has_pending_follow_up_inputs());

    let delivered = runtime.pop_follow_up_for_turn().expect("admitted intent should pop");
    assert_eq!(delivered.text, "row linked");
    assert!(!runtime.has_pending_follow_up_inputs());
    assert_eq!(delivered.client_id, Some(7));
    assert!(runtime.pop_follow_up_for_turn().is_none());

    // The legacy text-only pop delegates to the same delivery path.
    runtime
        .try_queue_follow_up_input("plain".to_string())
        .expect("intent should be accepted");
    assert_eq!(runtime.run_until_idle().as_deref(), Some("plain"));
}

#[test]
fn restore_follow_up_state_strips_sender_client_identity() {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    let recovered = QueuedFollowUpIntent::new("from previous session".to_string()).with_client_id(Some(7));

    runtime
        .restore_follow_up_state([recovered], [])
        .expect("recovered intent should restore");

    let pending = runtime.split_mut().1.pending_follow_up_intents_snapshot();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].client_id(),
        None,
        "a recovered intent must not carry a previous session's registry sequence into this process"
    );
}

#[tokio::test]
async fn closing_admission_rejects_late_steers_without_queueing_them() {
    let mut steering = RuntimeSteering::default();
    steering.close_admission();

    let (steer, receipt) = FollowUpSteer::channel("too late".to_string());
    assert!(steering.admit_follow_up_steer(steer).is_none());

    assert_eq!(receipt.await.unwrap(), SteerOutcome::Rejected { reason: SteerRejection::TurnClosing });
    assert!(!steering.has_pending_follow_up_inputs());

    // A new turn reopens admission.
    steering.open_admission();
    assert!(
        steering
            .admit_follow_up_steer(FollowUpSteer::new("next turn".to_string()))
            .is_some()
    );
}

#[tokio::test]
async fn late_steers_are_rejected_when_the_next_turn_drains_the_channel() {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut steering = RuntimeSteering::new(Some(receiver));
    steering.close_admission();

    let (steer, receipt) = FollowUpSteer::channel("after close".to_string());
    sender
        .send(SteeringMessage::FollowUpInput(steer))
        .expect("late steer queued in channel");

    // Reopening without draining would silently admit it into the next turn.
    steering.drain_rejected_steers();
    steering.open_admission();

    assert_eq!(
        receipt.await.expect("late receipt resolved"),
        SteerOutcome::Rejected { reason: SteerRejection::TurnClosing }
    );
    assert!(!steering.has_pending_follow_up_inputs());
}

#[tokio::test]
async fn cancellation_takes_precedence_over_a_pending_steer() {
    let mut steering = RuntimeSteering::default();
    steering.set_cancellation_precedence(true);

    let (steer, receipt) = FollowUpSteer::channel("outranked".to_string());
    assert!(steering.admit_follow_up_steer(steer).is_none());
    assert_eq!(receipt.await.unwrap(), SteerOutcome::Rejected { reason: SteerRejection::CancellationPrecedence });
}

#[tokio::test]
async fn a_full_follow_up_queue_rejects_the_steer() {
    let mut steering = RuntimeSteering::default();
    for _ in 0..(MAX_QUEUED_FOLLOW_UP_INTENTS + MAX_OVERFLOW_FOLLOW_UP_INTENTS) {
        steering.try_queue_follow_up_input("filler".to_string()).expect("fill queue");
    }

    let (steer, receipt) = FollowUpSteer::channel("overflow".to_string());
    assert!(steering.admit_follow_up_steer(steer).is_none());
    assert_eq!(receipt.await.unwrap(), SteerOutcome::Rejected { reason: SteerRejection::QueueFull });
}

#[tokio::test]
async fn distinct_steers_are_admitted_in_fifo_order_with_distinct_ids() {
    let mut steering = RuntimeSteering::default();
    let mut receipts = Vec::new();
    for text in ["first", "second", "third"] {
        let (steer, receipt) = FollowUpSteer::channel(text.to_string());
        assert!(steering.admit_follow_up_steer(steer).is_some());
        receipts.push(receipt);
    }
    let ids: Vec<String> =
        futures::future::join_all(receipts.into_iter().map(async |receipt| match receipt.await.unwrap() {
            SteerOutcome::Accepted { intent_id } => intent_id,
            other => panic!("unexpected outcome: {other:?}"),
        }))
        .await;
    assert_eq!(ids.len(), 3);
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3, "each steer must own a distinct intent id");

    let admitted: Vec<String> = (0..3)
        .map(|_| steering.pop_follow_up_intent().expect("intents stay FIFO").into_parts().1)
        .collect();
    assert_eq!(admitted, vec!["first", "second", "third"]);
}

#[test]
fn update_throttle_reset_restores_initial_state() {
    let mut throttle = UpdateThrottle::new();
    throttle.record_at(500, Instant::now(), true);
    assert!(!throttle.is_first());
    throttle.reset();
    assert!(throttle.is_first());
    assert!(throttle.should_emit(0, true, 1024, None, Instant::now()));
}

#[tokio::test]
async fn follow_up_after_completion_reopens_the_task() {
    let mut state = AgentSessionState::new("session".to_string(), 16, 128_000);
    state.is_completed = true;
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut runtime = AgentRuntime::new(state, None, Some(receiver));
    sender
        .send(SteeringMessage::FollowUpInput(FollowUpSteer::new("hold builds".to_string())))
        .expect("follow-up should queue");
    assert_eq!(runtime.poll_turn_control().await, RuntimeControl::Continue);

    assert_eq!(runtime.run_until_idle().as_deref(), Some("hold builds"));
    assert!(
        !runtime.state.is_completed,
        "a follow-up applied after completion must be answered, not dropped by the completion break"
    );
}

#[tokio::test]
async fn unapplied_follow_ups_are_handed_back_oldest_first_and_in_flight_stays() {
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    for text in ["applied", "second", "third"] {
        runtime.try_queue_follow_up_input(text.to_string()).expect("queue has room");
    }
    assert_eq!(runtime.run_until_idle().as_deref(), Some("applied"));

    assert_eq!(runtime.take_unapplied_follow_up_texts(), vec!["second".to_string(), "third".to_string()]);
    assert!(!runtime.has_pending_follow_up_inputs());
    assert!(runtime.take_unapplied_follow_up_texts().is_empty(), "hand-back is exactly once");
}

#[tokio::test]
async fn user_follow_up_starts_a_new_idle_stretch_but_synthetic_does_not() {
    // A user message deserves its own idle budget and final-answer
    // assessment; a runtime nudge must not reset them, or nags never end.
    let state = AgentSessionState::new("session".to_string(), 16, 128_000);
    let mut runtime = AgentRuntime::new(state, None, None);
    runtime.state.consecutive_idle_turns = 2;
    runtime.state.idle_completion_assessed = true;

    runtime
        .try_queue_synthetic_follow_up_input("keep going".to_string())
        .expect("synthetic follow-up should queue");
    assert_eq!(runtime.run_until_idle().as_deref(), Some("keep going"));
    assert_eq!(runtime.state.consecutive_idle_turns, 2);
    assert!(runtime.state.idle_completion_assessed);

    runtime
        .try_queue_follow_up_input("new question".to_string())
        .expect("user follow-up should queue");
    assert_eq!(runtime.run_until_idle().as_deref(), Some("new question"));
    assert_eq!(runtime.state.consecutive_idle_turns, 0);
    assert!(!runtime.state.idle_completion_assessed);
}
