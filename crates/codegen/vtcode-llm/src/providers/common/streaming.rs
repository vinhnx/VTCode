//! OpenAI-compatible stream task ownership and dispatch.

use crate::provider::{LLMError, LLMStream, LLMStreamEvent};

/// Spawns an OpenAI-compatible streaming response handler.
/// Returns an `LLMStream` backed by a tokio task that processes chunks via
/// `process_openai_stream` with the `handle_openai_compatible_chunk` handler.
///
/// Providers with custom chunk handling (e.g., DeepSeek reasoning extraction)
/// should use the lower-level `process_openai_stream` directly.
pub(crate) fn spawn_openai_compatible_stream(
    response: reqwest::Response,
    provider_name: &'static str,
    model: String,
    reasoning_fields: &'static [&'static str],
    delta_order: crate::providers::shared::OpenAiDeltaOrder,
    include_cache_metrics: bool,
) -> LLMStream {
    use async_stream::try_stream;

    let bytes_stream = response.bytes_stream();
    let (event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel::<Result<LLMStreamEvent, LLMError>>();
    let tx = event_tx.clone();

    // The provider's HTTP client bounds both silence and the whole response from
    // `[timeouts]`, so this task needs no deadline of its own.
    let handle = tokio::spawn(async move {
        let mut aggregator = crate::providers::shared::StreamAggregator::new(model);

        let result = crate::providers::shared::process_openai_stream(bytes_stream, provider_name, |value| {
            crate::providers::shared::handle_openai_compatible_chunk(
                &value,
                &mut aggregator,
                &tx,
                reasoning_fields,
                delta_order,
                include_cache_metrics,
            );
            Ok(())
        })
        .await;

        match result {
            Ok(saw_done) => {
                if saw_done {
                    aggregator.mark_ended();
                }
                let _ = tx.send(
                    aggregator
                        .finalize_ended(provider_name)
                        .map(|response| LLMStreamEvent::Completed { response: Box::new(response) }),
                );
            }
            Err(err) => {
                let _ = tx.send(Err(err));
            }
        }
    });

    let stream = try_stream! {
        let mut receiver = event_rx;
        // Abort the stream task when the consumer drops the stream: a client
        // disconnect would otherwise leave it streaming until the HTTP
        // timeout, wasting network and memory. Aborting an already-finished
        // task is a no-op.
        let _abort_guard = vtcode_commons::TaskGuard::with_label(handle, "openai-compatible-stream");
        while let Some(event) = receiver.recv().await {
            yield event?;
        }
    };

    Box::pin(stream)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures::StreamExt;

    use super::*;

    /// The HTTP client owns the time limits, so a stream that keeps sending is
    /// never cut here, however long it runs.
    #[tokio::test(start_paused = true)]
    async fn a_stream_longer_than_five_minutes_completes() {
        let body = async_stream::stream! {
            for _ in 0..4 {
                tokio::time::sleep(Duration::from_secs(100)).await;
                yield Ok::<_, std::io::Error>("data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n");
            }
            yield Ok("data: [DONE]\n\n");
        };
        let response = reqwest::Response::from(tokio_tungstenite::tungstenite::http::Response::new(
            reqwest::Body::wrap_stream(body),
        ));
        let started = tokio::time::Instant::now();

        let events: Vec<_> = spawn_openai_compatible_stream(
            response,
            "Compat",
            "m".to_string(),
            &[],
            crate::providers::shared::OpenAiDeltaOrder::ContentFirst,
            false,
        )
        .collect()
        .await;

        assert_eq!(started.elapsed().as_secs(), 400);
        let Some(Ok(LLMStreamEvent::Completed { response })) = events.last() else {
            panic!("expected a completed response, got {:?}", events.last());
        };
        assert_eq!(response.content.as_deref(), Some("xxxx"));
    }
}
