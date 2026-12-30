//! Streaming decoders for OpenAI Chat Completions and Responses APIs.
//!
//! Retained custom decoder boundary: Rig's SSE parser does not currently prove
//! parity for VTCode's legacy `LLMStreamEvent` shape, fallback from empty final
//! Responses output to streamed deltas, cached prompt usage overlay, and
//! provider-specific error mapping. Protected by this module's
//! `stream_decoder` tests and provider mock streaming tests. Remove only once a
//! Rig stream adapter preserves the same final `LLMResponse` and runtime event
//! behaviour.

use crate::error_display;
use crate::provider;
use crate::providers::openai::prompt_cache_usage::log_cache_write_lifetime_breakdown;
use crate::providers::shared::StreamTelemetry;
use crate::providers::shared::parse_cache_write_tokens_from_usage;
use crate::providers::shared::parse_cached_prompt_tokens_from_usage;
use crate::providers::shared::{
    ResponsesStreamEventPolicy, StreamAssemblyError, ToolCallIndexes, extract_data_payload,
    response_stream_event_policy,
};
use async_stream::try_stream;
use futures::StreamExt;
use hashbrown::{HashMap, HashSet};
use serde_json::{Value, json};
use vtcode_commons::model_family::find_family_for_model;

use super::responses_api::parse_responses_completion;
use super::streaming::OpenAIStreamTelemetry;

fn strip_reasoning_for_model(model: &str, mut response: provider::LLMResponse) -> provider::LLMResponse {
    crate::providers::common::suppress_unsupported_reasoning_output(model, &mut response);
    response
}

fn streamed_response_is_usable(response: &provider::LLMResponse) -> bool {
    response.content.as_deref().is_some_and(|content| !content.is_empty())
        || response.tool_calls.as_ref().is_some_and(|tool_calls| !tool_calls.is_empty())
        || response.reasoning.as_deref().is_some_and(|reasoning| !reasoning.is_empty())
        || response.reasoning_details.as_ref().is_some_and(|details| !details.is_empty())
}

fn final_response_output_is_empty(final_response: &Value) -> bool {
    final_response
        .get("output")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
}

fn merge_final_response_metadata(
    response: &mut provider::LLMResponse,
    final_response: &Value,
    include_cached_prompt_metrics: bool,
) {
    if let Some(usage_value) = final_response.get("usage") {
        let cached_prompt_tokens = parse_cached_prompt_tokens_from_usage(usage_value, include_cached_prompt_metrics);
        let cache_creation_tokens = parse_cache_write_tokens_from_usage(usage_value, include_cached_prompt_metrics);
        log_cache_write_lifetime_breakdown(usage_value, include_cached_prompt_metrics);

        response.usage = Some(provider::Usage {
            prompt_tokens: usage_value
                .get("input_tokens")
                .or_else(|| usage_value.get("prompt_tokens"))
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
            completion_tokens: usage_value
                .get("output_tokens")
                .or_else(|| usage_value.get("completion_tokens"))
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
            total_tokens: usage_value
                .get("total_tokens")
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or(0),
            cached_prompt_tokens,
            cache_creation_tokens,
            cache_read_tokens: None,
            iterations: None,
        });
    }

    if let Some(request_id) = final_response
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| final_response.get("request_id").and_then(Value::as_str))
    {
        response.request_id = Some(request_id.to_string());
    }
}

#[derive(Default)]
struct ResponsesToolCallState {
    item_id_to_call_id: HashMap<String, String>,
    tool_call_indexes: ToolCallIndexes,
    fabricated_ids: HashMap<usize, String>,
    fabricated_fallback_id: Option<String>,
}

