//! Ollama streaming: SSE aggregation into `LLMStream` with a non-stream fallback.

use super::*;
use crate::provider::{LLMError, LLMRequest, LLMStream, LLMStreamEvent, ToolChoice};
use anyhow::Result;
use async_stream::try_stream;
use futures::StreamExt;
use serde_json::Value;

use super::wire::parse_stream_chunk;
use crate::providers::common::{assistant_interleaved_history_text, extract_reasoning_text_from_serialized_details};
use crate::providers::error_handling::format_network_error;

impl OllamaProvider {
    pub(super) async fn stream_inner(&self, mut request: LLMRequest) -> Result<LLMStream, LLMError> {
        self.validate_request(&request)?;
        if request.model.is_empty() {
            request.model = self.model.clone();
        }
        let resolved = self.ensure_ready(&request.model).await?;
        request.model = resolved;
        let model = request.model.clone();
        let payload = self.build_payload(&request, true)?;
        let fallback_payload = self.build_payload(&request, false)?;
        // Tool-free recovery owns a shared request allowance in the runloop.
        // Propagate transport failure so that layer admits any corrective call.
        let allow_transport_fallback = !matches!(request.tool_choice, Some(ToolChoice::None));
        let url = self.chat_url();

        let response = self
            .authorized_post(url.clone())
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .json(&payload)
            .send()
            .await
            .map_err(|e| format_network_error("Ollama", &e))?;

        if !response.status().is_success() {
            let status = response.status();
            let headers = response.headers().clone();
            let body = crate::providers::common::read_provider_error_body(response).await;
            let error_message = Self::extract_error(&body)
                .unwrap_or_else(|| format!("Ollama streaming request failed ({status}): {body}"));
            return Err(crate::providers::error_handling::provider_http_error(
                "Ollama",
                status,
                &headers,
                error_message,
            ));
        }

        let byte_stream = response.bytes_stream();
        let mut buffer: Vec<u8> = Vec::with_capacity(4096);
        let mut aggregator = crate::providers::shared::StreamAggregator::new(model.clone());
        let fallback_http_client = self.http_client.clone();
        let fallback_api_key = self.api_key.clone();
        let fallback_model = model.clone();
        let fallback_url = url.clone();
        let any_interleaved = request
            .messages
            .iter()
            .any(|msg| assistant_interleaved_history_text(msg, &request.model).is_some());
        let stream = try_stream! {
            let mut prompt_tokens: Option<u32> = None;
            let mut cached_prompt_tokens: Option<u32> = None;
            let mut completion_tokens: Option<u32> = None;
            let mut finish_reason: Option<String> = None;
            let mut completed = false;
            let mut saw_stream_chunk = false;
            // Persistent cursor: resumes past the retained tail instead of
            // rescanning from 0 after every chunk. Compaction is deferred
            // (see `drain_consumed_sse`) so appending stays amortized linear.
            let mut offset = 0usize;

            futures::pin_mut!(byte_stream);
            while let Some(chunk_result) = byte_stream.next().await {
                let chunk = match chunk_result {
                    Ok(chunk) => {
                        saw_stream_chunk = true;
                        chunk
                    }
                    Err(err) if !saw_stream_chunk && allow_transport_fallback => {
                        tracing::warn!(
                            model = %fallback_model,
                            url = %fallback_url,
                            error = %err,
                            "Ollama stream failed before first chunk; retrying once as non-stream response"
                        );
                        let fallback_response = Self::request_non_stream_response(
                            &fallback_http_client,
                            &fallback_url,
                            fallback_api_key.as_deref(),
                            &fallback_payload,
                            fallback_model.clone(),
                        ).await?;
                        yield LLMStreamEvent::Completed { response: Box::new(fallback_response) };
                        return;
                    }
                    Err(err) => Err(format_network_error("Ollama", &err))?,
                };
                buffer.extend_from_slice(&chunk);

                // Advance the offset cursor over complete lines and compact
                // the consumed prefix once per chunk, mirroring the shared
                // SSE pump. Draining per line would memmove the remaining
                // tail on every line and rescan from position 0.
                // `parse_stream_chunk` returns an owned deserialized value,
                // so no borrow of `buffer` is live across a `yield`.
                while let Some(rel_pos) = buffer[offset..].iter().position(|b| *b == b'\n') {
                    let pos = offset + rel_pos;
                    let line = std::str::from_utf8(&buffer[offset..pos])
                        .map_err(|err| LLMError::Provider {
                            message: format!("Invalid UTF-8 in Ollama stream: {err}"),
                            metadata: None,
                        })?;
                    let line = line.trim();

                    if line.is_empty() {
                        offset = pos + 1;
                        continue;
                    }

                    let parsed = parse_stream_chunk(line)?;
                    offset = pos + 1;

                    if let Some(error) = parsed.error {
                        Err(LLMError::Provider {
                            message: error,
                            metadata: None,
                        })?;
                    }

                    if let Some(message) = parsed.message {
                        if let Some(reasoning_details) = message.reasoning_details.as_deref() {
                            aggregator.set_reasoning_details(reasoning_details);
                        }

                        let has_explicit_thinking = message
                            .thinking
                            .as_ref()
                            .map(|v| !v.is_empty())
                            .unwrap_or(false);

                        if let Some(thinking) = message.thinking
                            && let Some(delta) = aggregator.handle_reasoning(&thinking) {
                                yield LLMStreamEvent::Reasoning { delta };
                            }

                        if let Some(content) = message.content {
                            for event in aggregator.handle_content(&content) {
                                match &event {
                                    LLMStreamEvent::Reasoning { .. }
                                        if has_explicit_thinking || any_interleaved =>
                                    {
                                    }
                                    _ => yield event,
                                }
                            }
                        }

                        if let Some(tool_calls) = message.tool_calls {
                            let tool_calls_json: Vec<Value> = tool_calls
                                .into_iter()
                                .map(|tc| serde_json::to_value(tc).unwrap_or(Value::Null))
                                .filter(|v| !v.is_null())
                                .collect();
                            aggregator.handle_tool_calls(&tool_calls_json);
                        }
                    }

                    if parsed.done {
                        prompt_tokens = parsed.prompt_eval_count;
                        cached_prompt_tokens = parsed.prompt_eval_cached_count;
                        completion_tokens = parsed.eval_count;
                        finish_reason = parsed.done_reason;
                        completed = true;
                    }
                }

                crate::providers::shared::drain_consumed_sse(&mut buffer, &mut offset);

                // Fail closed when the retained tail tops the shared SSE bound,
                // so a peer that never emits a newline cannot grow memory for
                // the stream lifetime. Measured on the retained tail so a
                // not-yet-compacted consumed prefix cannot trip it.
                crate::providers::shared::check_sse_tail_bound(buffer.len() - offset).map_err(|overflow| {
                    LLMError::Provider { message: format!("Ollama stream error: {overflow}"), metadata: None }
                })?;

                if completed {
                    break;
                }
            }

            if !completed {
                Err(LLMError::Provider {
                    message: "Ollama stream ended without completion signal".to_string(),
                    metadata: None,
                })?;
            }

            let mut response = aggregator.finalize();
            if let Some(pt) = prompt_tokens {
                let mut usage = response.usage.unwrap_or_default();
                usage.prompt_tokens = pt;
                usage.cached_prompt_tokens = cached_prompt_tokens;
                if let Some(ct) = completion_tokens {
                    usage.completion_tokens = ct;
                    usage.total_tokens = pt + ct;
                }
                response.usage = Some(usage);
            }
            if let Some(fr) = finish_reason {
                response.finish_reason = crate::providers::common::map_finish_reason_common(&fr);
            }
            if response.reasoning.is_none()
                && let Some(details) = response.reasoning_details.as_ref()
            {
                response.reasoning = extract_reasoning_text_from_serialized_details(details);
            }

            Self::normalize_response_reasoning(&mut response);
            yield LLMStreamEvent::Completed { response: Box::new(response) };
        };

        Ok(Box::pin(stream))
    }
}
