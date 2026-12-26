//! Bounded evaluator evidence formatting: tool-call records, verification
//! results, and string lists rendered into evaluator prompts.

use super::super::continuation::VerificationResult;
use crate::core::agent::task::Task;
use crate::llm::provider::{Message, MessageRole};

/// Retain bounded visible tool evidence without forwarding assistant reasoning
/// or treating an invocation alone as proof of successful execution.
pub(super) fn format_evaluator_tool_evidence(messages: &[Message], task: &Task) -> String {
    use vtcode_commons::formatting::truncate_byte_budget;
    use vtcode_commons::sanitizer::redact_secrets;

    let task_input = format!("Task: {}\nDescription: {}", task.title, task.description);
    let Some(start) = messages
        .iter()
        .rposition(|message| message.role == MessageRole::User && message.content.as_text() == task_input)
    else {
        return "(current task boundary not retained; no task-scoped tool evidence available)".into();
    };
    let messages = messages.get(start..).unwrap_or_default();
    let mut records = Vec::new();
    for (index, message) in messages
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, m)| m.role == MessageRole::Tool)
        .take(12)
    {
        let function = message.tool_call_id.as_deref().and_then(|id| {
            messages
                .get(..index)
                .unwrap_or_default()
                .iter()
                .rev()
                .filter_map(|m| m.tool_calls.as_deref())
                .flatten()
                .find(|call| call.id == id)
                .and_then(|call| call.function.as_ref())
        });
        let invocation = function.map_or_else(
            || "(no retained matching function call)".to_string(),
            |function| format!("{} {}", function.name, function.arguments),
        );
        let invocation = truncate_byte_budget(&redact_secrets(invocation), 512, " [truncated]");
        let output = truncate_byte_budget(&redact_secrets(message.content.as_text().into_owned()), 768, " [truncated]");
        records.push(format!("- Tool call: {invocation}\n  Tool result: {output}"));
    }
    if records.is_empty() {
        return "(no retained tool results; absence is not proof of nonexecution)".into();
    }
    records.reverse();
    truncate_byte_budget(&records.join("\n"), 16 * 1024, " [truncated]")
}

pub(super) fn format_string_list(items: &[String]) -> String {
    if items.is_empty() {
        "(none)".to_string()
    } else {
        format!("- {}", items.join("\n- "))
    }
}

/// Render the harness's final checks, then the agent's own checks that finished
/// after its last code change and were not repeated by the harness.
pub(super) fn format_verification_results(results: &[VerificationResult], agent_checks: &[(String, i64)]) -> String {
    let agent_checks = agent_checks
        .iter()
        .filter(|(command, _)| !results.iter().any(|result| result.command == *command))
        .map(|(command, exit_code)| {
            let status = if *exit_code == 0 { "PASS" } else { "FAIL" };
            format!("- [{status}] {command} (exit {exit_code}, run by the agent after its last code change)")
        });
    let lines: Vec<String> = results
        .iter()
        .map(|result| {
            let status = if result.success { "PASS" } else { "FAIL" };
            let exit_code = result.exit_code.map(|code| code.to_string()).unwrap_or_else(|| "?".to_string());
            if result.output.trim().is_empty() {
                format!("- [{status}] {} (exit {exit_code})", result.command)
            } else {
                format!(
                    "- [{status}] {} (exit {exit_code})\n  {}",
                    result.command,
                    result.output.trim().replace('\n', "\n  ")
                )
            }
        })
        .chain(agent_checks)
        .collect();
    if lines.is_empty() {
        "(no verification commands ran after the last code change)".to_string()
    } else {
        lines.join("\n")
    }
}
