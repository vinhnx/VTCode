//! GenerateContent and Interactions request construction.

use super::super::sanitize::sanitize_function_parameters;
use super::super::wire::{
    GEMINI_PRESERVED_PARTS_PREFIX, GenerationConfig, ThinkingConfig, parts_from_message_content,
    preserved_parts_from_message,
};
use super::*;
use crate::provider::{ContentPart, MessageContent, ToolDefinition};
use crate::providers::common::{collect_history_system_directives, merge_system_prompt_with_history_directives};
use crate::providers::gemini::wire::models::InlineData;
use crate::providers::shared::tool_result_content_from_message_content;
use crate::system_prompt::default_system_prompt;
use std::collections::BTreeMap;

impl GeminiProvider {
    const HISTORY_DIRECTIVES_SECTION_HEADER: &str = "[History Directives]";

    pub(crate) fn convert_to_gemini_request(&self, request: &LLMRequest) -> Result<GenerateContentRequest, LLMError> {
        // Explicit mode is applied in `generate`/`stream` via the
        // `cachedContents` lifecycle (`ensure_explicit_cache`); this converter
        // always emits the full implicit-shaped body so the cache create can
        // reuse the same system/tools/contents payload.

        let mut call_map: HashMap<String, String> = HashMap::with_capacity(request.messages.len());
        for message in request.messages.iter() {
            if message.role == MessageRole::Assistant
                && let Some(tool_calls) = &message.tool_calls
            {
                for tool_call in tool_calls {
                    if let Some(ref func) = tool_call.function {
                        call_map.insert(tool_call.id.clone(), func.name.clone());
                    }
                }
            }
        }

        let mut contents: Vec<Content> = Vec::with_capacity(request.messages.len());
        let history_system_directives = collect_history_system_directives(request);
        for message in request.messages.iter() {
            if message.role == MessageRole::System {
                continue;
            }

            let mut parts = match preserved_parts_from_message(message) {
                Some(mut preserved) => {
                    // Preserved parts bypass `tool_calls`, so request-only
                    // input clearing would never reach the wire without
                    // reconciling them here.
                    sync_preserved_parts_with_tool_calls(&mut preserved, message);
                    preserved
                }
                None => build_message_parts(message, request.model.as_str()),
            };

            if message.role == MessageRole::Tool {
                if let Some(tool_call_id) = &message.tool_call_id {
                    let func_name = call_map.get(tool_call_id).cloned().unwrap_or_else(|| tool_call_id.clone());
                    // Multimodal tool results (sampled video frames) carry
                    // `input_image` items: those become inline-data parts and
                    // the function response carries only the header text, so
                    // base64 frames never ship as a giant text blob.
                    let (response_text, image_parts) = multimodal_tool_result_parts(&message.content.as_text())
                        .unwrap_or_else(|| {
                            let pretty = serde_json::from_str::<Value>(&message.content.as_text())
                                .map(|value| {
                                    serde_json::to_string_pretty(&value)
                                        .unwrap_or_else(|_| message.content.as_text().into_owned())
                                })
                                .unwrap_or_else(|_| message.content.as_text().into_owned());
                            (pretty, Vec::new())
                        });

                    let response_payload = json!({
                        "name": func_name.clone(),
                        "content": [{
                            "text": response_text
                        }]
                    });

                    parts.push(Part::FunctionResponse {
                        function_response: FunctionResponse {
                            name: func_name,
                            response: response_payload,
                            id: Some(tool_call_id.clone()),
                        },
                        thought_signature: None, // Function responses don't carry thought signatures
                    });
                    parts.extend(image_parts);
                } else if !message.content.is_empty() {
                    parts.push(Part::Text {
                        text: message.content.as_text().into_owned(),
                        thought_signature: None,
                    });
                }
            }

            if !parts.is_empty() {
                contents.push(Content {
                    role: message.role.as_gemini_str().to_string(),
                    parts,
                });
            }
        }

        // Latest Gemini models reject prefilled model turns (last turn with role "model").
        // A trailing FunctionCall turn is an in-flight tool call, not a prefill:
        // preserve it (and its thought signatures) rather than silently dropping it.
        let trailing_prefill = contents.last().is_some_and(|content| {
            content.role == "model" && !content.parts.iter().any(|part| matches!(part, Part::FunctionCall { .. }))
        });
        if Self::uses_latest_gemini_api(&request.model) && trailing_prefill {
            contents.pop();
        }

        let tool_spec = request_gemini_tool_spec(request)?;
        let tools = tool_spec.generate_tools;
        let uses_server_side_tools = tool_spec.uses_server_side_tools;

        let generation_config = build_generation_config(self, request);

        // For Gemini 3 Pro, Google recommends keeping temperature at 1.0 default
        if let Some(temp) = request.temperature {
            if Self::is_gemini_3_pro_model(&request.model) && temp < 1.0 {
                tracing::warn!(
                    "When using Gemini 3 Pro with temperature values below 1.0, be aware that this may cause looping or degraded performance on complex tasks. Consider using 1.0 or higher for optimal results."
                );
            }
        }

        let has_tools = request.tools.as_ref().map(|defs| !defs.is_empty()).unwrap_or(false);
        let has_function_tools = tool_spec.has_function_tools;
        let tool_config = if has_tools || request.tool_choice.is_some() {
            let function_calling_config = if has_function_tools {
                Some(match request.tool_choice.as_ref() {
                    Some(ToolChoice::None) => FunctionCallingConfig::none(),
                    Some(ToolChoice::Any) => FunctionCallingConfig::any(),
                    Some(ToolChoice::Specific(spec)) => {
                        let mut config = if uses_server_side_tools {
                            FunctionCallingConfig::validated()
                        } else {
                            FunctionCallingConfig::any()
                        };
                        if spec.tool_type == "function" {
                            config.allowed_function_names = Some(vec![spec.function.name.clone()]);
                        }
                        config
                    }
                    _ => {
                        if uses_server_side_tools {
                            FunctionCallingConfig::validated()
                        } else {
                            FunctionCallingConfig::auto()
                        }
                    }
                })
            } else {
                None
            };

            Some(ToolConfig {
                function_calling_config,
                include_server_side_tool_invocations: uses_server_side_tools.then_some(true),
            })
        } else {
            None
        };

        Ok(GenerateContentRequest {
            contents,
            tools,
            tool_config,
            system_instruction: {
                let merged_system_prompt = self.resolved_system_prompt(request, &history_system_directives);

                // Explicit mode emits the same text-only instruction as
                // implicit mode: an inline `ttlSeconds` part is not a valid
                // generateContent shape, and the `cachedContents` lifecycle
                // strips this field from cached bodies anyway.
                if request.system_prompt.is_some() || self.prompt_cache_enabled || !history_system_directives.is_empty()
                {
                    merged_system_prompt.map(SystemInstruction::new)
                } else {
                    None
                }
            },
            generation_config: Some(generation_config.into()),
            cached_content: None,
        })
    }

