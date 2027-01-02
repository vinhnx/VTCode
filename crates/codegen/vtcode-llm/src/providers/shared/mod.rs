//! Shared provider wire helpers with stable facade imports.

#[cfg(test)]
mod native_resume;
mod prompt_cache;
mod responses_adapter;
mod responses_stream;
mod sse;
mod stream;
mod tag_sanitizer;
mod tool_call_indexes;
mod tool_output;
mod usage;

pub use crate::providers::ReasoningBuffer;
#[cfg(test)]
pub(crate) use native_resume::{
    TOOL_CALL_ID, completed_computer_turn_history, interrupted_computer_turn_history, leaked_native_artifacts,
};
pub(crate) use prompt_cache::{session_lineage_from_prompt_cache_key, split_dynamic_prompt_suffix};
pub(crate) use responses_adapter::reject_unbound_computer_item;
pub(crate) use responses_stream::{
    RESPONSES_COMPLETION_TOKEN_KEYS, RESPONSES_PROMPT_TOKEN_KEYS, ResponsesStreamEventPolicy, merge_responses_text,
    parse_responses_usage, response_stream_event_policy,
};
pub(crate) use responses_stream::{
    ResponsesNormalizedStreamOptions, ResponsesNormalizedStreamProcessor, create_responses_normalized_stream,
};
#[cfg(test)]
pub(crate) use sse::MAX_SSE_TAIL_BYTES;
pub(crate) use sse::{
    check_sse_tail_bound, drain_and_bound_sse_tail, drain_consumed_sse, drain_consumed_sse_string,
    extract_data_payload, find_sse_boundary_bytes, next_sse_event,
};
pub(crate) use stream::NoopStreamTelemetry;
pub use stream::OpenAiDeltaOrder;
pub(crate) use stream::StreamAssemblyError;
pub(crate) use stream::StreamTelemetry;
pub(crate) use stream::ToolCallBuilder;
pub(crate) use stream::{
    StreamAggregator, collect_tool_references_from_tool_search_output, generate_tool_call_id,
    handle_openai_compatible_chunk, parse_openai_tool_calls, process_openai_stream,
};
pub use tag_sanitizer::TagStreamSanitizer;
pub(crate) use tool_call_indexes::ToolCallIndexes;
pub(crate) use tool_output::{
    append_output_item_text, function_output_value_from_message_content, parse_compacted_output_messages,
    tool_result_content_from_message_content,
};
pub(crate) use usage::{
    parse_cache_write_tokens_from_usage, parse_cached_prompt_tokens_from_usage, usage_u32_from_keys,
};
pub use vtcode_commons::Utf8StreamDecoder;
