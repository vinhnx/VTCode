//! Gemini Interactions API request building: routing decision, request
//! conversion, turns/input/tool-choice assembly, and function-result content.

use super::*;

use crate::providers::shared::tool_result_content_from_message_content;

impl GeminiProvider {
    pub(crate) fn should_use_interactions(&self, request: &LLMRequest) -> bool {
        if request.previous_response_id.is_some() {
            return true;
        }

        let uses_interactions_for_built_in_tools = request.model.contains("gemini-3")
            || request.model.contains("gemini-4")
            || GeminiProvider::uses_latest_gemini_api(&request.model);
        uses_interactions_for_built_in_tools
            && request
                .tools
                .as_deref()
                .is_some_and(|tools| tools.iter().any(|tool| gemini_built_in_tool(tool).is_some()))
    }

    pub(crate) fn convert_to_interaction_request(&self, request: &LLMRequest) -> Result<InteractionRequest, LLMError> {
        let history_system_directives = collect_history_system_directives(request);
        let merged_system_prompt = self.resolved_system_prompt(request, &history_system_directives);

        let tool_spec = request_gemini_tool_spec(request)?;
        let generation_config = build_generation_config(self, request);
        let interaction_input = build_interaction_input(request)?;

        Ok(InteractionRequest {
            model: request.model.clone(),
            input: interaction_input,
            tools: tool_spec.interaction_tools,
            system_instruction: merged_system_prompt,
            response_format: request.output_format.clone(),
            response_mime_type: request.output_format.as_ref().map(|_| "application/json".to_string()),
            stream: request.stream.then_some(true),
            store: request.response_store,
            generation_config: Some(generation_config.into()),
            tool_choice: build_interaction_tool_choice(
                request.tool_choice.as_ref(),
                tool_spec.has_function_tools,
                tool_spec.uses_server_side_tools,
            ),
            previous_interaction_id: request.previous_response_id.clone(),
        })
    }
}

fn build_interaction_content(content: &MessageContent) -> Vec<InteractionContent> {
    match content {
        MessageContent::Text(text) => {
            if text.is_empty() {
                Vec::new()
            } else {
                vec![InteractionContent::Text { text: text.clone() }]
            }
        }
        MessageContent::Parts(parts) => {
            let mut converted = Vec::new();
            for part in parts {
                match part {
                    ContentPart::Text { text } => {
                        if !text.is_empty() {
                            converted.push(InteractionContent::Text { text: text.clone() });
                        }
                    }
                    ContentPart::Image { data, mime_type, .. } => {
                        converted.push(InteractionContent::Image { data: data.clone(), mime_type: mime_type.clone() })
                    }
                    ContentPart::File { filename, file_id, file_url, .. } => {
                        let fallback = filename
                            .clone()
                            .or_else(|| file_id.clone())
                            .or_else(|| file_url.clone())
                            .unwrap_or_else(|| "attached file".to_string());
                        converted.push(InteractionContent::Text {
                            text: {
                                let mut s = String::with_capacity(38 + fallback.len());
                                s.push_str("[File input not directly supported: ");
                                s.push_str(&fallback);
                                s.push(']');
                                s
                            },
                        });
                    }
                }
            }
            converted
        }
    }
}

fn build_interaction_tool_choice(
    tool_choice: Option<&ToolChoice>,
    has_function_tools: bool,
    uses_server_side_tools: bool,
) -> Option<InteractionToolChoice> {
    if !has_function_tools {
        return None;
    }

    let mut choice = match tool_choice {
        Some(ToolChoice::None) => InteractionToolChoice::new("none"),
        Some(ToolChoice::Any) => InteractionToolChoice::new("any"),
        Some(ToolChoice::Specific(spec)) => {
            let mut choice = InteractionToolChoice::new("validated");
            if spec.tool_type == "function" {
                choice.tools = Some(vec![spec.function.name.clone()]);
            }
            choice
        }
        _ => {
            if uses_server_side_tools {
                InteractionToolChoice::new("validated")
            } else {
                InteractionToolChoice::new("auto")
            }
        }
    };

    if choice.tools.as_ref().is_some_and(|tools| tools.is_empty()) {
        choice.tools = None;
    }

    Some(choice)
}

