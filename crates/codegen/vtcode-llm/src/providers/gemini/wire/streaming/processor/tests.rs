use super::*;

#[test]
fn test_streaming_processor_creation() {
    let processor = StreamingProcessor::new();
    assert_eq!(processor.metrics().total_requests, 0);
}

#[test]
fn test_streaming_processor_with_config() {
    use std::time::Duration;

    let config = StreamingConfig {
        chunk_timeout: Duration::from_secs(10),
        first_chunk_timeout: Duration::from_secs(30),
        total_timeout: Duration::from_secs(120),
        buffer_size: 512,
    };

    let processor = StreamingProcessor::with_config(config);
    assert_eq!(processor.metrics().total_requests, 0);
}

#[test]
fn test_streaming_config_default() {
    let config = StreamingConfig::default();
    assert_eq!(config.buffer_size, 1024);
}

#[test]
fn process_candidate_rejects_inline_image_output() {
    let processor = StreamingProcessor::new();
    let candidate = StreamingCandidate {
        content: Content {
            role: "model".to_string(),
            parts: vec![
                Part::Text {
                    text: "partial text".to_string(),
                    thought_signature: None,
                },
                Part::InlineData {
                    inline_data: super::super::super::models::InlineData {
                        mime_type: "image/png".to_string(),
                        data: "image-payload-sentinel".to_string(),
                    },
                },
            ],
        },
        finish_reason: None,
        index: Some(0),
    };
    let mut chunks = Vec::new();
    let mut on_chunk = |chunk: &str| {
        chunks.push(chunk.to_string());
        Ok(())
    };

    let error = processor
        .process_candidate(&candidate, &mut on_chunk)
        .expect_err("image output must not be silently discarded");

    assert!(matches!(&error, StreamingError::ContentError { message } if message.contains("cannot surface yet")));
    assert!(!error.to_string().contains("image-payload-sentinel"));
    assert!(chunks.is_empty(), "unsupported image output should not expose partial text from the same candidate");
}

#[test]
fn test_handles_back_to_back_data_lines_without_blank_lines() {
    let mut processor = StreamingProcessor::new();
    let mut accumulated = StreamingResponse { candidates: Vec::new(), usage_metadata: None };
    let mut received_chunks: Vec<String> = Vec::new();
    let mut buffer = String::from(
        "data: {\"candidates\":[{\"index\":0,\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"Hello\"}]}}]}\n",
    );
    buffer.push_str(
        "data: {\"candidates\":[{\"index\":0,\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\" world\"}]}}]}\n",
    );

    {
        let mut on_chunk = |chunk: &str| {
            received_chunks.push(chunk.to_owned());
            Ok(())
        };
        let has_valid = processor
            .process_buffer(&mut buffer, &mut accumulated, &mut on_chunk)
            .expect("processing should succeed");
        assert!(has_valid);
    }

    assert_eq!(received_chunks, vec!["Hello", " world"]);
    assert_eq!(accumulated.candidates.len(), 1);
    let combined = match &accumulated.candidates[0].content.parts[0] {
        Part::Text { text, .. } => text.clone(),
        _ => String::new(),
    };
    assert_eq!(combined, "Hello world");
}

#[test]
fn process_buffer_fails_closed_on_boundary_less_tail() {
    use crate::providers::shared::MAX_SSE_TAIL_BYTES;

    let mut processor = StreamingProcessor::new();
    let mut accumulated = StreamingResponse { candidates: Vec::new(), usage_metadata: None };
    // No newline anywhere: the whole 16 MiB + 1 stays retained.
    let mut buffer = "x".repeat(MAX_SSE_TAIL_BYTES + 1);
    let mut on_chunk = |_: &str| Ok(());

    let error = processor
        .process_buffer(&mut buffer, &mut accumulated, &mut on_chunk)
        .expect_err("boundary-less tail past the cap must trip");
    assert!(
        matches!(error, StreamingError::StreamingError { partial_content: None, .. }),
        "overflow must not clone the tail into the error: {error:?}"
    );
    assert!(error.to_string().contains("without an event boundary"), "{error}");
}

