use serde_json::Value;
use std::fmt::Write;
use std::sync::{Arc, LazyLock};
use vtcode_core::config::constants::tools as tool_names;
use vtcode_core::llm::provider as uni;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReplyKind {
    Immediate,
}

struct DirectToolCompletion<'a> {
    tool_call: &'a uni::ToolCall,
    payload: Option<Value>,
}

fn completion_base_text(history: &[uni::Message], reply_kind: ReplyKind) -> Option<(String, DirectToolCompletion<'_>)> {
    let completion = latest_direct_tool_completion(history)?;
    if completion.has_pending_follow_up() {
        return None;
    }

    let status = completion.status_text(reply_kind);
    let mut sections = Vec::with_capacity(2);
    sections.push(status);
    if let Some(observation) = completion.output_observation() {
        sections.push(observation);
    }

    Some((sections.join("\n\n"), completion))
}

/// Synchronous variant used by tests to verify fallback next-step logic.
#[cfg(test)]
fn completion_reply_text(history: &[uni::Message], reply_kind: ReplyKind) -> Option<String> {
    let (base, completion) = completion_base_text(history, reply_kind)?;
    let next_steps = completion.fallback_next_steps();
    Some(append_next_steps(&base, &next_steps))
}

/// Generate a completion reply with LLM-powered contextual suggestions.
///
/// Falls back to hardcoded suggestions if the LLM call fails or returns empty.
pub(crate) async fn generate_completion_reply_with_suggestions(
    history: &[uni::Message],
    reply_kind: ReplyKind,
    provider: &dyn uni::LLMProvider,
    model: &str,
) -> Option<String> {
    let (base, completion) = completion_base_text(history, reply_kind)?;

    // Immediate direct-command completions are on the interactive hot path.
    // Use deterministic fallback suggestions to avoid an extra LLM round-trip
    // after the command has already finished rendering.
    if reply_kind == ReplyKind::Immediate {
        return Some(append_next_steps(&base, &completion.fallback_next_steps()));
    }

    let label = completion.label();
    let exit_code = completion.exit_code();
    let has_error = completion.has_error();
    let output_snippet = completion.output_snippet();

    let llm_steps =
        generate_suggestions_via_llm(provider, model, &label, exit_code, has_error, output_snippet.as_deref()).await;

    let steps = if llm_steps.is_empty() {
        completion.fallback_next_steps()
    } else {
        llm_steps
    };
    Some(append_next_steps(&base, &steps))
}

fn append_next_steps(base: &str, next_steps: &[String]) -> String {
    if next_steps.is_empty() {
        return base.to_string();
    }
    let mut out = String::with_capacity(base.len() + 32 + next_steps.iter().map(|s| s.len() + 4).sum::<usize>());
    out.push_str(base);
    out.push_str("\n\nSuggested next steps:");
    for step in next_steps {
        out.push_str("\n- ");
        out.push_str(step);
    }
    out
}

static SUGGESTION_SYSTEM_PROMPT: LazyLock<Arc<str>> = LazyLock::new(|| {
    Arc::from(
        "You are a concise coding assistant. Given information about a tool execution result, \
         suggest 2-4 short, actionable next steps the user should take. \
         Each step should be one sentence. Use backticks for commands. \
         Return ONLY the bullet points, one per line, no numbering, no dashes, no extra text.",
    )
});

async fn generate_suggestions_via_llm(
    provider: &dyn uni::LLMProvider,
    model: &str,
    tool_label: &str,
    exit_code: Option<i64>,
    has_error: bool,
    output_snippet: Option<&str>,
) -> Vec<String> {
    let mut user_msg = String::with_capacity(128);
    let _ = write!(user_msg, "Tool/command: `{tool_label}`\nResult: ");
    if has_error {
        user_msg.push_str("failed with an error");
    } else {
        match exit_code {
            Some(0) => user_msg.push_str("completed successfully (exit code 0)"),
            Some(code) => {
                let _ = write!(user_msg, "completed with exit code {code}");
            }
            None => user_msg.push_str("completed"),
        }
    }
    if let Some(snippet) = output_snippet {
        let _ = write!(user_msg, "\nOutput (truncated):\n```\n{snippet}\n```");
    }

    let mut request = uni::LLMRequest {
        messages: Arc::new(vec![uni::Message::user(user_msg)]),
        system_prompt: Some(Arc::clone(&SUGGESTION_SYSTEM_PROMPT)),
        model: model.to_string(),
        max_tokens: Some(256),
        temperature: Some(0.3),
        tool_choice: Some(uni::ToolChoice::None),
        ..Default::default()
    };

    // Sampling is per-route: Anthropic Messages rejects it outright, so the
    // shared auxiliary budget resolves the wire-safe values for this model.
    request.set_auxiliary_output_budget(provider, 256);
    let response = match provider.generate_auxiliary(request).await {
        Ok(resp) => resp,
        Err(err) => {
            tracing::debug!(error = %err, "LLM suggestion generation failed; using fallback");
            return Vec::new();
        }
    };

    parse_suggestion_lines(response.content.as_deref().unwrap_or_default())
}

