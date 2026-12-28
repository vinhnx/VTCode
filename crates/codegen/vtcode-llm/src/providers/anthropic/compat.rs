use crate::error_display;
use crate::provider::{
    AnthropicOptionalStringOverride, AnthropicOptionalU32Override, AnthropicRequestOverrides,
    AnthropicThinkingDisplayOverride, AnthropicThinkingModeOverride, ContentPart, LLMError, LLMRequest, Message,
    MessageContent, MessageRole, ParallelToolConfig, ToolCall, ToolChoice, ToolDefinition,
};
#[cfg(feature = "anthropic-api")]
use crate::provider::{FinishReason, LLMResponse};
use crate::providers::anthropic_types::{
    AnthropicOutputConfig, AnthropicOutputFormat, ThinkingConfig, ThinkingDisplay,
};
#[cfg(feature = "anthropic-api")]
use crate::providers::common::normalize_reasoning_detail_object;
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};
use std::sync::Arc;

/// Anthropic Messages API request.
#[derive(Debug, Deserialize, Clone)]
pub struct AnthropicMessagesRequest {
    pub(crate) model: String,
    pub(crate) max_tokens: u32,
    pub(crate) messages: Vec<AnthropicMessage>,
    #[serde(default)]
    pub(crate) system: Option<AnthropicSystemPrompt>,
    #[serde(default)]
    pub(crate) stream: bool,
    #[serde(default)]
    pub(crate) stop_sequences: Option<Vec<String>>,
    // Sampling parameters (`temperature`, `top_p`, `top_k`) were removed by API
    // version `2026-10-21`. A local gateway may still send them; serde ignores
    // them as unknown fields so they never reach the upstream request.
    #[serde(default)]
    pub(crate) tools: Option<Vec<AnthropicTool>>,
    #[serde(default)]
    pub(crate) tool_choice: Option<Value>,
    #[serde(default)]
    pub(crate) thinking: Option<ThinkingConfig>,
    #[serde(default)]
    pub(crate) betas: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) context_management: Option<Value>,
    #[serde(default)]
    pub(crate) output_config: Option<AnthropicOutputConfig>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AnthropicMessage {
    pub(crate) role: String,
    pub(crate) content: AnthropicContent,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub enum AnthropicContent {
    Text(String),
    Blocks(Vec<AnthropicContentBlock>),
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(tag = "type")]
pub enum AnthropicContentBlock {
    #[serde(rename = "text")]
    Text {
        text: String,
        #[serde(default)]
        citations: Option<Value>,
        #[serde(default)]
        cache_control: Option<Value>,
    },
    #[serde(rename = "image")]
    Image { source: AnthropicImageSource },
    #[serde(rename = "tool_use")]
    ToolUse { id: String, name: String, input: Value },
    /// Anthropic only accepts `document` blocks in `user` messages under API
    /// version `2026-10-21`; an assistant block is a 400. The block is
    /// rejected during conversion rather than dropped, so a caller cannot
    /// silently lose an attachment.
    #[serde(rename = "document")]
    Document { source: Value },
    #[serde(rename = "tool_result")]
    ToolResult {
        tool_use_id: String,
        content: AnthropicContent,
        is_error: Option<bool>,
    },
    #[serde(rename = "thinking")]
    Thinking {
        thinking: String,
        #[serde(default)]
        signature: Option<String>,
    },
    #[serde(rename = "redacted_thinking")]
    RedactedThinking { data: String },
    #[serde(rename = "server_tool_use")]
    ServerToolUse { id: String, name: String, input: Value },
    #[serde(rename = "container_upload")]
    ContainerUpload { file_id: String },
    #[serde(rename = "code_execution_tool_result")]
    CodeExecutionToolResult { tool_use_id: String, content: Value },
    #[serde(rename = "bash_code_execution_tool_result")]
    BashCodeExecutionToolResult { tool_use_id: String, content: Value },
    #[serde(rename = "text_editor_code_execution_tool_result")]
    TextEditorCodeExecutionToolResult { tool_use_id: String, content: Value },
    #[serde(rename = "web_search_tool_result")]
    WebSearchToolResult { tool_use_id: String, content: Value },
    #[serde(rename = "advisor_tool_result")]
    AdvisorToolResult { tool_use_id: String, content: Value },
    /// Catch-all for unknown content block types added by the Anthropic API.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AnthropicImageSource {
    r#type: String,
    media_type: String,
    data: String,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub enum AnthropicSystemPrompt {
    Text(String),
    Blocks(Vec<AnthropicContentBlock>),
}

#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum AnthropicTool {
    Advisor {
        #[serde(rename = "type")]
        tool_type: String,
        name: String,
        model: String,
        #[serde(default)]
        max_uses: Option<u32>,
        #[serde(default)]
        max_tokens: Option<u32>,
        #[serde(default)]
        caching: Option<AnthropicAdvisorCachingCompat>,
    },
    Function {
        name: String,
        description: Option<String>,
        input_schema: Value,
        #[serde(default)]
        input_examples: Option<Vec<Value>>,
        #[serde(default)]
        strict: Option<bool>,
        #[serde(default)]
        allowed_callers: Option<Vec<String>>,
    },
    Native {
        #[serde(rename = "type")]
        tool_type: String,
        name: String,
        #[serde(flatten, default)]
        options: serde_json::Map<String, Value>,
    },
}

impl Serialize for AnthropicTool {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Advisor {
                tool_type,
                name,
                model,
                max_uses,
                max_tokens,
                caching,
            } => {
                let mut map = serializer.serialize_map(None)?;
                map.serialize_entry("type", tool_type)?;
                map.serialize_entry("name", name)?;
                map.serialize_entry("model", model)?;
                map.serialize_entry("max_uses", max_uses)?;
                map.serialize_entry("max_tokens", max_tokens)?;
                map.serialize_entry("caching", caching)?;
                map.end()
            }
            Self::Function {
                name,
                description,
                input_schema,
                input_examples,
                strict,
                allowed_callers,
            } => {
                let mut map = serializer.serialize_map(None)?;
                map.serialize_entry("name", name)?;
                map.serialize_entry("description", description)?;
                map.serialize_entry("input_schema", input_schema)?;
                map.serialize_entry("input_examples", input_examples)?;
                map.serialize_entry("strict", strict)?;
                map.serialize_entry("allowed_callers", allowed_callers)?;
                map.end()
            }
            Self::Native { tool_type, name, options } => {
                if let Some(key) = ["type", "name"].into_iter().find(|key| options.contains_key(*key)) {
                    return Err(serde::ser::Error::custom(format!(
                        "Anthropic native tool extension key '{key}' collides with a reserved wire field"
                    )));
                }
                let mut map = serializer.serialize_map(None)?;
                map.serialize_entry("type", tool_type)?;
                map.serialize_entry("name", name)?;
                for (key, value) in options {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct AnthropicAdvisorCachingCompat {
    #[serde(rename = "type")]
    cache_type: String,
    ttl: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct AnthropicMessagesResponse {
    pub(crate) id: String,
    pub(crate) r#type: String,
    pub(crate) role: String,
    pub(crate) model: String,
    pub(crate) content: Vec<AnthropicContentBlock>,
    pub(crate) stop_reason: Option<String>,
    pub(crate) stop_sequence: Option<String>,
    pub(crate) usage: AnthropicUsage,
}

#[derive(Debug, Serialize, Clone)]
pub struct AnthropicUsage {
    pub(crate) input_tokens: u32,
    pub(crate) output_tokens: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_tool_rejects_reserved_extension_keys() {
        let mut options = serde_json::Map::new();
        options.insert("type".to_string(), json!("unexpected"));
        let tool = AnthropicTool::Native {
            tool_type: "web_search_20250305".to_string(),
            name: "web_search".to_string(),
            options,
        };

        let error = serde_json::to_value(tool).expect_err("reserved extension keys must be rejected");
        assert!(error.to_string().contains("collides with a reserved wire field"));
    }

    #[test]
    fn disabling_parallel_tool_use_reaches_providers_without_the_anthropic_field() {
        let converted = |tool_choice: Value| {
            let request: AnthropicMessagesRequest = serde_json::from_value(json!({
                "model": "gpt-test",
                "max_tokens": 1024,
                "messages": [{ "role": "user", "content": "hello" }],
                "tool_choice": tool_choice,
            }))
            .expect("compat request");
            convert_anthropic_to_llm_request(request).expect("converted request")
        };

        let disabled = converted(json!({ "type": "auto", "disable_parallel_tool_use": true }));
        assert_eq!(disabled.parallel_tool_calls, Some(false));
        assert!(
            disabled
                .parallel_tool_config
                .is_some_and(|config| config.disable_parallel_tool_use)
        );
        assert_eq!(converted(json!({ "type": "auto" })).parallel_tool_calls, None);
    }

    #[test]
    fn updates_display_is_only_forwarded_to_models_that_accept_it() {
        use crate::providers::anthropic::request_builder::{RequestBuilderContext, convert_to_anthropic_format};
        use vtcode_config::core::{AnthropicConfig, AnthropicPromptCacheSettings};

        let payload_thinking = |model: &str| {
            let request: AnthropicMessagesRequest = serde_json::from_value(json!({
                "model": model,
                "max_tokens": 1024,
                "messages": [{ "role": "user", "content": "hello" }],
                "thinking": { "type": "adaptive", "display": "updates" },
            }))
            .expect("compat request");
            let llm_request = convert_anthropic_to_llm_request(request).expect("converted request");
            let anthropic_config = AnthropicConfig::default();
            let prompt_cache_settings = AnthropicPromptCacheSettings::default();
            let ctx = RequestBuilderContext {
                prompt_cache_enabled: false,
                prompt_cache_settings: &prompt_cache_settings,
                anthropic_config: &anthropic_config,
                model,
                server_side_fallbacks_available: false,
            };
            convert_to_anthropic_format(&llm_request, &ctx).expect("payload conversion")["thinking"].clone()
        };

        assert_eq!(payload_thinking("claude-opus-5-5"), json!({ "type": "adaptive", "display": "updates" }));
        for model in ["claude-opus-4-8", "claude-sonnet-5", "claude-opus-5"] {
            assert_eq!(payload_thinking(model), json!({ "type": "adaptive" }), "{model}");
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "type")]
pub enum AnthropicStreamEvent {
    #[serde(rename = "message_start")]
    MessageStart { message: AnthropicMessagesResponse },
    #[serde(rename = "content_block_start")]
    ContentBlockStart {
        index: u32,
        content_block: AnthropicContentBlock,
    },
    #[serde(rename = "content_block_delta")]
    ContentBlockDelta { index: u32, delta: AnthropicContentDelta },
    #[serde(rename = "content_block_stop")]
    ContentBlockStop { index: u32 },
    #[serde(rename = "message_delta")]
    MessageDelta {
        delta: AnthropicDelta,
        usage: AnthropicUsage,
    },
    #[serde(rename = "message_stop")]
    MessageStop,
    #[serde(rename = "ping")]
    Ping {},
    #[serde(rename = "error")]
    Error { error: AnthropicError },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type")]
pub enum AnthropicContentDelta {
    #[serde(rename = "text_delta")]
    TextDelta { text: String },
    #[serde(rename = "input_json_delta")]
    InputJsonDelta { partial_json: String },
    #[serde(rename = "thinking_delta")]
    ThinkingDelta { thinking: String },
    #[serde(rename = "signature_delta")]
    SignatureDelta { signature: String },
}

#[derive(Debug, Serialize)]
pub struct AnthropicDelta {
    pub(crate) stop_reason: Option<String>,
    pub(crate) stop_sequence: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AnthropicError {
    pub(crate) r#type: String,
    pub(crate) message: String,
}

#[derive(Default)]
struct ConvertedAnthropicBlocks {
    content_parts: Vec<ContentPart>,
    tool_calls: Vec<ToolCall>,
    reasoning_chunks: Vec<String>,
    reasoning_details: Vec<Value>,
    emitted_messages: Vec<Message>,
}

pub(crate) fn convert_anthropic_to_llm_request(request: AnthropicMessagesRequest) -> Result<LLMRequest, LLMError> {
    let (tool_choice, parallel_tool_config) = parse_anthropic_tool_choice(request.tool_choice.as_ref());
    let effort = request.output_config.as_ref().and_then(|config| config.effort.clone());
    let output_format = request.output_config.as_ref().and_then(|config| {
        config.format.as_ref().and_then(|format| match format {
            AnthropicOutputFormat::JsonSchema { schema } => Some(schema.clone()),
            AnthropicOutputFormat::Unknown => None,
        })
    });
    let task_budget_tokens = request
        .output_config
        .as_ref()
        .and_then(|config| config.task_budget.as_ref())
        .map(|budget| budget.total);
    let anthropic_request_overrides = Some(AnthropicRequestOverrides {
        speed: None,
        thinking_mode: compatibility_thinking_mode(&request.model, request.thinking.as_ref()),
        thinking_display: compatibility_thinking_display(request.thinking.as_ref()),
        effort: effort
            .as_ref()
            .map(|effort| AnthropicOptionalStringOverride::Explicit(effort.clone()))
            .unwrap_or(AnthropicOptionalStringOverride::Omit),
        task_budget_tokens: task_budget_tokens
            .map(AnthropicOptionalU32Override::Explicit)
            .unwrap_or(AnthropicOptionalU32Override::Omit),
    });

    let system_prompt = request
        .system
        .map(extract_system_prompt_text)
        .filter(|value| !value.is_empty())
        .map(Arc::from);

    let mut messages = Vec::new();
    for anthropic_msg in request.messages {
        let role = anthropic_role_to_message_role(&anthropic_msg.role);

        match anthropic_msg.content {
            AnthropicContent::Text(text) => {
                if !text.is_empty() {
                    messages.push(Message::base(role, MessageContent::Text(text)));
                }
            }
            AnthropicContent::Blocks(blocks) => {
                // API version 2026-10-21 rejects a `document` block placed
                // directly in an `assistant` message; documents belong in
                // `user` messages.
                if role == MessageRole::Assistant
                    && blocks
                        .iter()
                        .any(|block| matches!(block, AnthropicContentBlock::Document { .. }))
                {
                    let formatted_error = error_display::format_llm_error(
                        "Anthropic",
                        "document content blocks are only accepted in user messages; send the document in a user message instead.",
                    );
                    return Err(LLMError::InvalidRequest { message: formatted_error, metadata: None });
                }

                let converted = convert_anthropic_blocks(&blocks);
                messages.extend(converted.emitted_messages);

                if !converted.content_parts.is_empty()
                    || !converted.tool_calls.is_empty()
                    || !converted.reasoning_chunks.is_empty()
                {
                    let mut message = Message::base(role, message_content_from_parts(converted.content_parts));
                    if !converted.tool_calls.is_empty() {
                        message.tool_calls = Some(converted.tool_calls);
                    }
                    if !converted.reasoning_chunks.is_empty() && message.role == MessageRole::Assistant {
                        message.reasoning = Some(converted.reasoning_chunks.join("\n"));
                    }
                    if !converted.reasoning_details.is_empty() && message.role == MessageRole::Assistant {
                        message.reasoning_details = Some(converted.reasoning_details);
                    }
                    messages.push(message);
                }
            }
        }
    }

    let tools = if let Some(anthropic_tools) = request.tools {
        let mut converted_tools = Vec::new();
        for tool in anthropic_tools {
            let tool_def = match tool {
                AnthropicTool::Advisor {
                    tool_type: _,
                    name: _,
                    model,
                    max_uses,
                    max_tokens,
                    caching,
                } => {
                    let mut options = serde_json::Map::new();
                    options.insert("model".to_string(), Value::String(model));
                    if let Some(max_uses) = max_uses {
                        options.insert("max_uses".to_string(), Value::Number(max_uses.into()));
                    }
                    if let Some(max_tokens) = max_tokens {
                        options.insert("max_tokens".to_string(), Value::Number(max_tokens.into()));
                    }
                    if let Some(caching) = caching {
                        options.insert(
                            "caching".to_string(),
                            json!({
                                "type": caching.cache_type,
                                "ttl": caching.ttl,
                            }),
                        );
                    }
                    ToolDefinition {
                        tool_type: "advisor_20260301".to_string(),
                        function: None,
                        allowed_callers: None,
                        input_examples: None,
                        web_search: None,
                        hosted_tool_config: None,
                        shell: None,
                        grammar: None,
                        strict: None,
                        defer_loading: None,
                        namespace: None,
                        advisor: Some(Value::Object(options)),
                    }
                }
                AnthropicTool::Function {
                    name,
                    description,
                    input_schema,
                    input_examples,
                    strict,
                    allowed_callers,
                } => {
                    let mut tool = ToolDefinition::function(name, description.unwrap_or_default(), input_schema);
                    tool.input_examples = input_examples;
                    tool.strict = strict;
                    tool.allowed_callers = allowed_callers;
                    tool
                }
                AnthropicTool::Native { tool_type, options, .. } => {
                    if tool_type.starts_with("web_search_") {
                        ToolDefinition {
                            tool_type,
                            function: None,
                            allowed_callers: None,
                            input_examples: None,
                            web_search: (!options.is_empty()).then_some(Value::Object(options)),
                            hosted_tool_config: None,
                            shell: None,
                            grammar: None,
                            strict: None,
                            defer_loading: None,
                            namespace: None,
                            advisor: None,
                        }
                    } else if tool_type.starts_with("code_execution_") || tool_type.starts_with("memory_") {
                        ToolDefinition {
                            tool_type,
                            function: None,
                            allowed_callers: None,
                            input_examples: None,
                            web_search: None,
                            hosted_tool_config: None,
                            shell: None,
                            grammar: None,
                            strict: None,
                            defer_loading: None,
                            namespace: None,
                            advisor: None,
                        }
                    } else {
                        continue;
                    }
                }
            };
            converted_tools.push(tool_def);
        }
        if converted_tools.is_empty() {
            None
        } else {
            Some(Arc::new(converted_tools))
        }
    } else {
        None
    };

    Ok(LLMRequest {
        messages: Arc::new(messages),
        system_prompt,
        tools,
        model: request.model,
        max_tokens: Some(request.max_tokens),
        temperature: None,
        stream: request.stream,
        output_format,
        tool_choice,
        // Providers other than Anthropic only read the plain flag.
        parallel_tool_calls: parallel_tool_config.as_ref().map(|config| !config.disable_parallel_tool_use),
        parallel_tool_config,
        reasoning_effort: None,
        persistent_deadline_unix_secs: None,
        effort,
        verbosity: None,
        do_sample: None,
        top_p: None,
        top_k: None,
        presence_penalty: None,
        frequency_penalty: None,
        stop_sequences: request.stop_sequences,
        thinking_budget: None,
        betas: request.betas,
        context_management: request.context_management,
        coding_agent_settings: None,
        metadata: None,
        previous_response_id: None,
        response_store: None,
        responses_include: None,
        service_tier: None,
        prompt_cache_key: None,
        prompt_cache_profile: None,
        fallbacks: None,
        fallback_credit_token: None,
        anthropic_request_overrides,
    })
}

#[cfg(feature = "anthropic-api")]
pub(crate) fn convert_llm_to_anthropic_response(response: LLMResponse) -> AnthropicMessagesResponse {
    use uuid::Uuid;

    let mut content_blocks = Vec::new();
    let mut preserved_reasoning = false;

    if let Some(reasoning_details) = response.reasoning_details.as_ref() {
        for detail in reasoning_details {
            let Some(normalized) = normalize_reasoning_detail_object(&Value::String(detail.clone())) else {
                continue;
            };

            match normalized.get("type").and_then(|value| value.as_str()) {
                Some("thinking") => {
                    let thinking = normalized
                        .get("thinking")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let signature = normalized
                        .get("signature")
                        .and_then(|value| value.as_str())
                        .map(ToOwned::to_owned);
                    content_blocks.push(AnthropicContentBlock::Thinking { thinking, signature });
                    preserved_reasoning = true;
                }
                Some("redacted_thinking") => {
                    let data = normalized
                        .get("data")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string();
                    content_blocks.push(AnthropicContentBlock::RedactedThinking { data });
                    preserved_reasoning = true;
                }
                _ => {}
            }
        }
    }

    if !preserved_reasoning
        && let Some(reasoning) = response.reasoning.as_ref()
        && !reasoning.trim().is_empty()
    {
        content_blocks.push(AnthropicContentBlock::Thinking { thinking: reasoning.clone(), signature: None });
    }

    if let Some(content) = response.content.as_ref()
        && !content.is_empty()
    {
        content_blocks.push(AnthropicContentBlock::Text {
            text: content.clone(),
            citations: None,
            cache_control: None,
        });
    }

    if let Some(tool_calls) = response.tool_calls.as_ref() {
        for call in tool_calls {
            if let Some(func) = &call.function {
                let input = call
                    .parsed_arguments()
                    .unwrap_or_else(|_| Value::String(func.arguments.clone()));
                content_blocks.push(AnthropicContentBlock::ToolUse {
                    id: call.id.clone(),
                    name: func.name.clone(),
                    input,
                });
            }
        }
    }

    let usage = response.usage.unwrap_or_default();
    let model = if response.model.trim().is_empty() {
        "unknown".to_string()
    } else {
        response.model
    };

    AnthropicMessagesResponse {
        id: Uuid::new_v4().to_string(),
        r#type: "message".to_string(),
        role: "assistant".to_string(),
        model,
        content: content_blocks,
        stop_reason: Some(anthropic_stop_reason(response.finish_reason)),
        stop_sequence: None,
        usage: AnthropicUsage {
            input_tokens: usage.prompt_tokens,
            output_tokens: usage.completion_tokens,
        },
    }
}

#[cfg(feature = "anthropic-api")]
pub(crate) fn anthropic_stop_reason(finish_reason: FinishReason) -> String {
    match finish_reason {
        FinishReason::Stop => "end_turn".to_string(),
        FinishReason::Length => "max_tokens".to_string(),
        FinishReason::ToolCalls => "tool_use".to_string(),
        FinishReason::ContentFilter => "content_filter".to_string(),
        FinishReason::Pause => "pause_turn".to_string(),
        FinishReason::Refusal => "refusal".to_string(),
        FinishReason::Error(message) => message,
    }
}

fn parse_anthropic_tool_choice(tool_choice: Option<&Value>) -> (Option<ToolChoice>, Option<Box<ParallelToolConfig>>) {
    let Some(choice) = tool_choice else {
        return (None, None);
    };
    let Some(choice_obj) = choice.as_object() else {
        return (None, None);
    };

    let disable_parallel_tool_use = choice_obj
        .get("disable_parallel_tool_use")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let parsed_tool_choice = match choice_obj.get("type").and_then(Value::as_str) {
        Some("auto") => Some(ToolChoice::Auto),
        Some("none") => Some(ToolChoice::None),
        Some("any") => Some(ToolChoice::Any),
        Some("tool") => choice_obj
            .get("name")
            .and_then(Value::as_str)
            .map(|name| ToolChoice::function(name.to_string())),
        _ => None,
    };

    let parallel_tool_config = disable_parallel_tool_use.then(|| {
        Box::new(ParallelToolConfig {
            disable_parallel_tool_use: true,
            max_parallel_tools: Some(1),
            encourage_parallel: false,
        })
    });

    (parsed_tool_choice, parallel_tool_config)
}

fn anthropic_role_to_message_role(role: &str) -> MessageRole {
    match role {
        "assistant" => MessageRole::Assistant,
        "system" => MessageRole::System,
        "tool" => MessageRole::Tool,
        _ => MessageRole::User,
    }
}

fn extract_system_prompt_text(system_prompt: AnthropicSystemPrompt) -> String {
    match system_prompt {
        AnthropicSystemPrompt::Text(text) => text,
        AnthropicSystemPrompt::Blocks(blocks) => blocks
            .iter()
            .map(anthropic_block_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn convert_anthropic_blocks(blocks: &[AnthropicContentBlock]) -> ConvertedAnthropicBlocks {
    let mut converted = ConvertedAnthropicBlocks::default();

    for block in blocks {
        match block {
            AnthropicContentBlock::Text { text, .. } => {
                converted.content_parts.push(ContentPart::text(text.clone()));
            }
            AnthropicContentBlock::Image { source } => {
                converted
                    .content_parts
                    .push(ContentPart::image(source.data.clone(), source.media_type.clone()));
            }
            AnthropicContentBlock::ToolUse { id, name, input }
            | AnthropicContentBlock::ServerToolUse { id, name, input } => {
                converted
                    .tool_calls
                    .push(ToolCall::function(id.clone(), name.clone(), input.to_string()));
            }
            AnthropicContentBlock::ToolResult { tool_use_id, content, .. } => converted
                .emitted_messages
                .push(Message::tool_response(tool_use_id.clone(), anthropic_content_text(content))),
            AnthropicContentBlock::Thinking { thinking, signature } => {
                converted.reasoning_chunks.push(thinking.clone());
                let mut detail = json!({
                    "type": "thinking",
                    "thinking": thinking,
                });
                if let Some(signature) = signature
                    && let Some(obj) = detail.as_object_mut()
                {
                    obj.insert("signature".to_string(), Value::String(signature.clone()));
                }
                converted.reasoning_details.push(detail);
            }
            AnthropicContentBlock::RedactedThinking { data } => {
                converted.reasoning_details.push(json!({
                    "type": "redacted_thinking",
                    "data": data,
                }));
            }
            AnthropicContentBlock::ContainerUpload { file_id } => {
                converted.content_parts.push(ContentPart::file_from_id(file_id.clone()));
            }
            AnthropicContentBlock::Document { .. } => {
                converted.content_parts.push(ContentPart::text("[Document]".to_string()));
            }
            AnthropicContentBlock::CodeExecutionToolResult { tool_use_id, content }
            | AnthropicContentBlock::BashCodeExecutionToolResult { tool_use_id, content }
            | AnthropicContentBlock::TextEditorCodeExecutionToolResult { tool_use_id, content }
            | AnthropicContentBlock::WebSearchToolResult { tool_use_id, content }
            | AnthropicContentBlock::AdvisorToolResult { tool_use_id, content } => converted
                .emitted_messages
                .push(Message::tool_response(tool_use_id.clone(), serialize_value(content))),
            // Unknown content block types are silently skipped.
            AnthropicContentBlock::Unknown => {}
        }
    }

    converted
}

fn message_content_from_parts(parts: Vec<ContentPart>) -> MessageContent {
    if parts.len() == 1
        && let ContentPart::Text { text } = &parts[0]
    {
        return MessageContent::Text(text.clone());
    }

    MessageContent::Parts(parts)
}

fn anthropic_content_text(content: &AnthropicContent) -> String {
    match content {
        AnthropicContent::Text(text) => text.clone(),
        AnthropicContent::Blocks(blocks) => blocks
            .iter()
            .map(anthropic_block_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn anthropic_block_text(block: &AnthropicContentBlock) -> String {
    match block {
        AnthropicContentBlock::Text { text, .. } => text.clone(),
        AnthropicContentBlock::Thinking { thinking, .. } => thinking.clone(),
        AnthropicContentBlock::RedactedThinking { .. } => "[REDACTED THINKING]".to_string(),
        AnthropicContentBlock::Image { .. } => "[Image]".to_string(),
        AnthropicContentBlock::ContainerUpload { file_id } => format!("[File: {file_id}]"),
        AnthropicContentBlock::Document { .. } => "[Document]".to_string(),
        AnthropicContentBlock::ToolUse { name, input, .. }
        | AnthropicContentBlock::ServerToolUse { name, input, .. } => {
            format!("[Tool call: {name} with args: {input}]")
        }
        AnthropicContentBlock::ToolResult { tool_use_id, content, .. } => {
            format!("[Tool result {}: {}]", tool_use_id, anthropic_content_text(content))
        }
        AnthropicContentBlock::CodeExecutionToolResult { tool_use_id, content }
        | AnthropicContentBlock::BashCodeExecutionToolResult { tool_use_id, content }
        | AnthropicContentBlock::TextEditorCodeExecutionToolResult { tool_use_id, content }
        | AnthropicContentBlock::WebSearchToolResult { tool_use_id, content }
        | AnthropicContentBlock::AdvisorToolResult { tool_use_id, content } => {
            format!("[Tool result {}: {}]", tool_use_id, serialize_value(content))
        }
        AnthropicContentBlock::Unknown => "[Unknown Content Block]".to_string(),
    }
}

fn compatibility_thinking_mode(_model: &str, thinking: Option<&ThinkingConfig>) -> AnthropicThinkingModeOverride {
    match thinking {
        Some(ThinkingConfig::Adaptive { .. }) => AnthropicThinkingModeOverride::Adaptive,
        Some(ThinkingConfig::Enabled { budget_tokens, .. }) => {
            AnthropicThinkingModeOverride::ManualBudget(*budget_tokens)
        }
        // `between_tools` is the "thinking off" spelling for the models that
        // reject `disabled`; the builder rewrites it back for such a model.
        Some(ThinkingConfig::Disabled) | Some(ThinkingConfig::BetweenTools) | Some(ThinkingConfig::Unknown) => {
            AnthropicThinkingModeOverride::Disabled
        }
        None => AnthropicThinkingModeOverride::Disabled,
    }
}

fn compatibility_thinking_display(thinking: Option<&ThinkingConfig>) -> AnthropicThinkingDisplayOverride {
    let display = match thinking {
        Some(ThinkingConfig::Adaptive { display }) | Some(ThinkingConfig::Enabled { display, .. }) => *display,
        Some(ThinkingConfig::Disabled) | Some(ThinkingConfig::BetweenTools) | Some(ThinkingConfig::Unknown) | None => {
            None
        }
    };

    match display {
        Some(ThinkingDisplay::Summarized) => AnthropicThinkingDisplayOverride::Summarized,
        Some(ThinkingDisplay::Omitted) => AnthropicThinkingDisplayOverride::Omitted,
        Some(ThinkingDisplay::Updates) => AnthropicThinkingDisplayOverride::Updates,
        Some(ThinkingDisplay::Unknown) | None => AnthropicThinkingDisplayOverride::Inherit,
    }
}

fn serialize_value(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| json!({ "value": value }).to_string())
}