#[test]
fn process_buffer_accepts_complete_event_past_the_cap() {
    use crate::providers::shared::MAX_SSE_TAIL_BYTES;

    // Asymmetric control: the same oversized payload with a trailing
    // newline parses and drains, so nothing is retained and the bound
    // must not trip — the check measures the tail, not the chunk.
    let mut processor = StreamingProcessor::new();
    let mut accumulated = StreamingResponse { candidates: Vec::new(), usage_metadata: None };
    let mut buffer = "x".repeat(MAX_SSE_TAIL_BYTES + 1);
    buffer.push('\n');
    let mut on_chunk = |_: &str| Ok(());
    processor
        .process_buffer(&mut buffer, &mut accumulated, &mut on_chunk)
        .expect("drained event must pass");
    assert!(buffer.is_empty());
}

mod stall_bounds {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    const EVENT: &str =
        "data: {\"candidates\":[{\"index\":0,\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"hi\"}]}}]}\n\n";
    /// Outer guard: a regression hangs the test for this long, not forever.
    const GUARD: Duration = Duration::from_secs(10);

    /// How the fake server behaves after it sends the first SSE event.
    #[derive(Clone, Copy)]
    enum AfterFirst {
        /// Finish the chunked body cleanly.
        Close,
        /// Keep the connection open and send nothing.
        Stall,
        /// Send a heartbeat comment line at this interval, forever.
        Trickle(Duration),
    }

    async fn write_chunk(socket: &mut TcpStream, payload: &str) -> std::io::Result<()> {
        socket
            .write_all(format!("{:x}\r\n{payload}\r\n", payload.len()).as_bytes())
            .await
    }

    async fn serve(after_first: AfterFirst) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = [0_u8; 4096];
            let _ = socket.read(&mut request).await;
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
            socket.write_all(head.as_bytes()).await.expect("head");
            write_chunk(&mut socket, EVENT).await.expect("first event");
            match after_first {
                AfterFirst::Close => {
                    socket.write_all(b"0\r\n\r\n").await.expect("terminator");
                }
                AfterFirst::Stall => tokio::time::sleep(GUARD * 2).await,
                AfterFirst::Trickle(every) => loop {
                    tokio::time::sleep(every).await;
                    if write_chunk(&mut socket, ": keep-alive\n\n").await.is_err() {
                        break;
                    }
                },
            }
        });
        format!("http://{addr}/stream")
    }

    async fn run(
        after_first: AfterFirst,
        chunk_timeout: Duration,
        total_timeout: Duration,
    ) -> Result<String, StreamingError> {
        let url = serve(after_first).await;
        let response = vtcode_commons::http::create_origin_bound_streaming_client()
            .get(url)
            .send()
            .await
            .expect("response headers");
        let config = StreamingConfig {
            chunk_timeout,
            first_chunk_timeout: Duration::from_secs(5),
            total_timeout,
            buffer_size: 256,
        };
        let mut processor = StreamingProcessor::with_config(config);
        let mut text = String::new();
        let result = timeout(
            GUARD,
            processor.process_stream(response, |chunk| {
                text.push_str(chunk);
                Ok(())
            }),
        )
        .await
        .expect("processor must return before the outer guard");
        result.map(|_| text)
    }

    #[tokio::test]
    async fn a_stream_that_closes_within_budget_completes() {
        let text = run(AfterFirst::Close, Duration::from_millis(500), Duration::from_secs(5))
            .await
            .expect("a finished stream succeeds");
        assert_eq!(text, "hi");
    }

    #[tokio::test]
    async fn a_stream_that_stalls_after_the_first_chunk_hits_the_chunk_timeout() {
        let error = run(AfterFirst::Stall, Duration::from_millis(200), Duration::ZERO)
            .await
            .expect_err("an idle stream must not hang");
        match error {
            StreamingError::TimeoutError { operation, duration } => {
                assert_eq!(operation, "chunk");
                assert_eq!(duration, Duration::from_millis(200));
            }
            other => panic!("expected a chunk timeout, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_trickling_stream_is_cut_off_by_the_total_timeout() {
        // Each heartbeat arrives well inside the chunk timeout, so only the
        // total budget can end this stream.
        let error =
            run(AfterFirst::Trickle(Duration::from_millis(50)), Duration::from_secs(5), Duration::from_millis(400))
                .await
                .expect_err("a never-ending stream must respect the total budget");
        match error {
            StreamingError::TimeoutError { operation, duration } => {
                assert_eq!(operation, "streaming");
                assert!(duration >= Duration::from_millis(400), "{duration:?}");
                assert!(duration < Duration::from_secs(5), "{duration:?}");
            }
            other => panic!("expected a total timeout, got {other:?}"),
        }
    }
}