fn build_interaction_input(request: &LLMRequest) -> Result<InteractionInput, LLMError> {
    // Only materialize an owned message vector when a continuation requires the
    // delta slice. In the common (non-continuation) case, borrow the original
    // `Arc<Vec<Message>>` slice directly and skip the deep copy.
    let delta_messages: Vec<Message>;
    let relevant_messages: &[Message] = if request.previous_response_id.is_some() {
        delta_messages = interaction_delta_messages(&request.messages);
        &delta_messages
    } else {
        request.messages.as_ref().as_slice()
    };
    let mut turns = build_interaction_turns(relevant_messages, &request.messages)?;

    // Latest Gemini models reject prefilled model turns (last turn with role "model").
    // A trailing FunctionCall turn is an in-flight tool call, not a prefill:
    // preserve it (and its signatures) rather than silently dropping it.
    let trailing_prefill = turns.last().is_some_and(|turn| {
        turn.role == "model"
            && match &turn.content {
                InteractionTurnContent::Text(_) => true,
                InteractionTurnContent::Content(parts) => {
                    !parts.iter().any(|part| matches!(part, InteractionContent::FunctionCall { .. }))
                }
            }
    });
    if GeminiProvider::uses_latest_gemini_api(&request.model) && trailing_prefill {
        turns.pop();
    }

    if request.previous_response_id.is_none() {
        if let [turn] = turns.as_slice()
            && turn.role == "user"
        {
            return Ok(match &turn.content {
                InteractionTurnContent::Text(text) => InteractionInput::Text(text.clone()),
                InteractionTurnContent::Content(content) => InteractionInput::Content(content.clone()),
            });
        }
        return Ok(InteractionInput::Turns(turns));
    }

    if let [turn] = turns.as_slice()
        && turn.role == "user"
    {
        return Ok(match &turn.content {
            InteractionTurnContent::Text(text) => InteractionInput::Text(text.clone()),
            InteractionTurnContent::Content(content) => InteractionInput::Content(content.clone()),
        });
    }

    Ok(InteractionInput::Turns(turns))
}

fn interaction_delta_messages(messages: &[Message]) -> Vec<Message> {
    let start = messages
        .iter()
        .rposition(|message| message.role == MessageRole::Assistant)
        .map_or(0, |index| index.saturating_add(1));
    messages[start..].to_vec()
}

fn build_interaction_turns(messages: &[Message], full_messages: &[Message]) -> Result<Vec<InteractionTurn>, LLMError> {
    let mut call_map: HashMap<String, String> = HashMap::with_capacity(full_messages.len());
    for message in full_messages {
        if message.role == MessageRole::Assistant
            && let Some(tool_calls) = &message.tool_calls
        {
            for tool_call in tool_calls {
                if let Some(func) = &tool_call.function {
                    call_map.insert(tool_call.id.clone(), func.name.clone());
                }
            }
        }
    }

    let mut turns = Vec::new();
    for message in messages {
        if message.role == MessageRole::System {
            continue;
        }

        let mut content = if message.role == MessageRole::Tool {
            Vec::new()
        } else {
            build_interaction_content(&message.content)
        };
        if message.role == MessageRole::Assistant {
            // Stateless replay appends every model step verbatim: thought
            // steps (with signatures) precede the visible text and calls
            // they produced. Chained requests never reach this branch for
            // prior turns because only the post-assistant delta is sent.
            let mut with_thoughts = interaction_thought_contents(message);
            with_thoughts.append(&mut content);
            content = with_thoughts;
        }
        if message.role == MessageRole::Assistant
            && let Some(tool_calls) = &message.tool_calls
        {
            for tool_call in tool_calls {
                if let Some(func) = &tool_call.function {
                    content.push(InteractionContent::FunctionCall {
                        id: tool_call.id.clone(),
                        name: func.name.clone(),
                        arguments: tool_call.parsed_arguments().unwrap_or(Value::Null),
                        signature: tool_call.thought_signature.clone(),
                    });
                }
            }
        }
        if message.role == MessageRole::Tool {
            let tool_call_id = message.tool_call_id.clone().ok_or_else(|| LLMError::InvalidRequest {
                message: "Gemini interactions require tool_call_id for tool messages".to_string(),
                metadata: None,
            })?;
            content.push(InteractionContent::FunctionResult {
                call_id: tool_call_id.clone(),
                name: call_map.get(&tool_call_id).cloned(),
                result: interaction_result_from_message_content(&message.content),
                is_error: None,
                signature: None,
            });
        }
        if content.is_empty() {
            continue;
        }

        let role = if message.role == MessageRole::Assistant {
            "model"
        } else {
            "user"
        };
        let content = match content.as_slice() {
            [InteractionContent::Text { text }] => InteractionTurnContent::Text(text.clone()),
            _ => InteractionTurnContent::Content(content),
        };
        turns.push(InteractionTurn { role: role.to_string(), content });
    }

    Ok(turns)
}