impl ResponsesToolCallState {
    fn capture_metadata(
        &mut self,
        aggregator: &mut crate::providers::shared::StreamAggregator,
        item: &Value,
        output_index: Option<usize>,
    ) -> Result<(), provider::LLMError> {
        if item.get("type").and_then(Value::as_str) != Some("function_call") {
            return Ok(());
        }

        let item_id = item.get("id").and_then(Value::as_str).filter(|value| !value.is_empty());
        let provider_call_id = item.get("call_id").and_then(Value::as_str).filter(|value| !value.is_empty());
        let Some(call_id) = provider_call_id.or(item_id) else {
            return Ok(());
        };
        let Some(name) = item.get("name").and_then(Value::as_str).or_else(|| {
            item.get("function")
                .and_then(|function| function.get("name"))
                .and_then(Value::as_str)
        }) else {
            return Ok(());
        };

        self.capture_item_call_id_mapping(item_id, provider_call_id);

        let output_index = output_index.or_else(|| item_id.and_then(|item_id| self.tool_call_indexes.get(item_id)));
        let index = self.tool_call_indexes.resolve(call_id, output_index, "OpenAI")?;
        aggregator.handle_tool_calls(&[json!({
            "index": index,
            "id": call_id,
            "function": {
                "name": name,
            }
        })]);
        Ok(())
    }

    fn handle_arguments_delta(
        &mut self,
        aggregator: &mut crate::providers::shared::StreamAggregator,
        payload: &Value,
    ) -> Result<(), provider::LLMError> {
        let delta = payload
            .get("delta")
            .and_then(Value::as_str)
            .ok_or_else(|| StreamAssemblyError::MissingField("delta").into_llm_error("OpenAI"))?;
        let item_id = payload.get("item_id").and_then(Value::as_str);
        let payload_call_id = payload.get("call_id").and_then(Value::as_str);
        self.capture_item_call_id_mapping(item_id, payload_call_id);
        let output_index = payload.get("output_index").and_then(Value::as_u64).map(|value| value as usize);
        let call_id = match self.resolve_provider_call_id(item_id, payload_call_id) {
            Some(call_id) => call_id,
            None => self.fabricated_call_id(output_index),
        };
        let index = self.tool_call_indexes.resolve(&call_id, output_index, "OpenAI")?;

        if !delta.is_empty() {
            aggregator.handle_tool_calls(&[json!({
                "index": index,
                "id": call_id,
                "function": {
                    "arguments": delta,
                }
            })]);
        }

        Ok(())
    }

    fn capture_item_call_id_mapping(&mut self, item_id: Option<&str>, call_id: Option<&str>) {
        let Some(item_id) = item_id.filter(|value| !value.is_empty()) else {
            return;
        };
        let Some(call_id) = call_id.filter(|value| !value.is_empty()) else {
            return;
        };
        self.item_id_to_call_id.insert(item_id.to_string(), call_id.to_string());
    }

    fn resolve_provider_call_id(&self, item_id: Option<&str>, call_id: Option<&str>) -> Option<String> {
        call_id
            .filter(|value| !value.is_empty())
            .or_else(|| item_id.and_then(|value| self.item_id_to_call_id.get(value).map(String::as_str)))
            .or_else(|| item_id.filter(|value| !value.is_empty()))
            .map(ToOwned::to_owned)
    }

    /// Fabricate an id once per logical call and reuse it across deltas.
    /// Recomputing a fallback per delta fragments one id-less call into
    /// several builders, and index-based ids collide across responses.
    fn fabricated_call_id(&mut self, output_index: Option<usize>) -> String {
        match output_index {
            Some(index) => self
                .fabricated_ids
                .entry(index)
                .or_insert_with(crate::providers::shared::generate_tool_call_id)
                .clone(),
            None => self
                .fabricated_fallback_id
                .get_or_insert_with(crate::providers::shared::generate_tool_call_id)
                .clone(),
        }
    }
}

enum ChatStreamEvent {
    TextDelta {
        delta: String,
    },
    ReasoningDelta {
        delta: String,
        source: provider::ReasoningSource,
    },
    ReasoningStage {
        stage: String,
    },
    ToolCallStart {
        call_id: String,
        name: Option<String>,
    },
    ToolCallDelta {
        call_id: String,
        delta: String,
    },
    Completed {
        response: Box<provider::LLMResponse>,
    },
}

