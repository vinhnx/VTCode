use serde_json::Value;

use crate::config::HookCommandConfig;
use crate::hooks::lifecycle::types::{HookMessage, StopHookOutcome};

use super::common::{
    HookCommandResult, allow_plain_success_stdout, extract_common_fields, handle_non_zero_exit, looks_like_json,
    matches_hook_event, parse_json_output, report_capture_failure, trimmed_non_empty,
};

pub(crate) fn interpret_stop(
    command: &HookCommandConfig,
    result: &HookCommandResult,
    outcome: &mut StopHookOutcome,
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
                        "Stop hook `{}` exited with code 2 without stderr feedback",
                        command.command
                    )));
                }
            }
        } else if code != 0 {
            handle_non_zero_exit(command, result, code, &mut outcome.messages, true);
        }
    }

    if !blocked_by_exit_code_two && let Some(stderr) = trimmed_non_empty(&result.stderr) {
        outcome
            .messages
            .push(HookMessage::warning(format!("Stop hook `{}` stderr: {}", command.command, stderr)));
    }

    if capture_failed {
        return;
    }

    let Some(json) = parse_json_output(&result.stdout) else {
        if !result.stdout.trim().is_empty() {
            if looks_like_json(&result.stdout) {
                outcome
                    .messages
                    .push(HookMessage::error(format!("Stop hook `{}` returned invalid JSON output", command.command)));
            } else if allow_plain_success_stdout(result, quiet_success_output) {
                outcome.messages.push(HookMessage::info(result.stdout.trim().to_owned()));
            }
        }
        return;
    };

    let common = extract_common_fields(&json, &mut outcome.messages);
    // A JSON block without a reason keeps any exit-2 fallback reason above;
    // a JSON reason replaces it.
    if let Some(decision) = common.decision.as_deref()
        && decision.eq_ignore_ascii_case("block")
    {
        if let Some(reason) = common.decision_reason.and_then(|reason| trimmed_non_empty(&reason)) {
            outcome.block_reason = Some(reason);
        }
        return;
    }

    if let Some(false) = common.continue_decision {
        if let Some(reason) = common.stop_reason.and_then(|reason| trimmed_non_empty(&reason)) {
            outcome.block_reason = Some(reason);
        }
        return;
    }

    if let Some(Value::Object(spec)) = common.hook_specific
        && matches_hook_event(&spec, "Stop")
    {
        if let Some(decision) = spec.get("decision").and_then(Value::as_str)
            && decision.eq_ignore_ascii_case("block")
        {
            if let Some(reason) = spec.get("reason").and_then(Value::as_str).and_then(trimmed_non_empty) {
                outcome.block_reason = Some(reason);
            }
        } else if spec.get("continue").and_then(Value::as_bool) == Some(false)
            && let Some(reason) = spec.get("stopReason").and_then(Value::as_str).and_then(trimmed_non_empty)
        {
            outcome.block_reason = Some(reason);
        }
    }
}