    /// Resolve the wire system prompt shared by the GenerateContent and
    /// Interactions builders: the request prompt (or the static default when
    /// prompt caching is on) merged with any history system directives.
    /// Both builders must emit byte-identical text, or switching APIs
    /// mid-session busts the implicit-cache prefix below it.
    pub(crate) fn resolved_system_prompt(
        &self,
        request: &LLMRequest,
        history_system_directives: &[String],
    ) -> Option<String> {
        let owned_prompt;
        let base_system_prompt = if self.prompt_cache_enabled {
            owned_prompt = Some(default_system_prompt());
            request
                .system_prompt
                .as_ref()
                .map(|prompt| prompt.as_ref())
                .or(owned_prompt.as_deref())
        } else {
            request.system_prompt.as_ref().map(|prompt| prompt.as_ref())
        };
        merge_system_prompt_with_history_directives(
            base_system_prompt,
            history_system_directives,
            Self::HISTORY_DIRECTIVES_SECTION_HEADER,
        )
    }
}

pub(crate) struct GeminiToolSpec {
    pub(crate) generate_tools: Option<Vec<Tool>>,
    pub(crate) interaction_tools: Option<Vec<InteractionTool>>,
    pub(crate) uses_server_side_tools: bool,
    pub(crate) has_function_tools: bool,
}