#[derive(Default)]
struct ChatToolCallState {
    call_ids_by_index: HashMap<usize, String>,
    started_call_ids: HashSet<String>,
}

impl ChatToolCallState {
    fn handle_deltas(
        &mut self,
        aggregator: &mut crate::providers::shared::StreamAggregator,
        tool_deltas: &[Value],
    ) -> Vec<ChatStreamEvent> {
        let mut events = Vec::new();

        for (position, tool_delta) in tool_deltas.iter().enumerate() {
            let Some(tool_delta_object) = tool_delta.as_object() else {
                continue;
            };
            let index = tool_delta_object
                .get("index")
                .and_then(Value::as_u64)
                .map(|value| value as usize)
                .unwrap_or(position);
            let provider_call_id = tool_delta_object
                .get("id")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty());
            let call_id = if let Some(call_id) = self.call_ids_by_index.get(&index) {
                call_id.clone()
            } else {
                let call_id = provider_call_id
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(crate::providers::shared::generate_tool_call_id);
                self.call_ids_by_index.insert(index, call_id.clone());
                call_id
            };

            // Keep the aggregator's final id aligned with the id emitted in
            // normalized lifecycle events, including id-less provider chunks.
            let mut patched_tool_delta = tool_delta.clone();
            if let Some(object) = patched_tool_delta.as_object_mut() {
                object.insert("index".to_string(), Value::from(index as u64));
                object.insert("id".to_string(), Value::String(call_id.clone()));
            }
            aggregator.handle_tool_calls(std::slice::from_ref(&patched_tool_delta));

            let name = tool_delta_object
                .get("function")
                .and_then(Value::as_object)
                .and_then(|function| function.get("name"))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned);
            if self.started_call_ids.insert(call_id.clone()) {
                events.push(ChatStreamEvent::ToolCallStart { call_id: call_id.clone(), name });
            }

            if let Some(arguments) = tool_delta_object
                .get("function")
                .and_then(Value::as_object)
                .and_then(|function| function.get("arguments"))
                .and_then(tool_argument_delta)
            {
                events.push(ChatStreamEvent::ToolCallDelta { call_id, delta: arguments });
            }
        }

        events
    }
}

fn tool_argument_delta(value: &Value) -> Option<String> {
    match value {
        Value::String(value) if !value.is_empty() => Some(value.clone()),
        Value::Array(_) | Value::Object(_) => Some(value.to_string()),
        _ => None,
    }
}

