//! Turns the exit status and output of one hook process into a [`HookReply`].

use serde_json::{Map, Value};

use super::compiled::{CompiledHook, HookEvent};
use super::types::{HookMessage, HookMessageLevel};

pub(super) struct HookCommandResult {
    pub(super) exit_code: Option<i32>,
    pub(super) stdout: String,
    pub(super) stderr: String,
    pub(super) capture_failure: Option<HookCaptureFailure>,
}

pub(super) enum HookCaptureFailure {
    ExecutionTimeout(u64),
    StdoutTimeout,
    StdoutRead(std::io::Error),
}

#[derive(Default)]
pub(super) struct HookReply {
    pub(super) verdict: HookVerdict,
    /// Text the hook adds to the conversation.
    pub(super) context: Vec<String>,
    /// `hookSpecificOutput`, when it is meant for this event.
    pub(super) specific: Map<String, Value>,
}

#[derive(Default)]
pub(super) enum HookVerdict {
    #[default]
    Accepted,
    /// The hook asked to stop, with the reason it gave.
    Refused(Option<String>),
    /// The hook timed out or its output was cut off.
    Incomplete,
}

/// Upper bound for a block reason fed back to the model. Hook stderr is
/// captured unbounded; without a cap a verbose failing hook would inject
/// megabytes into history after every tool call (or turn).
const MAX_BLOCK_REASON_CHARS: usize = 8_000;

pub(super) fn cap_block_reason(reason: String) -> String {
    match reason.char_indices().nth(MAX_BLOCK_REASON_CHARS) {
        Some((end, _)) => format!("{}\n...(truncated)", &reason[..end]),
        None => reason,
    }
}

