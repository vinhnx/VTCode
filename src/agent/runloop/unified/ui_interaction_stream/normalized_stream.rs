use super::*;
use async_stream::try_stream;
use vtcode_core::llm::provider::{LLMStreamEvent, NormalizedStreamEvent};

pub(super) fn normalized_to_legacy_stream(
    mut stream: uni::LLMNormalizedStream,
) -> (uni::LLMStream, mpsc::Receiver<StreamProgressEvent>) {
    let (progress_tx, progress_rx) = mpsc::channel(256);
    let stream = try_stream! {
        let mut pending_usage = None;
        let mut provider_activity_reported = false;

        while let Some(event) = stream.next().await {
            match event? {
                NormalizedStreamEvent::TextDelta { delta } => {
                    yield LLMStreamEvent::Token { delta };
                }
                NormalizedStreamEvent::ReasoningDelta { delta, source } if source.is_public_summary() => {
                    yield LLMStreamEvent::Reasoning { delta };
                }
                NormalizedStreamEvent::ReasoningDelta { .. } => {
                    if !provider_activity_reported {
                        provider_activity_reported = true;
                        let _ = progress_tx.send(StreamProgressEvent::ProviderActivity).await;
                    }
                }
                NormalizedStreamEvent::ReasoningStage { stage } => {
                    yield LLMStreamEvent::ReasoningStage { stage };
                }
                NormalizedStreamEvent::ToolCallStart { call_id, name } => {
                    let _ = progress_tx.send(StreamProgressEvent::ToolCallStarted { call_id, name }).await;
                }
                NormalizedStreamEvent::ToolCallDelta { call_id, delta } => {
                    let _ = progress_tx.send(StreamProgressEvent::ToolCallDelta { call_id, delta }).await;
                }
                NormalizedStreamEvent::Usage { usage } => {
                    pending_usage = Some(usage);
                }
                NormalizedStreamEvent::Done { response } => {
                    let mut response = *response;
                    if response.usage.is_none() {
                        response.usage = pending_usage.take();
                    }
                    yield LLMStreamEvent::Completed {
                        response: Box::new(response),
                    };
                }
            }
        }
    };

    (Box::pin(stream), progress_rx)
}