fn create_chat_event_stream(
    response: reqwest::Response,
    model: String,
) -> impl futures::Stream<Item = Result<ChatStreamEvent, provider::LLMError>> + Send {
    let stream = try_stream! {
        let mut body_stream = response.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        let mut offset = 0usize;
        let mut aggregator = crate::providers::shared::StreamAggregator::new(model.clone());
        let mut tool_call_state = ChatToolCallState::default();
        let telemetry = OpenAIStreamTelemetry;

        while let Some(chunk_result) = body_stream.next().await {
            let chunk = chunk_result.map_err(|err| {
                let formatted_error = error_display::format_llm_error(
                    "OpenAI",
                    &format!("Streaming error: {err}"),
                );
                provider::LLMError::Network { message: formatted_error, metadata: None }
            })?;

            buf.extend_from_slice(&chunk);

            while let Some(event) =
                crate::providers::shared::next_sse_event(&buf, &mut offset).expect("valid utf-8 stream data")
            {

                if let Some(data_payload) = extract_data_payload(event) {
                    let trimmed_payload = data_payload.trim();
                    if trimmed_payload == "[DONE]" {
                        aggregator.mark_ended();
                        continue;
                    }
                    if trimmed_payload.is_empty() {
                        continue;
                    }

                    let mut payload: Value = serde_json::from_str(trimmed_payload).map_err(|err| {
                        StreamAssemblyError::InvalidPayload(err.to_string())
                            .into_llm_error("OpenAI")
                    })?;

                    if let Some(usage_val) = payload.get_mut("usage") {
                        let cached_prompt_tokens = parse_cached_prompt_tokens_from_usage(usage_val, true);
                        let cache_creation_tokens = parse_cache_write_tokens_from_usage(usage_val, true);
                        log_cache_write_lifetime_breakdown(usage_val, true);
                        if let Ok(mut usage) = serde_json::from_value::<provider::Usage>(std::mem::take(usage_val)) {
                            usage.cached_prompt_tokens = cached_prompt_tokens.or(usage.cached_prompt_tokens);
                            usage.cache_creation_tokens = cache_creation_tokens.or(usage.cache_creation_tokens);
                            aggregator.set_usage(usage);
                        }
                    }

                    if let Some(choices) = payload.get("choices").and_then(|v| v.as_array())
                        && let Some(choice) = choices.first() {
                            if let Some(delta) = choice.get("delta") {
                                if let Some(content) = delta.get("content").and_then(|v| v.as_str()) {
                                    telemetry.on_content_delta(content);
                                    for event in aggregator.handle_content(content) {
                                        match event {
                                            provider::LLMStreamEvent::Token { delta } => {
                                                yield ChatStreamEvent::TextDelta { delta };
                                            }
                                            provider::LLMStreamEvent::Reasoning { delta } => {
                                                yield ChatStreamEvent::ReasoningDelta {
                                                    delta,
                                                    source: provider::ReasoningSource::Unknown,
                                                };
                                            }
                                            provider::LLMStreamEvent::ReasoningStage { stage } => {
                                                yield ChatStreamEvent::ReasoningStage { stage };
                                            }
                                            provider::LLMStreamEvent::ReasoningSignature { .. }
                                            | provider::LLMStreamEvent::Completed { .. } => {}
                                        }
                                    }
                                }

                                if let Some(reasoning) = delta.get("reasoning_content").and_then(|v| v.as_str())
                                    && let Some(delta) = aggregator.handle_reasoning(reasoning) {
                                        telemetry.on_reasoning_delta(&delta);
                                        yield ChatStreamEvent::ReasoningDelta {
                                            delta,
                                            source: provider::ReasoningSource::Unknown,
                                        };
                                    }

                                if let Some(tool_deltas) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                                    for event in tool_call_state.handle_deltas(&mut aggregator, tool_deltas) {
                                        yield event;
                                    }
                                    telemetry.on_tool_call_delta();
                                }
                            }

                            if let Some(reason) = choice.get("finish_reason").and_then(|v| v.as_str()) {
                                aggregator.set_finish_reason(match reason {
                                    "stop" => provider::FinishReason::Stop,
                                    "length" => provider::FinishReason::Length,
                                    "tool_calls" => provider::FinishReason::ToolCalls,
                                    "content_filter" => provider::FinishReason::ContentFilter,
                                    "refusal" => provider::FinishReason::Refusal,
                                    _ => provider::FinishReason::Stop,
                                });
                            }
                        }
                }
            }

            // Drain the consumed prefix, then fail closed when the retained
            // tail tops the bound: a peer that never emits an event boundary
            // must not grow memory without limit.
            crate::providers::shared::drain_and_bound_sse_tail(&mut buf, &mut offset).map_err(|overflow| {
                provider::LLMError::Provider {
                    message: error_display::format_parse_error("OpenAI", &overflow),
                    metadata: None,
                }
            })?;
        }

        let response = aggregator.finalize_ended("OpenAI")?;
        let response = strip_reasoning_for_model(&model, response);
        yield ChatStreamEvent::Completed { response: Box::new(response) };
    };

    stream
}

fn chat_event_to_legacy(event: ChatStreamEvent) -> Option<provider::LLMStreamEvent> {
    match event {
        ChatStreamEvent::TextDelta { delta } => Some(provider::LLMStreamEvent::Token { delta }),
        ChatStreamEvent::ReasoningDelta { delta, .. } => Some(provider::LLMStreamEvent::Reasoning { delta }),
        ChatStreamEvent::ReasoningStage { stage } => Some(provider::LLMStreamEvent::ReasoningStage { stage }),
        ChatStreamEvent::ToolCallStart { .. } | ChatStreamEvent::ToolCallDelta { .. } => None,
        ChatStreamEvent::Completed { response } => Some(provider::LLMStreamEvent::Completed { response }),
    }
}