fn parse_suggestion_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| {
            line.trim()
                .trim_start_matches('-')
                .trim_start_matches('•')
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .trim_start_matches('.')
                .trim()
                .to_string()
        })
        .filter(|line| !line.is_empty())
        .take(4)
        .collect()
}

fn latest_direct_tool_completion(history: &[uni::Message]) -> Option<DirectToolCompletion<'_>> {
    for (index, tool_message) in history.iter().enumerate().rev() {
        if !tool_message.is_tool_response() {
            continue;
        }

        let Some(tool_call_id) = tool_message.tool_call_id.as_deref().filter(|id| id.starts_with("direct_")) else {
            continue;
        };
        let Some(assistant_message) = index.checked_sub(1).and_then(|prev| history.get(prev)) else {
            continue;
        };
        let Some(tool_call) = assistant_message
            .get_tool_calls()
            .and_then(|calls| calls.iter().find(|call| call.id == tool_call_id))
        else {
            continue;
        };

        return Some(DirectToolCompletion {
            tool_call,
            payload: serde_json::from_str(tool_message.get_text_content().as_ref()).ok(),
        });
    }

    None
}

/// Command-run tools that can hand a live `run-*` session back to the caller.
///
/// Direct user input (`run ...`, `!cmd`) dispatches `exec_command`, while
/// model-authored direct calls still use the canonical `unified_exec` family.
/// Matching only one of them stranded yielded direct commands in the old turn.
fn is_command_run_tool_name(name: &str) -> bool {
    vtcode_core::tools::tool_intent::is_command_run_tool(name)
        || matches!(name, tool_names::UNIFIED_EXEC | tool_names::LEGACY_UNIFIED_EXEC)
}

pub(crate) fn latest_direct_background_completion_identity(history: &[uni::Message]) -> Option<String> {
    let completion = latest_direct_tool_completion(history)?;
    if completion.has_error() {
        return None;
    }
    let function = completion.tool_call.function.as_ref()?;
    let payload = completion.payload.as_ref()?;
    match function.name.as_str() {
        name if is_command_run_tool_name(name) => completion
            .running_session_id()
            .map(|session_id| format!("exec:{session_id}:{session_id}")),
        tool_names::SPAWN_BACKGROUND_SUBPROCESS => payload
            .get("id")
            .and_then(Value::as_str)
            .zip(payload.get("exec_session_id").and_then(Value::as_str))
            .map(|(task_id, exec_session_id)| format!("{task_id}:{exec_session_id}")),
        _ => None,
    }
}