/// Split a multimodal tool result text into header text plus inline-data
/// image parts via the shared tool-output parser. Returns `None` when the
/// result carries no `input_image` items (ordinary text results keep the
/// legacy pretty-JSON function response). External image URLs are dropped:
/// the classic API path here only carries inline bytes.
fn multimodal_tool_result_parts(text: &str) -> Option<(String, Vec<Part>)> {
    let items = tool_result_content_from_message_content(&MessageContent::Text(text.to_owned()));
    if !items
        .iter()
        .any(|item| item.get("type").and_then(Value::as_str) == Some("input_image"))
    {
        return None;
    }
    let mut text_parts: Vec<String> = Vec::new();
    let mut image_parts: Vec<Part> = Vec::new();
    for item in &items {
        match item.get("type").and_then(Value::as_str) {
            Some("output_text") => {
                if let Some(segment) = item.get("text").and_then(Value::as_str) {
                    text_parts.push(segment.to_string());
                }
            }
            Some("input_image") => {
                let url = item.get("image_url").and_then(Value::as_str).unwrap_or("");
                if let Some(data_url) = url.strip_prefix("data:")
                    && let Some((mime_type, data)) = data_url.split_once(";base64,")
                    && !mime_type.is_empty()
                    && !data.is_empty()
                {
                    image_parts.push(Part::InlineData {
                        inline_data: InlineData {
                            mime_type: mime_type.to_string(),
                            data: data.to_string(),
                        },
                    });
                }
            }
            _ => {}
        }
    }
    Some((text_parts.join("\n"), image_parts))
}

fn build_message_parts(message: &Message, model: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    if message.role != MessageRole::Tool {
        parts.extend(parts_from_message_content(&message.content));
    }

    if message.role == MessageRole::Assistant
        && let Some(tool_calls) = &message.tool_calls
    {
        let is_gemini3 = model.contains("gemini-3");
        for tool_call in tool_calls {
            if let Some(ref func) = tool_call.function {
                let parsed_args = tool_call.parsed_arguments().unwrap_or_else(|_| json!({}));

                let thought_signature = if is_gemini3 && tool_call.thought_signature.is_none() {
                    tracing::trace!(
                        function_name = %func.name,
                        "Gemini 3: using skip_thought_signature_validator fallback"
                    );
                    Some("skip_thought_signature_validator".to_string())
                } else {
                    tool_call.thought_signature.clone()
                };

                parts.push(Part::FunctionCall {
                    function_call: GeminiFunctionCall {
                        name: func.name.clone(),
                        args: parsed_args,
                        id: Some(tool_call.id.clone()),
                    },
                    thought_signature,
                });
            }
        }
    }

    parts
}

/// Reconcile preserved parts with the message's current tool calls.
///
/// `clear_old_tool_results` stubs tool-call inputs on `Message.tool_calls`
/// request-only, and preserved Gemini parts bypass `tool_calls` entirely:
/// without this sync the original arguments would ride the wire and
/// `clear_tool_inputs` would be a silent no-op on Gemini. Parts were
/// deserialized into these same tool calls at response time, so the part id
/// (falling back to the function name) is the faithful join. Thought
/// signatures stay on the part — Gemini requires them — and only arguments
/// that still parse as JSON are replaced.
fn sync_preserved_parts_with_tool_calls(parts: &mut [Part], message: &Message) {
    let Some(tool_calls) = message.tool_calls.as_ref() else {
        return;
    };
    if tool_calls.is_empty() {
        return;
    }
    let arguments_by_id: BTreeMap<&str, &str> = tool_calls
        .iter()
        .filter_map(|call| Some((call.id.as_str(), call.function.as_ref()?.arguments.as_str())))
        .collect();
    let arguments_by_name: BTreeMap<&str, &str> = tool_calls
        .iter()
        .filter_map(|call| {
            let function = call.function.as_ref()?;
            Some((function.name.as_str(), function.arguments.as_str()))
        })
        .collect();
    for part in parts.iter_mut() {
        let Part::FunctionCall { function_call, .. } = part else {
            continue;
        };
        let arguments = function_call
            .id
            .as_deref()
            .and_then(|id| arguments_by_id.get(id))
            .or_else(|| arguments_by_name.get(function_call.name.as_str()));
        let Some(arguments) = arguments else {
            continue;
        };
        if let Ok(parsed) = serde_json::from_str::<Value>(arguments)
            && function_call.args != parsed
        {
            function_call.args = parsed;
        }
    }
}

pub(crate) fn preserved_gemini_parts_detail(parts: &[Part]) -> Option<Vec<String>> {
    if !parts_require_roundtrip_history(parts) {
        return None;
    }

    serde_json::to_string(parts)
        .ok()
        .map(|serialized| vec![format!("{GEMINI_PRESERVED_PARTS_PREFIX}{serialized}")])
}

