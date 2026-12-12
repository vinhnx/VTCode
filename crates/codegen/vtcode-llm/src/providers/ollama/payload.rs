use super::wire::{OllamaChatMessage, OllamaChatOptions, OllamaChatRequest, OllamaToolCall, OllamaToolFunctionCall};
use super::*;

impl OllamaProvider {
    pub(super) fn build_payload(&self, request: &LLMRequest, stream: bool) -> Result<OllamaChatRequest, LLMError> {
        let mut messages = Vec::new();
        let mut tool_names: HashMap<String, String> = HashMap::new();
        let minimax_tool_followup_compat = Self::minimax_tool_followup_compat_mode(request);

        if let Some(system) = Self::merged_system_prompt(request) {
            messages.push(OllamaChatMessage {
                role: "system".to_string(),
                content: Some(system),
                thinking: None,
                tool_calls: None,
                tool_call_id: None,
                tool_name: None,
                images: None,
            });
        }

        for message in request.messages.iter() {
            let interleaved_content = assistant_interleaved_history_text(message, &request.model);
            let used_interleaved_content = interleaved_content.is_some();
            let (content_text, images) = if let Some(interleaved_content) = interleaved_content {
                (interleaved_content, None)
            } else {
                Self::extract_content_and_images(&message.content)
            };
            match message.role {
                MessageRole::System => continue,
                MessageRole::Tool => {
                    let tool_name = message.tool_call_id.as_ref().and_then(|id| tool_names.get(id).cloned());
                    let tool_name = tool_name.or_else(|| message.origin_tool.clone());
                    let tool_call_id = if minimax_tool_followup_compat && tool_name.is_some() {
                        None
                    } else {
                        message.tool_call_id.clone()
                    };
                    messages.push(OllamaChatMessage {
                        role: "tool".to_string(),
                        content: Some(content_text),
                        thinking: None,
                        tool_calls: None,
                        tool_call_id,
                        tool_name,
                        images: None,
                    });
                }
                _ => {
                    let thinking = if used_interleaved_content {
                        None
                    } else {
                        Self::assistant_thinking_history_text(message)
                    };
                    let mut payload_message = OllamaChatMessage {
                        role: message.role.as_generic_str().to_string(),
                        content: Some(content_text),
                        thinking,
                        tool_calls: None,
                        tool_call_id: None,
                        tool_name: None,
                        images,
                    };

                    if let Some(tool_calls) = message.get_tool_calls() {
                        let mut converted = Vec::new();
                        for (index, tool_call) in tool_calls.iter().enumerate() {
                            if let Some(ref func) = tool_call.function {
                                if !tool_call.id.is_empty() {
                                    tool_names.entry(tool_call.id.clone()).or_insert_with(|| func.name.clone());
                                }

                                let arguments =
                                    tool_call.execution_arguments().map_err(|err| LLMError::InvalidRequest {
                                        message: format!("Failed to parse tool arguments for Ollama: {err}"),
                                        metadata: None,
                                    })?;
                                converted.push(OllamaToolCall {
                                    call_type: tool_call.call_type.clone(),
                                    function: OllamaToolFunctionCall {
                                        name: func.name.clone(),
                                        arguments: Some(arguments),
                                        index: Some(index as u32),
                                    },
                                });
                            }
                        }

                        if !converted.is_empty() {
                            payload_message.tool_calls = Some(converted);
                            if payload_message.content.is_none() {
                                payload_message.content = Some(String::new());
                            }
                        }
                    }

                    messages.push(payload_message);
                }
            }
        }

        let num_ctx = std::env::var(env_vars::OLLAMA_NUM_CTX)
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok())
            .filter(|value| *value > 0);
        let options = if request.temperature.is_some()
            || request.max_tokens.is_some()
            || num_ctx.is_some()
            || request.top_p.is_some()
            || request.top_k.is_some()
            || request.stop_sequences.is_some()
        {
            Some(OllamaChatOptions {
                temperature: request.temperature,
                num_predict: request.max_tokens,
                num_ctx,
                top_p: request.top_p,
                top_k: request.top_k,
                stop: request.stop_sequences.clone(),
            })
        } else {
            None
        };