fn chat_event_to_normalized(event: ChatStreamEvent) -> Vec<provider::NormalizedStreamEvent> {
    match event {
        ChatStreamEvent::TextDelta { delta } => vec![provider::NormalizedStreamEvent::TextDelta { delta }],
        ChatStreamEvent::ReasoningDelta { delta, source } => {
            vec![provider::NormalizedStreamEvent::ReasoningDelta { delta, source }]
        }
        ChatStreamEvent::ReasoningStage { stage } => vec![provider::NormalizedStreamEvent::ReasoningStage { stage }],
        ChatStreamEvent::ToolCallStart { call_id, name } => {
            vec![provider::NormalizedStreamEvent::ToolCallStart { call_id, name }]
        }
        ChatStreamEvent::ToolCallDelta { call_id, delta } => {
            vec![provider::NormalizedStreamEvent::ToolCallDelta { call_id, delta }]
        }
        ChatStreamEvent::Completed { response } => {
            let mut events = Vec::new();
            if let Some(usage) = response.usage.clone() {
                events.push(provider::NormalizedStreamEvent::Usage { usage });
            }
            events.push(provider::NormalizedStreamEvent::Done { response });
            events
        }
    }
}

pub(crate) fn create_chat_stream(response: reqwest::Response, model: String) -> provider::LLMStream {
    let mut decoded = Box::pin(create_chat_event_stream(response, model));
    let stream = try_stream! {
        while let Some(event) = decoded.next().await {
            if let Some(event) = chat_event_to_legacy(event?) {
                yield event;
            }
        }
    };

    Box::pin(stream)
}

pub(crate) fn create_chat_normalized_stream(
    response: reqwest::Response,
    model: String,
) -> provider::LLMNormalizedStream {
    let mut decoded = Box::pin(create_chat_event_stream(response, model));
    let stream = try_stream! {
        while let Some(event) = decoded.next().await {
            for normalized in chat_event_to_normalized(event?) {
                yield normalized;
            }
        }
    };

    Box::pin(stream)
}

