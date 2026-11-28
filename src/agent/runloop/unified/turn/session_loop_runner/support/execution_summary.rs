//! Execution-summary classification after an approved plan runs:
//! checklist review-only detection, pending items, and blocker extraction.

use super::*;

pub(in crate::agent::runloop::unified::turn::session_loop::session_loop_impl::session_loop_runner) fn latest_assistant_result_text(
    messages: &[vtcode_core::llm::provider::Message],
) -> Option<String> {
    messages.iter().rev().find_map(|message| {
        if message.role != MessageRole::Assistant
            || message.tool_calls.is_some()
            || message.phase == Some(AssistantPhase::Commentary)
        {
            return None;
        }

        let text = message.content.as_text();
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::agent::runloop::unified::turn::session_loop::session_loop_impl::session_loop_runner) enum ExecutionSummaryStatus
{
    Completed,
    Blocked,
    Failed,
}

impl ExecutionSummaryStatus {
    pub(in crate::agent::runloop::unified::turn::session_loop::session_loop_impl::session_loop_runner) const fn as_str(
        self,
    ) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::agent::runloop::unified::turn::session_loop::session_loop_impl::session_loop_runner) struct ExecutionSummary
{
    pub(in crate::agent::runloop::unified::turn::session_loop::session_loop_impl::session_loop_runner) status:
        ExecutionSummaryStatus,
    pub(in crate::agent::runloop::unified::turn::session_loop::session_loop_impl::session_loop_runner) blocker:
        Option<String>,
}

pub(in crate::agent::runloop::unified::turn::session_loop::session_loop_impl::session_loop_runner) fn classify_execution_summary(
    result: &TurnLoopResult,
    final_response_was_fallback: bool,
    checklist: Option<&serde_json::Value>,
    changed_files: bool,
) -> ExecutionSummaryStatus {
    match result {
        TurnLoopResult::Completed { .. } => {
            if final_response_was_fallback {
                return ExecutionSummaryStatus::Blocked;
            }
            let Some(checklist) = checklist else {
                return ExecutionSummaryStatus::Blocked;
            };
            let total = checklist.get("total").and_then(serde_json::Value::as_u64).unwrap_or_default();
            let completed = checklist
                .get("completed")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or_default();
            let pending = checklist.get("pending").and_then(serde_json::Value::as_u64).unwrap_or_default();
            let in_progress = checklist
                .get("in_progress")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or_default();
            let blocked = checklist.get("blocked").and_then(serde_json::Value::as_u64).unwrap_or_default();
            if total == 0 || completed < total || pending != 0 || in_progress != 0 || blocked != 0 {
                return ExecutionSummaryStatus::Blocked;
            }
            // Read-only review plans complete without file mutations:
            // session-20260923 was marked Blocked despite a fully completed
            // review checklist because no files changed. Implementation plans
            // still require evidence of mutation.
            if !changed_files && !checklist_is_review_only(checklist) {
                return ExecutionSummaryStatus::Blocked;
            }
            ExecutionSummaryStatus::Completed
        }
        TurnLoopResult::Blocked { .. } => ExecutionSummaryStatus::Blocked,
        TurnLoopResult::Aborted | TurnLoopResult::Cancelled | TurnLoopResult::Exit => ExecutionSummaryStatus::Failed,
    }
}

/// Whether an approved-plan checklist describes read-only review work with no
/// file mutations expected. All item descriptions must match review verbs and
/// none may match mutation verbs; empty or malformed checklists fail closed
/// as implementation work so the file-change requirement is preserved.
pub(super) fn checklist_is_review_only(checklist: &serde_json::Value) -> bool {
    let Some(items) = checklist.get("items").and_then(serde_json::Value::as_array) else {
        return false;
    };
    if items.is_empty() {
        return false;
    }
    items.iter().all(|item| {
        let description = item
            .get("description")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        if description.trim().is_empty() {
            return false;
        }
        let is_review = description.contains("review")
            || description.contains("inspect")
            || description.contains("assess")
            || description.contains("audit")
            || description.contains("investigat")
            || description.contains("analy");
        if !is_review {
            return false;
        }
        !(description.contains("implement")
            || description.contains("fix")
            || description.contains("edit")
            || description.contains("create")
            || description.contains("update")
            || description.contains("delete")
            || description.contains("refactor")
            || description.contains("migrat"))
    })
}

pub(super) fn pending_checklist_items(checklist: &serde_json::Value) -> Vec<String> {
    checklist
        .get("items")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("status").and_then(serde_json::Value::as_str) != Some("completed"))
        .filter_map(|item| item.get("description").and_then(serde_json::Value::as_str))
        .map(str::to_string)
        .take(4)
        .collect()
}

pub(super) fn execution_summary_blocker(
    result: &TurnLoopResult,
    final_response_was_fallback: bool,
    checklist: Option<&serde_json::Value>,
    changed_files: bool,
) -> Option<String> {
    if final_response_was_fallback {
        return Some("recovery ended with a deterministic fallback and did not confirm the requested work".to_string());
    }
    if !changed_files
        && matches!(result, TurnLoopResult::Completed { .. })
        && !checklist.is_some_and(checklist_is_review_only)
    {
        return Some(
            "the approved-plan turn produced no file changes, so implementation completion was not confirmed"
                .to_string(),
        );
    }
    if matches!(result, TurnLoopResult::Aborted | TurnLoopResult::Cancelled | TurnLoopResult::Exit) {
        return Some("the execution turn did not finish successfully".to_string());
    }
    if let TurnLoopResult::Blocked { reason } = result {
        return Some(reason.clone().unwrap_or_else(|| "the execution turn was blocked".to_string()));
    }
    let Some(checklist) = checklist else {
        return Some("the approved-plan task checklist was not available".to_string());
    };
    let pending = pending_checklist_items(checklist);
    if !pending.is_empty() {
        return Some(format!("pending checklist items: {}", pending.join(", ")));
    }
    Some("the approved-plan checklist is not fully completed".to_string())
}

pub(in crate::agent::runloop::unified::turn::session_loop::session_loop_impl::session_loop_runner) async fn approved_plan_execution_summary(
    tool_registry: &ToolRegistry,
    result: &TurnLoopResult,
    final_response_was_fallback: bool,
    changed_files: bool,
) -> ExecutionSummary {
    let checklist_result = match tool_registry.get_tool(vtcode_core::config::constants::tools::TASK_TRACKER) {
        Some(tool) => match tool.execute(serde_json::json!({"action": "list"})).await {
            Ok(value) => Some(value),
            Err(err) => {
                tracing::warn!(error = %err, "Failed to read approved-plan task tracker for execution summary");
                None
            }
        },
        None => None,
    };
    let checklist = checklist_result.as_ref().and_then(|value| value.get("checklist"));
    let status = classify_execution_summary(result, final_response_was_fallback, checklist, changed_files);
    let blocker = (status != ExecutionSummaryStatus::Completed)
        .then(|| execution_summary_blocker(result, final_response_was_fallback, checklist, changed_files))
        .flatten();
    ExecutionSummary { status, blocker }
}