fn parts_require_roundtrip_history(parts: &[Part]) -> bool {
    parts.iter().any(|part| {
        part.thought_signature().is_some()
            || matches!(
                part,
                Part::ToolCall { .. }
                    | Part::ToolResponse { .. }
                    | Part::ExecutableCode { .. }
                    | Part::CodeExecutionResult { .. }
                    | Part::FunctionResponse { .. }
                    | Part::InlineData { .. }
            )
    })
}

/// Canonical wire type for a hosted tool definition, shared by both API
/// converters and the collector's dedup key.
fn built_in_wire_type(tool_type: &str) -> Option<&'static str> {
    match tool_type {
        "web_search" | "google_search" => Some("google_search"),
        "google_maps" => Some("google_maps"),
        "url_context" => Some("url_context"),
        "file_search" => Some("file_search"),
        "code_execution" => Some("code_execution"),
        other if other.starts_with("code_execution_") => Some("code_execution"),
        _ => None,
    }
}

fn gemini_built_in_tool(tool: &ToolDefinition) -> Option<Tool> {
    let wire_type = built_in_wire_type(tool.tool_type.as_str())?;
    // `code_execution_*` aliases carry no config on either API; only the
    // canonical `code_execution` definition forwards `hosted_tool_config`.
    let config = match wire_type {
        "google_search" => tool.web_search.clone().unwrap_or_else(|| json!({})),
        "code_execution" if tool.tool_type != "code_execution" => json!({}),
        _ => tool.hosted_tool_config.clone().unwrap_or_else(|| json!({})),
    };
    Some(match wire_type {
        "google_search" => Tool { google_search: Some(config), ..Tool::default() },
        "google_maps" => Tool { google_maps: Some(config), ..Tool::default() },
        "url_context" => Tool { url_context: Some(config), ..Tool::default() },
        "file_search" => Tool { file_search: Some(config), ..Tool::default() },
        _ => Tool { code_execution: Some(config), ..Tool::default() },
    })
}

fn gemini_interaction_built_in_tool(tool: &ToolDefinition) -> Result<Option<InteractionTool>, LLMError> {
    let Some(tool_type) = built_in_wire_type(tool.tool_type.as_str()) else {
        return Ok(None);
    };
    // `code_execution_*` aliases carry no config on either API; only the
    // canonical `code_execution` definition forwards `hosted_tool_config`.
    let config = match tool_type {
        "google_search" => tool.web_search.as_ref(),
        "code_execution" if tool.tool_type != "code_execution" => None,
        _ => tool.hosted_tool_config.as_ref(),
    };

    if let Some(config) = config.and_then(Value::as_object)
        && let Some(key) = ["type", "name", "description", "parameters"]
            .into_iter()
            .find(|key| config.contains_key(*key))
    {
        return Err(LLMError::InvalidRequest {
            message: format!("Gemini built-in tool extension key '{key}' collides with a reserved wire field"),
            metadata: None,
        });
    }

    Ok(Some(InteractionTool::built_in(tool_type, config)))
}

// Function-calling NONE does not disable hosted search/code tools. Omit the
// mixed catalog for synthesis; function-only catalogs retain native enforcement.
fn request_gemini_tool_spec(request: &LLMRequest) -> Result<GeminiToolSpec, LLMError> {
    let spec = collect_gemini_tool_spec(request.tools.as_deref().map(|tools| tools.as_slice()))?;
    if spec.uses_server_side_tools && matches!(request.tool_choice, Some(ToolChoice::None)) {
        collect_gemini_tool_spec(None)
    } else {
        Ok(spec)
    }
}