pub(crate) fn create_responses_stream(
    response: reqwest::Response,
    model: String,
    include_metrics: bool,
    prefer_completed_text: bool,
) -> provider::LLMStream {
    let stream = try_stream! {
        let mut body_stream = response.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        let mut offset = 0usize;
        let mut aggregator = crate::providers::shared::StreamAggregator::new(model.clone());
        let retain_reasoning_summaries = find_family_for_model(&model).supports_reasoning_summaries;
        let mut final_response: Option<Value> = None;
        let mut done = false;
        let mut tool_call_state = ResponsesToolCallState::default();
        #[cfg(debug_assertions)]
        let mut streamed_events_counter: usize = 0;
        let telemetry = OpenAIStreamTelemetry;

        while let Some(chunk_result) = body_stream.next().await {
            let chunk = chunk_result.map_err(|err| {
                let formatted_error = error_display::format_llm_error(
                    "OpenAI",
                    &format!("Streaming error: {err}"),
                );
                provider::LLMError::Network { message: formatted_error, metadata: None }
            })?;

            buf.extend_from_slice(&chunk);

            while let Some(event) =
                crate::providers::shared::next_sse_event(&buf, &mut offset)
                    .map_err(|err| StreamAssemblyError::InvalidPayload(err.to_string()).into_llm_error("OpenAI"))?
            {
                #[cfg(debug_assertions)]
                {
                    streamed_events_counter = streamed_events_counter.saturating_add(1);
                }

                if let Some(data_payload) = extract_data_payload(event) {
                    let trimmed_payload = data_payload.trim();
                    if trimmed_payload.is_empty() {
                        continue;
                    }

                    if trimmed_payload == "[DONE]" {
                        done = true;
                        break;
                    }

                    let payload: Value = serde_json::from_str(trimmed_payload).map_err(|err| {
                        StreamAssemblyError::InvalidPayload(err.to_string())
                            .into_llm_error("OpenAI")
                    })?;

                    let event_policy = response_stream_event_policy(&payload)
                        .map_err(|message| {
                            StreamAssemblyError::InvalidPayload(message.to_string())
                                .into_llm_error("OpenAI")
                        })?;
                    let event_type = payload
                        .get("type")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            StreamAssemblyError::MissingField("type").into_llm_error("OpenAI")
                        })?;

                    match event_policy {
                        ResponsesStreamEventPolicy::DocumentedStatusMarkerNoop
                        | ResponsesStreamEventPolicy::DocumentedValueBearingRigGap => {
                            // Legacy `LLMStreamEvent` has no representation for
                            // provider-hosted code, provider-side MCP, partial
                            // images, streamed custom-tool input, or annotation
                            // metadata. Complete custom-tool input remains
                            // preserved by final `response.completed` replay.
                        }
                        ResponsesStreamEventPolicy::Unsupported => {
                            // Unknown event types are skipped, not fatal:
                            // providers add stream events (e.g.
                            // `response.metadata`) without client
                            // coordination. See the adapter policy for the
                            // full rationale.
                            tracing::warn!(
                                event_type,
                                "Skipping unsupported Responses stream event type"
                            );
                        }
                        ResponsesStreamEventPolicy::MeaningfulConversion => match event_type {
                            "response.output_text.delta" => {
                                let delta = payload
                                    .get("delta")
                                    .and_then(|value| value.as_str())
                                    .ok_or_else(|| {
                                        StreamAssemblyError::MissingField("delta")
                                            .into_llm_error("OpenAI")
                                    })?;
                                telemetry.on_content_delta(delta);

                                for event in aggregator.handle_content(delta) {
                                    yield event;
                                }
                            }
                            "response.refusal.delta" => {
                                let delta = payload
                                    .get("delta")
                                    .and_then(|value| value.as_str())
                                    .ok_or_else(|| {
                                        StreamAssemblyError::MissingField("delta")
                                            .into_llm_error("OpenAI")
                                    })?;
                                telemetry.on_content_delta(delta);
                                aggregator.content.push_str(delta);
                            }
                            "response.reasoning_text.delta" | "response.reasoning_summary_text.delta" => {
                                let delta = payload
                                    .get("delta")
                                    .and_then(|value| value.as_str())
                                    .ok_or_else(|| {
                                        StreamAssemblyError::MissingField("delta")
                                            .into_llm_error("OpenAI")
                                    })?;
                                if retain_reasoning_summaries
                                    && let Some(delta) = aggregator.handle_reasoning(delta) {
                                    telemetry.on_reasoning_delta(&delta);
                                    yield provider::LLMStreamEvent::Reasoning { delta };
                                }
                            }
                            "response.reasoning_content.delta" => {
                                let delta = payload
                                    .get("delta")
                                    .and_then(|value| value.as_str())
                                    .ok_or_else(|| {
                                        StreamAssemblyError::MissingField("delta")
                                            .into_llm_error("OpenAI")
                                    })?;
                                if retain_reasoning_summaries
                                    && let Some(delta) = aggregator.handle_reasoning(delta) {
                                    telemetry.on_reasoning_delta(&delta);
                                    yield provider::LLMStreamEvent::Reasoning { delta };
                                }
                            }
                            "response.reasoning_text.done" => {
                                let text = optional_string_field(&payload, "text")?;
                                let delta = optional_string_field(&payload, "delta")?;
                                if retain_reasoning_summaries
                                    && let Some(text) = text.or(delta)
                                    && let Some(delta) = aggregator.handle_reasoning(&text) {
                                    telemetry.on_reasoning_delta(&delta);
                                    yield provider::LLMStreamEvent::Reasoning { delta };
                                }
                            }
                            "response.output_item.added" | "response.output_item.done" => {
                                if let Some(item) = payload.get("item") {
                                    crate::providers::shared::reject_unbound_computer_item(item)?;
                                    tool_call_state.capture_metadata(
                                        &mut aggregator,
                                        item,
                                        payload
                                            .get("output_index")
                                            .and_then(Value::as_u64)
                                            .map(|value| value as usize),
                                    )?;
                                }
                            }
                            "response.function_call_arguments.delta" => {
                                tool_call_state.handle_arguments_delta(&mut aggregator, &payload)?;
                                telemetry.on_tool_call_delta();
                            }
                            "response.completed" => {
                                if let Some(response_value) = payload.get("response") {
                                    final_response = Some(response_value.clone());
                                }
                                done = true;
                            }
                            "response.failed" | "response.incomplete" => {
                                let error_message = if let Some(message) =
                                    super::responses_api::persistent_deadline_exceeded_message(&payload)
                                {
                                    message
                                } else if let Some(err) = payload.get("response")
                                    .and_then(|r| r.get("error"))
                                {
                                    err.get("message")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("Unknown error")
                                        .to_string()
                                } else {
                                    "Unknown error from Responses API".to_string()
                                };
                                let formatted_error = error_display::format_llm_error("OpenAI", &error_message);
                                Err(provider::LLMError::Provider {
                                    message: formatted_error,
                                    metadata: None,
                                })?;
                            }
                            "error" => {
                                let error_message = payload
                                    .get("error")
                                    .and_then(|error| error.get("message"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("Unknown error from Responses API");
                                let formatted_error = error_display::format_llm_error("OpenAI", error_message);
                                Err(provider::LLMError::Provider {
                                    message: formatted_error,
                                    metadata: None,
                                })?;
                            }
                            _ => {
                                Err(StreamAssemblyError::InvalidPayload(format!(
                                    "unhandled Responses stream event type `{event_type}`"
                                ))
                                .into_llm_error("OpenAI"))?;
                            }
                        },
                    }
                }

                if done {
                    break;
                }
            }

            // Drain the consumed prefix, then fail closed when the retained
            // tail tops the bound: a peer that never emits an event boundary
            // must not grow memory without limit.
            crate::providers::shared::drain_and_bound_sse_tail(&mut buf, &mut offset).map_err(|overflow| {
                provider::LLMError::Provider {
                    message: error_display::format_parse_error("OpenAI", &overflow),
                    metadata: None,
                }
            })?;

            if done {
                break;
            }
        }

        let response_value = match final_response {
            Some(value) => value,
            None => {
                let formatted_error = error_display::format_llm_error(
                    "OpenAI",
                    "Stream ended without a completion event",
                );
                Err(provider::LLMError::Provider { message: formatted_error, metadata: None })?
            }
        };

        let final_aggregator_response = aggregator.finalize();
        let response = match parse_responses_completion(response_value.clone(), model.clone(), include_metrics) {
            Ok(mut response) => {
                crate::providers::shared::merge_responses_text(
                    &mut response.content,
                    final_aggregator_response.content,
                    prefer_completed_text,
                );
                if response.reasoning.is_none() {
                    response.reasoning = final_aggregator_response.reasoning;
                }
                if response.tool_calls.is_none() {
                    response.tool_calls = final_aggregator_response.tool_calls;
                }
                response
            }
            Err(_)
                if final_response_output_is_empty(&response_value)
                    && streamed_response_is_usable(&final_aggregator_response) =>
            {
                let mut response = final_aggregator_response;
                merge_final_response_metadata(&mut response, &response_value, include_metrics);
                response
            }
            Err(err) => Err(err)?,
        };

        let response = strip_reasoning_for_model(&model, response);
        yield provider::LLMStreamEvent::Completed { response: Box::new(response) };
    };

    Box::pin(stream)
}

fn optional_string_field(payload: &Value, field: &'static str) -> Result<Option<String>, provider::LLMError> {
    match payload.get(field) {
        Some(value) => value.as_str().map(|value| Some(value.to_string())).ok_or_else(|| {
            StreamAssemblyError::InvalidPayload(format!("field `{field}` in stream payload must be a string"))
                .into_llm_error("OpenAI")
        }),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests;
