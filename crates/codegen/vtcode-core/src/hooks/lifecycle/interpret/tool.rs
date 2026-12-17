use crate::config::HookCommandConfig;
use serde_json::Value;

use crate::hooks::lifecycle::types::{HookMessage, PostToolHookOutcome, PreToolHookDecision, PreToolHookOutcome};

use super::common::{
    HookCommandResult, allow_plain_success_stdout, extract_common_fields, handle_non_zero_exit, looks_like_json,
    matches_hook_event, parse_json_output, report_capture_failure, trimmed_non_empty,
};

/// Human-readable JSON value kind used in diagnostics for rejected
/// `updatedInput` payloads.
fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

pub(crate) fn interpret_pre_tool(
    command: &HookCommandConfig,
    result: &HookCommandResult,
    outcome: &mut PreToolHookOutcome,
    quiet_success_output: bool,
) {
    let capture_failed = report_capture_failure(command, result, &mut outcome.messages);
    if result.exit_code == Some(2)
        && let Some(reason) = trimmed_non_empty(&result.stderr)
    {
        outcome.decision = PreToolHookDecision::Deny;
        outcome.messages.push(HookMessage::error(reason));
        return;
    }

    if capture_failed {
        if matches!(outcome.decision, PreToolHookDecision::Continue) {
            outcome.decision = PreToolHookDecision::Deny;
            outcome.messages.push(HookMessage::error(format!(
                "Tool call blocked because hook `{}` did not complete",
                command.command
            )));
        }
        return;
    }

    if let Some(code) = result.exit_code {
        if code == 2 {
            outcome.messages.push(HookMessage::error(format!(
                "PreToolUse hook `{}` exited with code 2 without stderr feedback",
                command.command
            )));
            return;
        } else if code != 0 {
            // A failing process is not a trusted source for input rewrites or
            // decisions: surface the warning and ignore its output entirely.
            // Early return also preserves a rewrite made by an earlier hook.
            handle_non_zero_exit(command, result, code, &mut outcome.messages, true);
            return;
        }
    }

    if !result.stderr.trim().is_empty() {
        outcome.messages.push(HookMessage::warning(format!(
            "PreToolUse hook `{}` stderr: {}",
            command.command,
            result.stderr.trim()
        )));
    }

    if let Some(json) = parse_json_output(&result.stdout) {
        let common = extract_common_fields(&json, &mut outcome.messages);
        if let Some(false) = common.continue_decision {
            outcome.decision = PreToolHookDecision::Deny;
            if let Some(reason) = common.stop_reason.or(common.decision_reason) {
                outcome.messages.push(HookMessage::error(reason));
            }
            return;
        }

        if let Some(Value::Object(spec)) = common.hook_specific
            && matches_hook_event(&spec, "PreToolUse")
        {
            if let Some(decision) = spec.get("permissionDecision").and_then(|value| value.as_str()) {
                match decision {
                    "allow" => outcome.decision = PreToolHookDecision::Allow,
                    "deny" => outcome.decision = PreToolHookDecision::Deny,
                    "ask" => {
                        if matches!(outcome.decision, PreToolHookDecision::Continue) {
                            outcome.decision = PreToolHookDecision::Ask;
                        }
                    }
                    _ => {}
                }
            }

            if let Some(reason) = spec.get("permissionDecisionReason").and_then(|value| value.as_str())
                && !reason.trim().is_empty()
            {
                outcome.messages.push(HookMessage::info(reason.trim().to_owned()));
            }

            match spec.get("updatedInput") {
                Some(value) if value.is_object() => outcome.updated_input = Some(value.clone()),
                Some(value) if !value.is_null() => outcome.messages.push(HookMessage::warning(format!(
                    "PreToolUse hook `{}` returned non-object updatedInput ({}); ignoring rewrite",
                    command.command,
                    kind_of(value)
                ))),
                _ => {}
            }
        }

        if !common.suppress_stdout
            && allow_plain_success_stdout(result, quiet_success_output)
            && !result.stdout.trim().is_empty()
        {
            outcome.messages.push(HookMessage::info(result.stdout.trim().to_owned()));
        }
    } else if !result.stdout.trim().is_empty() {
        if looks_like_json(&result.stdout) {
            outcome.messages.push(HookMessage::error(format!(
                "PreToolUse hook `{}` returned invalid JSON output",
                command.command
            )));
        } else if allow_plain_success_stdout(result, quiet_success_output) {
            outcome.messages.push(HookMessage::info(result.stdout.trim().to_owned()));
        }
    }
}

pub(crate) fn interpret_post_tool(
    command: &HookCommandConfig,
    result: &HookCommandResult,
    outcome: &mut PostToolHookOutcome,
    quiet_success_output: bool,
) {
    let capture_failed = report_capture_failure(command, result, &mut outcome.messages);

    // Exit code 2 is the check-failed signal shared with PreToolUse and
    // UserPromptSubmit: stderr becomes a fallback block reason fed back to
    // the model. JSON on stdout is still interpreted below (as for every
    // other exit code); a JSON block reason, when present, replaces it.
    let mut blocked_by_exit_code_two = false;
    if let Some(code) = result.exit_code {
        if code == 2 {
            match trimmed_non_empty(&result.stderr) {
                Some(reason) => {
                    outcome.block_reason = Some(reason.clone());
                    outcome.messages.push(HookMessage::error(reason));
                    blocked_by_exit_code_two = true;
                }
                None => {
                    outcome.messages.push(HookMessage::error(format!(
                        "PostToolUse hook `{}` exited with code 2 without stderr feedback",
                        command.command
                    )));
                }
            }
        } else if code != 0 {
            handle_non_zero_exit(command, result, code, &mut outcome.messages, true);
        }
    }

    if !blocked_by_exit_code_two && !result.stderr.trim().is_empty() {
        outcome.messages.push(HookMessage::warning(format!(
            "PostToolUse hook `{}` stderr: {}",
            command.command,
            result.stderr.trim()
        )));
    }

    if capture_failed {
        return;
    }

    if let Some(json) = parse_json_output(&result.stdout) {
        let common = extract_common_fields(&json, &mut outcome.messages);
        if let Some(decision) = common.decision.as_deref()
            && decision.eq_ignore_ascii_case("block")
        {
            if let Some(reason) = common.decision_reason.clone().and_then(|reason| trimmed_non_empty(&reason)) {
                outcome.block_reason = Some(reason);
            } else {
                outcome.messages.push(HookMessage::error(format!(
                    "PostToolUse hook `{}` returned decision=block without a non-empty reason",
                    command.command
                )));
            }
        }

        if let Some(Value::Object(spec)) = common.hook_specific
            && matches_hook_event(&spec, "PostToolUse")
            && let Some(additional) = spec.get("additionalContext").and_then(|value| value.as_str())
            && !additional.trim().is_empty()
        {
            outcome.additional_context.push(additional.trim().to_owned());
        }

        if !common.suppress_stdout
            && let Some(text) = json.get("additional_context").and_then(|value| value.as_str())
            && !text.trim().is_empty()
        {
            outcome.additional_context.push(text.trim().to_owned());
        }
    } else if !result.stdout.trim().is_empty() {
        if looks_like_json(&result.stdout) {
            outcome.messages.push(HookMessage::error(format!(
                "PostToolUse hook `{}` returned invalid JSON output",
                command.command
            )));
        } else if allow_plain_success_stdout(result, quiet_success_output) {
            outcome.messages.push(HookMessage::info(result.stdout.trim().to_owned()));
        }
    }
}