pub(super) fn text_field(object: &Map<String, Value>, key: &str) -> Option<String> {
    let text = object.get(key)?.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub(super) fn read_reply(
    hook: &CompiledHook,
    result: &HookCommandResult,
    quiet_success_output: bool,
    messages: &mut Vec<HookMessage>,
) -> HookReply {
    let event = hook.event;
    let name = event.name();
    let command = &hook.preview.command;
    let stderr = result.stderr.trim();
    // A failing advisory hook has no other way to show that it failed.
    let level = if event.exit_two_refuses() || event == HookEvent::PermissionRequest {
        HookMessageLevel::Warning
    } else {
        HookMessageLevel::Error
    };

    if let Some(failure) = &result.capture_failure {
        let reason = match failure {
            HookCaptureFailure::ExecutionTimeout(seconds) => format!("timed out after {seconds}s"),
            HookCaptureFailure::StdoutTimeout => "timed out waiting for complete stdout after exit".to_owned(),
            HookCaptureFailure::StdoutRead(error) => format!("could not read complete stdout: {error}"),
        };
        messages.push(HookMessage::error(format!("Hook `{command}` {reason}")));
    }

    let mut reply = HookReply::default();
    let failed = result.exit_code != Some(0);
    match result.exit_code {
        Some(2) if event.exit_two_refuses() => {
            if stderr.is_empty() {
                messages.push(HookMessage::error(format!(
                    "{name} hook `{command}` exited with code 2 without stderr feedback"
                )));
            } else {
                messages.push(HookMessage::error(stderr));
                reply.verdict = HookVerdict::Refused(Some(stderr.to_owned()));
            }
        }
        exit_code if failed && result.capture_failure.is_none() => {
            let status = exit_code
                .map_or_else(|| "was terminated by a signal".to_owned(), |code| format!("exited with status {code}"));
            let detail = if stderr.is_empty() {
                String::new()
            } else {
                format!(": {stderr}")
            };
            messages.push(HookMessage {
                level,
                text: format!("Hook `{command}` {status}{detail}"),
            });
        }
        _ if !stderr.is_empty() => {
            messages.push(HookMessage {
                level,
                text: format!("{name} hook `{command}` stderr: {stderr}"),
            });
        }
        _ => {}
    }

    if result.capture_failure.is_some() {
        if matches!(reply.verdict, HookVerdict::Accepted) {
            reply.verdict = HookVerdict::Incomplete;
        }
        return reply;
    }
    // A failing process is not a trusted source for input rewrites or decisions.
    if failed && matches!(event, HookEvent::PreToolUse | HookEvent::PermissionRequest) {
        return reply;
    }

    let stdout = result.stdout.trim();
    if stdout.is_empty() {
        return reply;
    }
    match serde_json::from_str(stdout) {
        Ok(Value::Object(json)) => read_json(hook, json, &mut reply, messages),
        Ok(_) => {}
        Err(_) if stdout.starts_with(['{', '[']) => {
            messages.push(HookMessage::error(format!("{name} hook `{command}` returned invalid JSON output")));
        }
        Err(_) if quiet_success_output && !failed => {}
        Err(_) if event.stdout_is_context() => reply.context.push(stdout.to_owned()),
        Err(_) => messages.push(HookMessage::info(stdout)),
    }
    reply
}

fn read_json(
    hook: &CompiledHook,
    mut json: Map<String, Value>,
    reply: &mut HookReply,
    messages: &mut Vec<HookMessage>,
) {
    let event = hook.event;
    if let Some(text) = text_field(&json, "systemMessage") {
        messages.push(HookMessage::info(text));
    }

    if let Some(Value::Object(specific)) = json.remove("hookSpecificOutput")
        && specific
            .get("hookEventName")
            .and_then(Value::as_str)
            .is_none_or(|name| name.eq_ignore_ascii_case(event.name()))
    {
        reply.specific = specific;
    }

    if let Some(value) = reply.specific.get("additionalContext") {
        push_context(&mut reply.context, value);
    }
    if json.get("suppressOutput").and_then(Value::as_bool) != Some(true)
        && let Some(value) = json.get("additional_context")
    {
        push_context(&mut reply.context, value);
    }

    let refusal = match event {
        // Either field refuses, so a reason in one makes up for the other.
        HookEvent::UserPromptSubmit => block(&json)
            .filter(|(_, reason)| reason.is_some())
            .or_else(|| halt(&json))
            .or_else(|| block(&json)),
        HookEvent::PreToolUse => halt(&json),
        HookEvent::PostToolUse => block(&json),
        HookEvent::Stop => block(&json)
            .or_else(|| halt(&json))
            .or_else(|| block(&reply.specific))
            .or_else(|| halt(&reply.specific)),
        _ => None,
    };
    match refusal {
        None => {}
        Some((_, Some(reason))) => {
            if matches!(event, HookEvent::UserPromptSubmit | HookEvent::PreToolUse) {
                messages.push(HookMessage::error(reason.clone()));
            }
            reply.verdict = HookVerdict::Refused(Some(reason));
        }
        // The stderr reason of exit code 2 stands.
        Some((_, None)) if matches!(reply.verdict, HookVerdict::Refused(_)) => {}
        Some((field, None)) => {
            messages.push(HookMessage::error(format!(
                "{} hook `{}` returned {field} without a non-empty reason",
                event.name(),
                hook.preview.command
            )));
            reply.verdict = HookVerdict::Refused(None);
        }
    }
}

/// The JSON field that refuses, with the reason the hook gave.
type Refusal = (&'static str, Option<String>);

fn block(json: &Map<String, Value>) -> Option<Refusal> {
    let decision = json.get("decision")?.as_str()?;
    decision
        .eq_ignore_ascii_case("block")
        .then(|| ("decision=block", text_field(json, "reason")))
}

fn halt(json: &Map<String, Value>) -> Option<Refusal> {
    (json.get("continue")?.as_bool() == Some(false))
        .then(|| ("continue=false", text_field(json, "stopReason").or_else(|| text_field(json, "reason"))))
}

fn push_context(context: &mut Vec<String>, value: &Value) {
    match value {
        Value::String(text) if !text.trim().is_empty() => context.push(text.trim().to_owned()),
        Value::Array(values) => {
            for value in values {
                push_context(context, value);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{HookCommandConfig, HookGroupConfig, LifecycleHooksConfig};

    #[test]
    fn incomplete_stdout_does_not_override_exit_two_and_stderr() {
        let group = vec![HookGroupConfig {
            matcher: None,
            hooks: vec![HookCommandConfig { command: "fixture".into(), ..Default::default() }],
        }];
        let hooks = super::super::compiled::compile_hooks(&LifecycleHooksConfig {
            user_prompt_submit: group.clone(),
            pre_tool_use: group,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(hooks.len(), 2);
        for hook in &hooks {
            let result = HookCommandResult {
                exit_code: Some(2),
                capture_failure: Some(HookCaptureFailure::StdoutTimeout),
                stdout: "incomplete".into(),
                stderr: "Denied by the hook".into(),
            };
            let mut messages = Vec::new();
            let reply = read_reply(hook, &result, false, &mut messages);
            assert!(matches!(reply.verdict, HookVerdict::Refused(Some(reason)) if reason == "Denied by the hook"));
            assert!(messages.iter().any(|message| message.text == "Denied by the hook"));
        }
    }
}