        // Ollama has no wire-level tool_choice, so a tool-free request must
        // omit the callable catalog. Historical calls and results stay paired.
        let tools = request
            .tools
            .as_ref()
            .filter(|_| !matches!(request.tool_choice, Some(ToolChoice::None)))
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(|tool| {
                        tool.function.as_ref().map(|func| {
                            ToolDefinition::function(
                                func.name.clone(),
                                func.description.clone(),
                                func.parameters.clone(),
                            )
                        })
                    })
                    .collect()
            });

        Ok(OllamaChatRequest {
            model: request.model.clone(),
            messages,
            stream,
            format: request.output_format.clone(),
            options,
            tools,
            think: self.think_value(request),
            keep_alive: Self::keep_alive_value(),
        })
    }

    fn assistant_thinking_history_text(message: &Message) -> Option<String> {
        if message.role != MessageRole::Assistant {
            return None;
        }

        message
            .reasoning
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                message
                    .reasoning_details
                    .as_deref()
                    .and_then(extract_reasoning_text_from_detail_values)
            })
    }

    fn extract_content_and_images(content: &MessageContent) -> (String, Option<Vec<String>>) {
        let mut images = Vec::new();
        if let MessageContent::Parts(parts) = content {
            for part in parts {
                if let ContentPart::Image { data, .. } = part {
                    images.push(data.clone());
                }
            }
        }

        let text = content.as_text().into_owned();
        let images = if images.is_empty() { None } else { Some(images) };
        (text, images)
    }

    fn think_value(&self, request: &LLMRequest) -> Option<Value> {
        let model_id = request.model.as_str();
        if Self::minimax_tool_followup_compat_mode(request) {
            return None;
        }
        if let Some(capabilities) = capabilities::cached(&self.base_url, model_id)
            && let Some(values) = capabilities.thinking_values
        {
            return match request.reasoning_effort {
                Some(effort) => capabilities::select_thinking_value(&values, effort),
                None => capabilities.thinking_default,
            };
        }

        let known_reasoning = models::ollama::REASONING_MODELS.contains(&model_id)
            || self
                .model_behavior
                .as_ref()
                .and_then(|behavior| behavior.model_supports_reasoning)
                .unwrap_or(false);
        if !known_reasoning {
            return None;
        }

        if models::ollama::REASONING_LEVEL_MODELS.contains(&model_id)
            || self
                .model_behavior
                .as_ref()
                .and_then(|behavior| behavior.model_supports_reasoning_effort)
                .unwrap_or(false)
        {
            return request.reasoning_effort.and_then(|effort| {
                let level = match effort {
                    vtcode_config::types::ReasoningEffortLevel::None => return Some(Value::Bool(false)),
                    vtcode_config::types::ReasoningEffortLevel::Minimal
                    | vtcode_config::types::ReasoningEffortLevel::Low => "low",
                    vtcode_config::types::ReasoningEffortLevel::Medium => "medium",
                    vtcode_config::types::ReasoningEffortLevel::High => "high",
                    vtcode_config::types::ReasoningEffortLevel::XHigh
                    | vtcode_config::types::ReasoningEffortLevel::Max => "max",
                    vtcode_config::types::ReasoningEffortLevel::Unknown
                    | vtcode_config::types::ReasoningEffortLevel::Persistent => return None,
                };
                Some(Value::String(level.to_string()))
            });
        }

        Some(Value::Bool(!matches!(
            request.reasoning_effort,
            Some(vtcode_config::types::ReasoningEffortLevel::None)
        )))
    }

    fn keep_alive_value() -> Option<Value> {
        let raw = std::env::var(env_vars::OLLAMA_KEEP_ALIVE).ok()?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Ok(seconds) = trimmed.parse::<i64>() {
            Some(Value::from(seconds))
        } else {
            Some(Value::String(trimmed.to_string()))
        }
    }

    fn minimax_tool_followup_compat_mode(request: &LLMRequest) -> bool {
        is_minimax_m2_model(&request.model)
            && request
                .messages
                .iter()
                .any(|message| message.role == MessageRole::Tool || message.has_tool_calls())
    }
}