pub(crate) fn collect_gemini_tool_spec(definitions: Option<&[ToolDefinition]>) -> Result<GeminiToolSpec, LLMError> {
    let Some(definitions) = definitions else {
        return Ok(GeminiToolSpec {
            generate_tools: None,
            interaction_tools: None,
            uses_server_side_tools: false,
            has_function_tools: false,
        });
    };

    // Canonical prefix order: tools serialize before the system instruction
    // and history, so declaration order must not depend on caller iteration
    // order. Built-ins keep first-seen order (deduped by wire type, so
    // `web_search`/`google_search` aliases collapse to one entry); function
    // declarations sort by name on both APIs.
    let mut generate_tools = Vec::new();
    let mut interaction_tools = Vec::new();
    let mut function_declarations = Vec::new();
    let mut seen_functions = hashbrown::HashSet::new();
    let mut seen_built_ins = hashbrown::HashSet::new();
    let mut uses_server_side_tools = false;
    let mut has_function_tools = false;

    for tool in definitions {
        if let Some(wire_type) = built_in_wire_type(tool.tool_type.as_str())
            && seen_built_ins.insert(wire_type)
        {
            uses_server_side_tools = true;
            if let Some(built_in_tool) = gemini_built_in_tool(tool) {
                generate_tools.push(built_in_tool);
            }
            if let Some(interaction_tool) = gemini_interaction_built_in_tool(tool)? {
                interaction_tools.push(interaction_tool);
            }
        }

        let Some(func) = tool.function.as_ref() else {
            continue;
        };
        has_function_tools = true;
        let name = func.name.clone();
        if !seen_functions.insert(name.clone()) {
            continue;
        }

        function_declarations.push(FunctionDeclaration {
            name,
            description: func.description.clone(),
            parameters: sanitize_function_parameters(func.parameters.clone()),
        });
    }

    function_declarations.sort_by(|left, right| left.name.cmp(&right.name));
    if !function_declarations.is_empty() {
        interaction_tools.extend(function_declarations.iter().map(|decl| {
            InteractionTool::function(decl.name.clone(), decl.description.clone(), decl.parameters.clone())
        }));
        generate_tools.push(Tool {
            function_declarations: Some(function_declarations),
            ..Tool::default()
        });
    }

    Ok(GeminiToolSpec {
        generate_tools: (!generate_tools.is_empty()).then_some(generate_tools),
        interaction_tools: (!interaction_tools.is_empty()).then_some(interaction_tools),
        uses_server_side_tools,
        has_function_tools,
    })
}

fn build_generation_config(provider: &GeminiProvider, request: &LLMRequest) -> GenerationConfig {
    let uses_latest = GeminiProvider::uses_latest_gemini_api(&request.model);
    let mut generation_config = GenerationConfig {
        max_output_tokens: request.max_tokens,
        temperature: if uses_latest { None } else { request.temperature },
        top_p: if uses_latest { None } else { request.top_p },
        top_k: if uses_latest { None } else { request.top_k },
        presence_penalty: request.presence_penalty,
        frequency_penalty: request.frequency_penalty,
        stop_sequences: request.stop_sequences.clone(),
        ..Default::default()
    };

    if let Some(format) = &request.output_format {
        generation_config.response_mime_type = Some("application/json".to_string());
        if format.is_object() {
            generation_config.response_schema = Some(format.clone());
        }
    }

    if let Some(effort) = request.reasoning_effort
        && provider.supports_reasoning_effort(&request.model)
    {
        // Single source of truth: the capability table lists the wire levels
        // each model accepts; unsupported levels fall back to the nearest
        // accepted one (high for medium/xhigh, low for minimal).
        let supported = GeminiProvider::supported_thinking_levels(&request.model);
        let thinking_level = match effort {
            // Persistent reasoning is native-OpenAI only; Gemini omits the
            // thinking config instead of guessing a level for it.
            ReasoningEffortLevel::Persistent => None,
            ReasoningEffortLevel::None | ReasoningEffortLevel::Unknown => Some("low"),
            ReasoningEffortLevel::Minimal => {
                if supported.contains(&"minimal") {
                    Some("minimal")
                } else {
                    // Gemini 3.8/3.7 Flash does not support `minimal` — fall back to `low` to avoid API error
                    Some("low")
                }
            }
            ReasoningEffortLevel::Low => Some("low"),
            ReasoningEffortLevel::Medium => {
                // Gemini 3 Flash, 4 Argon/Carbon, and 4 Neon/Hydrogen natively support medium;
                // Gemini 3 Pro and unknown models fall back to high.
                if supported.contains(&"medium") {
                    Some("medium")
                } else {
                    Some("high")
                }
            }
            ReasoningEffortLevel::High => Some("high"),
            ReasoningEffortLevel::XHigh | ReasoningEffortLevel::Max => {
                if supported.contains(&"xhigh") {
                    // Only Gemini 4 Neon/Hydrogen support the `xhigh` thinking level
                    Some("xhigh")
                } else {
                    Some("high")
                }
            }
        };

        if let Some(level) = thinking_level {
            generation_config.thinking_config = Some(ThinkingConfig { thinking_level: Some(level.to_string()) });
        }
    }

    generation_config
}

mod interactions;

#[cfg(test)]
mod preserved_parts_sync_tests;
