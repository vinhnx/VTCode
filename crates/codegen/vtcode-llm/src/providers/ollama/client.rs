//! High-level Ollama client for server interaction and model management.
//!
//! Adapted from [openai/codex] `codex-ollama/src/client.rs` (Apache-2.0).
//! Copyright 2025 OpenAI. See the repository `THIRD-PARTY-NOTICES` file for
//! full attribution and change notice.
//!
//! [openai/codex]: https://github.com/openai/codex
use std::io;

use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::Value as JsonValue;

use super::OLLAMA_CONNECTION_ERROR;
use super::ollama_model_name_from_fields;
use super::pull::{OllamaPullEvent, OllamaPullProgressReporter};
use super::url::base_url_to_host_root;

/// Client for interacting with a local or remote Ollama instance.
pub(crate) struct OllamaClient {
    client: reqwest::Client,
    host_root: String,
}

impl OllamaClient {
    /// Create a client from a base URL and verify the server is reachable.
    pub(crate) async fn try_from_base_url(base_url: &str) -> io::Result<Self> {
        let host_root = base_url_to_host_root(base_url);
        // Connect-only timeouts are not enough: a local server that accepts the
        // socket and then stalls (loading weights, deadlock) would hang the
        // probe forever. These are metadata GETs, so the installed request
        // budget is the right bound.
        let client = vtcode_commons::http::create_default_client();

        let instance = Self { client, host_root };
        instance.probe_server().await?;
        Ok(instance)
    }

    /// Probe whether the server is reachable.
    async fn probe_server(&self) -> io::Result<()> {
        let url = format!("{}/api/tags", self.host_root.trim_end_matches('/'));
        let resp = self.client.get(url).send().await.map_err(|err| {
            tracing::warn!("Failed to connect to Ollama server: {err:?}");
            io::Error::other(OLLAMA_CONNECTION_ERROR)
        })?;

        if resp.status().is_success() {
            Ok(())
        } else {
            tracing::warn!("Failed to probe server at {}: HTTP {}", self.host_root, resp.status());
            Err(io::Error::other(OLLAMA_CONNECTION_ERROR))
        }
    }