impl DirectToolCompletion<'_> {
    fn is_spawn_tool(&self) -> bool {
        self.tool_call.function.as_ref().is_some_and(|function| {
            matches!(function.name.as_str(), tool_names::SPAWN_AGENT | tool_names::SPAWN_BACKGROUND_SUBPROCESS)
        })
    }

    fn is_background_spawn_tool(&self) -> bool {
        self.tool_call
            .function
            .as_ref()
            .is_some_and(|function| function.name == tool_names::SPAWN_BACKGROUND_SUBPROCESS)
    }

    fn label(&self) -> String {
        let Some(function) = self.tool_call.function.as_ref() else {
            return "previous direct tool call".to_string();
        };

        let args = serde_json::from_str::<Value>(&function.arguments).ok();
        match function.name.as_str() {
            tool_names::SPAWN_AGENT | tool_names::SPAWN_BACKGROUND_SUBPROCESS => self
                .payload
                .as_ref()
                .and_then(|value| value.get("agent_name"))
                .and_then(Value::as_str)
                .or_else(|| args.as_ref().and_then(|value| value.get("agent_type")).and_then(Value::as_str))
                .map(|agent| format!("{agent} subagent"))
                .unwrap_or_else(|| function.name.clone()),
            name if is_command_run_tool_name(name) => args
                .as_ref()
                .and_then(|args| {
                    let action = args.get("action").and_then(Value::as_str);
                    (action.is_none() || action == Some("run"))
                        .then(|| args.get("command").and_then(Value::as_str))
                        .flatten()
                })
                .map(str::to_string)
                .unwrap_or_else(|| "previous direct command".to_string()),
            tool_names::UNIFIED_FILE => args
                .as_ref()
                .and_then(|args| {
                    (args.get("action").and_then(Value::as_str) == Some("read"))
                        .then(|| args.get("path").and_then(Value::as_str))
                        .flatten()
                })
                .map(|path| format!("read {path}"))
                .unwrap_or_else(|| function.name.clone()),
            _ => function.name.clone(),
        }
    }

    fn exit_code(&self) -> Option<i64> {
        self.payload
            .as_ref()
            .and_then(|value| value.get("exit_code"))
            .and_then(Value::as_i64)
    }

    /// Session id of a command that yielded (or was launched in the
    /// background) without a terminal exit code.
    fn running_session_id(&self) -> Option<&str> {
        let payload = self.payload.as_ref()?;
        if self.has_error() || payload.get("exit_code").is_some() {
            return None;
        }
        let session_id = payload.get("session_id")?.as_str()?;
        if session_id.trim().is_empty() {
            return None;
        }
        let background = payload.get("background").and_then(Value::as_bool).unwrap_or(false);
        let yielded = payload
            .get("lifecycle_state")
            .and_then(Value::as_str)
            .is_some_and(|state| state == "running")
            || payload.get("next_continue_args").is_some()
            || payload.get("next_wait_args").is_some();
        (background || yielded).then_some(session_id)
    }

    fn error_message(&self) -> Option<String> {
        let error = self.payload.as_ref()?.get("error")?;
        match error {
            Value::String(text) => {
                let trimmed = text.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }
            Value::Object(object) => ["message", "error_summary", "original_error"]
                .iter()
                .filter_map(|key| object.get(*key))
                .find_map(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string),
            _ => None,
        }
    }

    fn has_error(&self) -> bool {
        self.error_message().is_some()
    }

    fn has_pending_follow_up(&self) -> bool {
        // A detached command still gets one concise status reply; its live
        // progress and terminal result arrive on the canonical event stream.
        self.running_session_id().is_none()
            && self.payload.as_ref().is_some_and(|payload| {
                payload.get("next_continue_args").is_some() || payload.get("next_read_args").is_some()
            })
    }

    fn status_text(&self, reply_kind: ReplyKind) -> String {
        let label = self.label();
        let is_spawn_tool = self.is_spawn_tool();
        let is_background_subagent = self
            .payload
            .as_ref()
            .and_then(|value| value.get("background"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || self.is_background_spawn_tool();
        if self.has_error() {
            if is_spawn_tool {
                return match reply_kind {
                    ReplyKind::Immediate => format!("`{label}` failed to start."),
                };
            }
            return match reply_kind {
                ReplyKind::Immediate => format!("`{label}` completed with an error."),
            };
        }
        if is_spawn_tool {
            let started = if is_background_subagent {
                "started in the background"
            } else {
                "started"
            };
            return match reply_kind {
                ReplyKind::Immediate => format!("`{label}` {started}."),
            };
        }
        if let Some(session_id) = self.running_session_id() {
            return match reply_kind {
                ReplyKind::Immediate => {
                    format!("`{label}` is still running in the background (session `{session_id}`).")
                }
            };
        }
        match self.exit_code() {
            Some(0) => match reply_kind {
                ReplyKind::Immediate => format!("`{label}` completed successfully (exit code 0)."),
            },
            Some(code) => match reply_kind {
                ReplyKind::Immediate => format!("`{label}` completed with exit code {code}."),
            },
            None => match reply_kind {
                ReplyKind::Immediate => format!("`{label}` completed."),
            },
        }
    }

    fn output_observation(&self) -> Option<String> {
        let payload = self.payload.as_ref()?;
        if self.has_error() {
            if self.is_spawn_tool() {
                return Some("The subagent did not start. Failure details are shown above.".to_string());
            }
            return Some("Failure details are shown above.".to_string());
        }
        if self.is_spawn_tool() {
            let background =
                payload.get("background").and_then(Value::as_bool).unwrap_or(false) || self.is_background_spawn_tool();
            return Some(if background {
                "The subagent is running without blocking this turn. Use `/agent` to inspect or continue it."
                    .to_string()
            } else {
                "The subagent was started. Use `/agent` to inspect or continue it.".to_string()
            });
        }
        if self.running_session_id().is_some() {
            return Some(
                "The command is still running; its card keeps updating with new output. Use `next_wait_args` to block until it exits."
                    .to_string(),
            );
        }
        let has_output = ["output", "stdout", "content"]
            .iter()
            .filter_map(|key| payload.get(*key))
            .any(|value| value.as_str().is_some_and(|text| !text.trim().is_empty()));
        if has_output {
            return Some("Command output is shown above.".to_string());
        }

        let has_error_output = payload
            .get("stderr")
            .and_then(Value::as_str)
            .is_some_and(|text| !text.trim().is_empty());
        if has_error_output {
            return Some("Error output is shown above.".to_string());
        }

        Some("No terminal output was produced.".to_string())
    }

    fn output_snippet(&self) -> Option<String> {
        if let Some(error_message) = self.error_message() {
            return Some(error_message);
        }
        let payload = self.payload.as_ref()?;
        for key in ["output", "stdout", "content", "stderr"] {
            if let Some(text) = payload.get(key).and_then(Value::as_str) {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let truncated: String = trimmed.chars().take(500).collect();
                    return Some(truncated);
                }
            }
        }
        None
    }

    fn fallback_next_steps(&self) -> Vec<String> {
        let Some(function) = self.tool_call.function.as_ref() else {
            return Vec::new();
        };

        if let Some(next_action) = self
            .payload
            .as_ref()
            .and_then(|value| value.get("next_action"))
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
        {
            return vec![
                next_action.to_string(),
                "Ask me to inspect the result and handle the next step.".to_string(),
            ];
        }

        let args = serde_json::from_str::<Value>(&function.arguments).ok();
        match function.name.as_str() {
            name if is_command_run_tool_name(name) && self.running_session_id().is_some() => vec![
                "Call `write_stdin` with the `next_wait_args` from the command result to wait for it to exit."
                    .to_string(),
                "Ask me to check its progress again later.".to_string(),
            ],
            name if is_command_run_tool_name(name) => {
                let command = args
                    .as_ref()
                    .and_then(|value| value.get("command"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|command| !command.is_empty());
                match command {
                    Some("cargo fmt") => vec![
                        "Verify the build with `cargo check`.".to_string(),
                        "Run tests with `cargo nextest run`.".to_string(),
                        "Check lint warnings with `cargo clippy --workspace --all-targets -- -D warnings`.".to_string(),
                    ],
                    Some(command) if command.starts_with("cargo check") => vec![
                        "Run tests with `cargo nextest run`.".to_string(),
                        "Check lint warnings with `cargo clippy --workspace --all-targets -- -D warnings`.".to_string(),
                    ],
                    Some(command) if command.starts_with("cargo nextest") || command.starts_with("cargo test") => {
                        vec![
                            "Check lint warnings with `cargo clippy --workspace --all-targets -- -D warnings`."
                                .to_string(),
                            "Ask me to investigate any failing tests or summarize the output.".to_string(),
                        ]
                    }
                    Some(_) => vec![
                        "Run the next verification or follow-up command.".to_string(),
                        "Ask me to inspect or act on the output above.".to_string(),
                    ],
                    None => Vec::new(),
                }
            }
            tool_names::SPAWN_AGENT | tool_names::SPAWN_BACKGROUND_SUBPROCESS => {
                if self.has_error() {
                    if self
                        .error_message()
                        .as_deref()
                        .is_some_and(|message| message.contains("Background subagents are disabled by configuration"))
                    {
                        return vec![
                            "Enable `[subagents.background] enabled = true` to use managed background subprocesses."
                                .to_string(),
                            "Ask me to launch the subagent in the foreground instead.".to_string(),
                        ];
                    }
                    if self
                        .payload
                        .as_ref()
                        .and_then(|value| value.get("fallback_tool"))
                        .and_then(Value::as_str)
                        == Some(tool_names::SPAWN_BACKGROUND_SUBPROCESS)
                    {
                        return vec![
                            "Retry the subagent with `spawn_background_subprocess`.".to_string(),
                            "Ask me to inspect or patch the direct subagent launch path.".to_string(),
                        ];
                    }
                    vec![
                        "Retry the subagent with a supported model or provider configuration.".to_string(),
                        "Ask me to inspect the spawn error and patch the underlying model handling.".to_string(),
                    ]
                } else {
                    vec![
                        "Use `/agent` to inspect or continue the delegated run.".to_string(),
                        "Ask me to review its output or queue follow-up work.".to_string(),
                    ]
                }
            }
            tool_names::UNIFIED_FILE => {
                vec!["Ask me to summarize the file contents or make a targeted edit.".to_string()]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