/// Rebuild thought steps stored in `reasoning_details` by
/// `convert_from_interaction_response` (JSON strings of
/// `{"type":"thought","signature":..,"summary":..,"text":..}`).
/// GenerateContent preserved-parts details use a different prefix shape and
/// never match the `type == "thought"` guard.
fn interaction_thought_contents(message: &Message) -> Vec<InteractionContent> {
    let Some(details) = &message.reasoning_details else {
        return Vec::new();
    };
    let mut contents = Vec::new();
    for detail in details {
        let Some(object) = thought_detail_object(detail) else {
            continue;
        };
        if object.get("type").and_then(Value::as_str) != Some("thought") {
            continue;
        }
        let thought = InteractionContent::Thought {
            summary: thought_text_field(&object, "summary"),
            text: thought_text_field(&object, "text"),
            signature: object.get("signature").and_then(Value::as_str).map(ToOwned::to_owned),
        };
        if matches!(&thought, InteractionContent::Thought { summary: None, text: None, signature: None }) {
            continue;
        }
        contents.push(thought);
    }
    contents
}

fn thought_detail_object(detail: &Value) -> Option<Map<String, Value>> {
    match detail {
        Value::Object(object) => Some(object.clone()),
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(Value::Object(object)) => Some(object),
            _ => None,
        },
        _ => None,
    }
}

fn thought_text_field(object: &Map<String, Value>, key: &str) -> Option<String> {
    match object.get(key) {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Array(items)) => {
            let parts: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        _ => None,
    }
}

fn interaction_result_from_message_content(content: &MessageContent) -> InteractionResult {
    match content {
        MessageContent::Text(text) => interaction_result_from_text(text),
        MessageContent::Parts(_) => {
            let parts = build_interaction_content(content);
            if let [InteractionContent::Text { text }] = parts.as_slice() {
                interaction_result_from_text(text)
            } else {
                InteractionResult::Content(parts)
            }
        }
    }
}

fn interaction_result_from_text(text: &str) -> InteractionResult {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return InteractionResult::String(String::new());
    }

    // Multimodal tool results (sampled video frames) use the shared
    // `input_text`/`input_image` item shape; split them into text/image
    // content so frames ship as images, not base64 inside a JSON string.
    let items = tool_result_content_from_message_content(&MessageContent::Text(text.to_owned()));
    if items
        .iter()
        .any(|item| item.get("type").and_then(Value::as_str) == Some("input_image"))
    {
        let mut content: Vec<InteractionContent> = Vec::new();
        for item in &items {
            match item.get("type").and_then(Value::as_str) {
                Some("output_text") => {
                    if let Some(segment) = item.get("text").and_then(Value::as_str) {
                        content.push(InteractionContent::Text { text: segment.to_string() });
                    }
                }
                Some("input_image") => {
                    let url = item.get("image_url").and_then(Value::as_str).unwrap_or("");
                    if let Some(data_url) = url.strip_prefix("data:")
                        && let Some((mime_type, data)) = data_url.split_once(";base64,")
                        && !mime_type.is_empty()
                        && !data.is_empty()
                    {
                        content.push(InteractionContent::Image {
                            data: data.to_string(),
                            mime_type: mime_type.to_string(),
                        });
                    }
                }
                _ => {}
            }
        }
        if !content.is_empty() {
            return InteractionResult::Content(content);
        }
    }

    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        if let Some(content) = interaction_result_content_array(&value) {
            return InteractionResult::Content(content);
        }
        if value.is_object() {
            return InteractionResult::Json(value);
        }
    }

    InteractionResult::String(text.to_string())
}

fn interaction_result_content_array(value: &Value) -> Option<Vec<InteractionContent>> {
    let items = value.as_array()?;
    let mut content = Vec::with_capacity(items.len());
    for item in items {
        let item_type = item.get("type")?.as_str()?;
        match item_type {
            "text" => content.push(InteractionContent::Text { text: item.get("text")?.as_str()?.to_string() }),
            "image" => {
                let mime_type = item.get("mime_type")?.as_str()?.to_string();
                let data = item.get("data")?.as_str()?.to_string();
                content.push(InteractionContent::Image { data, mime_type });
            }
            _ => return None,
        }
    }

    Some(content)
}
