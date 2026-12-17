use serde_json::Value;

use crate::config::HookCommandConfig;

use crate::hooks::lifecycle::types::{HookMessage, HookMessageLevel};

pub(crate) struct HookCommandResult {
    pub(crate) exit_code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) capture_failure: Option<HookCaptureFailure>,
}

pub(crate) enum HookCaptureFailure {
    ExecutionTimeout(u64),
    StdoutTimeout,
    StdoutRead(std::io::Error),
}

pub(crate) fn parse_json_output(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }

    serde_json::from_str(trimmed).ok()
}

pub(crate) fn looks_like_json(stdout: &str) -> bool {
    let trimmed = stdout.trim_start();
    trimmed.starts_with('{') || trimmed.starts_with('[')
}

pub(crate) fn trimmed_non_empty(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Upper bound for a block reason fed back to the model. Hook stderr is
/// captured unbounded; without a cap a verbose failing hook would inject
/// megabytes into history after every tool call (or turn).
pub(crate) const MAX_BLOCK_REASON_CHARS: usize = 8_000;

pub(crate) fn cap_block_reason(reason: &str) -> String {
    if reason.chars().count() <= MAX_BLOCK_REASON_CHARS {
        return reason.to_owned();
    }
    let mut capped: String = reason.chars().take(MAX_BLOCK_REASON_CHARS).collect();
    capped.push_str("\n...(truncated)");
    capped
}

pub(crate) fn allow_plain_success_stdout(result: &HookCommandResult, quiet_success_output: bool) -> bool {
    if !quiet_success_output {
        return true;
    }

    !matches!(result.exit_code, None | Some(0))
}

pub(crate) struct CommonJsonFields {
    pub(super) continue_decision: Option<bool>,
    pub(super) stop_reason: Option<String>,
    pub(super) suppress_stdout: bool,
    pub(super) decision: Option<String>,
    pub(super) decision_reason: Option<String>,
    pub(super) hook_specific: Option<Value>,
}

pub(crate) fn extract_common_fields(json: &Value, messages: &mut Vec<HookMessage>) -> CommonJsonFields {
    if let Some(system_message) = json
        .get("systemMessage")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        messages.push(HookMessage::info(system_message.to_owned()));
    }

    CommonJsonFields {
        continue_decision: json.get("continue").and_then(|value| value.as_bool()),
        stop_reason: json
            .get("stopReason")
            .and_then(|value| value.as_str())
            .map(|value| value.to_owned()),
        suppress_stdout: json.get("suppressOutput").and_then(|value| value.as_bool()).unwrap_or(false),
        decision: json
            .get("decision")
            .and_then(|value| value.as_str())
            .map(|value| value.to_owned()),
        decision_reason: json
            .get("reason")
            .and_then(|value| value.as_str())
            .map(|value| value.to_owned()),
        hook_specific: json.get("hookSpecificOutput").cloned(),
    }
}

pub(crate) fn matches_hook_event(spec: &serde_json::Map<String, Value>, event_name: &str) -> bool {
    match spec.get("hookEventName").and_then(|value| value.as_str()) {
        Some(name) => name.eq_ignore_ascii_case(event_name),
        None => true,
    }
}

pub(crate) fn report_capture_failure(
    command: &HookCommandConfig,
    result: &HookCommandResult,
    messages: &mut Vec<HookMessage>,
) -> bool {
    let Some(failure) = &result.capture_failure else {
        return false;
    };
    let reason = match failure {
        HookCaptureFailure::ExecutionTimeout(seconds) => format!("timed out after {seconds}s"),
        HookCaptureFailure::StdoutTimeout => "timed out waiting for complete stdout after exit".to_owned(),
        HookCaptureFailure::StdoutRead(error) => format!("could not read complete stdout: {error}"),
    };
    messages.push(HookMessage::error(format!("Hook `{}` {reason}", command.command)));
    true
}

pub(crate) fn handle_non_zero_exit(
    command: &HookCommandConfig,
    result: &HookCommandResult,
    code: i32,
    messages: &mut Vec<HookMessage>,
    warn: bool,
) {
    let level = if warn {
        HookMessageLevel::Warning
    } else {
        HookMessageLevel::Error
    };

    let text = if result.stderr.trim().is_empty() {
        format!("Hook `{}` exited with status {code}", command.command)
    } else {
        format!("Hook `{}` exited with status {code}: {}", command.command, result.stderr.trim())
    };

    messages.push(HookMessage { level, text });
}