    /// Fetch the list of model names available on the server.
    pub(crate) async fn fetch_models(&self) -> io::Result<Vec<String>> {
        let tags_url = format!("{}/api/tags", self.host_root.trim_end_matches('/'));
        let resp = self.client.get(tags_url).send().await.map_err(io::Error::other)?;

        if !resp.status().is_success() {
            return Ok(Vec::new());
        }

        let val: JsonValue =
            vtcode_commons::http_body::read_json_limited(resp, vtcode_commons::http_body::API_BODY_LIMIT_BYTES)
                .await
                .map_err(io::Error::other)?;
        let names = val
            .get("models")
            .and_then(|m| m.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        ollama_model_name_from_fields(
                            v.get("name").and_then(|n| n.as_str()),
                            v.get("model").and_then(|n| n.as_str()),
                        )
                    })
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        Ok(names)
    }

    /// Start a model pull and return a stream of events.
    async fn pull_model_stream(&self, model: &str) -> io::Result<BoxStream<'static, OllamaPullEvent>> {
        let url = format!("{}/api/pull", self.host_root.trim_end_matches('/'));
        let resp = self
            .client
            .post(url)
            .json(&serde_json::json!({"model": model, "stream": true}))
            .send()
            .await
            .map_err(io::Error::other)?;

        if !resp.status().is_success() {
            return Err(io::Error::other(format!("failed to start pull: HTTP {}", resp.status())));
        }

        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        // Persistent cursor over complete lines, mirroring the shared SSE
        // pump: resumes past the retained tail instead of rescanning from
        // 0 after every chunk, and defers compaction so appending stays
        // amortized linear.
        let mut offset = 0usize;

        let s = async_stream::stream! {
            while let Some(chunk) = stream.next().await {
                match chunk {
                    Ok(bytes) => {
                        if let Ok(text) = std::str::from_utf8(&bytes) {
                            buf.push_str(text);
                            // Offset cursor over complete lines, compacted once
                            // per chunk after the loop (shared SSE pump pattern).
                            // The parsed `Value` is owned, so no borrow of `buf`
                            // is live across a `yield`.
                            while let Some(rel_pos) = buf[offset..].find('\n') {
                                let pos = offset + rel_pos;
                                let text = buf[offset..pos].trim();
                                offset = pos + 1;
                                if text.is_empty() { continue; }
                                if let Ok(value) = serde_json::from_str::<JsonValue>(text) {
                                    for ev in super::parser::pull_events_from_value(&value) {
                                        yield ev;
                                    }
                                    if let Some(err_msg) = value.get("error").and_then(|e| e.as_str()) {
                                        yield OllamaPullEvent::Error(err_msg.to_string());
                                        return;
                                    }
                                }
                            }
                            crate::providers::shared::drain_consumed_sse_string(&mut buf, &mut offset);
                            // Fail closed when the retained tail tops the shared
                            // SSE bound, so a peer that never emits a newline
                            // cannot grow memory for the pull lifetime. The pull
                            // stream carries no `Result`, so overflow surfaces
                            // as an error event like a server-side failure.
                            // Measured on the retained tail so a
                            // not-yet-compacted consumed prefix cannot trip it.
                            if let Err(overflow) =
                                crate::providers::shared::check_sse_tail_bound(buf.len() - offset)
                            {
                                yield OllamaPullEvent::Error(format!(
                                    "Ollama pull stream error: {overflow}"
                                ));
                                return;
                            }
                        }
                    }
                    Err(_) => {
                        // Connection error: end the stream.
                        return;
                    }
                }
            }
        };

        Ok(Box::pin(s))
    }

    /// High-level helper to pull a model and drive a progress reporter.
    /// Adapted from OpenAI Codex's codex-ollama/src/client.rs
    pub(crate) async fn pull_with_reporter(
        &self,
        model: &str,
        reporter: &mut (dyn OllamaPullProgressReporter + Send),
    ) -> io::Result<()> {
        reporter.on_event(&OllamaPullEvent::Status(format!("Pulling model {model}...")))?;
        let mut stream = self.pull_model_stream(model).await?;

        while let Some(event) = stream.next().await {
            reporter.on_event(&event)?;
            match event {
                OllamaPullEvent::Success => {
                    return Ok(());
                }
                OllamaPullEvent::Error(err) => {
                    // Empirically, ollama returns a 200 OK response even when
                    // the output stream includes an error message. Verify with:
                    //
                    // `curl -i http://localhost:11434/api/pull -d '{ "model": "foobarbaz" }'`
                    //
                    // When we see an error in the stream, we return it to the
                    // caller as an I/O error.
                    return Err(io::Error::other(err));
                }
                _ => {}
            }
        }

        // Stream ended without explicit success or error.
        Err(io::Error::other("Pull stream ended unexpectedly"))
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn pull_stream_fails_closed_on_boundary_less_tail() {
        use futures::StreamExt;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, ResponseTemplate};

        use super::OllamaClient;
        use crate::providers::ollama::pull::OllamaPullEvent;
        use crate::providers::shared::MAX_SSE_TAIL_BYTES;
        use crate::providers::test_support::start_mock_server_or_skip;

        let Some(server) = start_mock_server_or_skip().await else {
            return;
        };
        Mock::given(method("GET"))
            .and(path("/api/tags"))
            .respond_with(ResponseTemplate::new(200).set_body_string("{\"models\":[]}"))
            .expect(1)
            .mount(&server)
            .await;

        // No newline anywhere: the whole body stays retained past the cap.
        let body = "x".repeat(MAX_SSE_TAIL_BYTES + 1);
        Mock::given(method("POST"))
            .and(path("/api/pull"))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .expect(1)
            .mount(&server)
            .await;

        let client = OllamaClient::try_from_base_url(&server.uri())
            .await
            .expect("client should probe");
        let mut stream = client.pull_model_stream("test-model").await.expect("pull should start");

        // The pull stream carries no `Result`: overflow must surface as an
        // error event like a server-side failure.
        let mut saw_overflow = false;
        while let Some(event) = stream.next().await {
            if let OllamaPullEvent::Error(message) = event {
                assert!(message.contains("without an event boundary"), "{message}");
                saw_overflow = true;
            }
        }
        assert!(saw_overflow, "boundary-less tail past the cap must trip");
    }
}
