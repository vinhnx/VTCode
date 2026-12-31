//! Helper functions for the execute module.
//!
//! Contains standalone functions used by the main execute_task loop that
//! don't need access to `&mut self`.

use crate::core::agent::events::ExecEventRecorder;
use crate::core::agent::session::AgentSessionState;
use crate::core::agent::task::TaskOutcome;
use crate::llm::provider::{FinishReason, Message, MessageRole};
use vtcode_exec_events::Usage;

/// Record the terminal turn event (TurnCompleted or TurnFailed) based on outcome.
///
/// Routes through `turn_completed`/`turn_failed` (not a raw `record_thread_event`)
/// so the recorder's turn lifecycle — in particular `finish_turn()` clearing the
/// in-flight-turn flag — is always driven to completion. Skipping this left the
/// thread's `turn_in_flight` stuck true, breaking `begin_turn` on every retry.
pub(super) fn record_terminal_turn_event(event_recorder: &mut ExecEventRecorder, outcome: &TaskOutcome, usage: Usage) {
    if outcome.is_success() {
        event_recorder.turn_completed(usage);
    } else {
        event_recorder.turn_failed(&outcome.description(), Some(usage));
    }
}

/// Drop the refused assistant message that `run_turn_once` appended.
///
/// Output that ends in a refusal was cut off by the provider, so it is not a
/// committed answer and must not be replayed to the model if this history is
/// resumed (for example a subagent receiving follow-up input). Only a trailing
/// assistant message is removed; earlier history stays append-only.
pub(super) fn discard_refused_assistant_message(state: &mut AgentSessionState) {
    if state
        .messages
        .last()
        .is_none_or(|message| message.role != MessageRole::Assistant)
    {
        return;
    }
    if let Some(message) = state.messages_mut().pop() {
        state.adjust_token_count(-(message.estimate_tokens() as isize));
    }
    if state.conversation.last().is_some_and(|content| content.role == "model") {
        state.conversation.pop();
        state.last_processed_message_idx = state.last_processed_message_idx.min(state.conversation.len());
    }
}

/// Emit blocked handoff events for both current and archive paths.
///
/// Also publishes the first-class `turn.blocked` contract event so UI and
/// external subscribers see the same signal the unified runloop emits; the
/// legacy runner does not track the blocked-tool fuse counters, so they keep
/// their defaults.
pub(super) fn emit_blocked_handoff_events(
    event_recorder: &mut ExecEventRecorder,
    blocked_message: &str,
    current_path: &std::path::Path,
    archive_path: &std::path::Path,
) {
    event_recorder.turn_blocked(vtcode_exec_events::TurnBlockedEvent {
        completed_at: None,
        message: blocked_message.to_string(),
        last_tool: None,
        blocked_streak: 0,
        blocked_total: 0,
        consecutive_cap: 0,
        total_cap: 0,
        recovery_active: false,
        usage: None,
    });
    event_recorder.harness_event(
        crate::exec::events::HarnessEventKind::TurnBlocked,
        Some(blocked_message.to_string()),
        None,
        None,
        None,
        None,
        None,
    );
    for path in [current_path, archive_path] {
        event_recorder.harness_event(
            crate::exec::events::HarnessEventKind::BlockedHandoffWritten,
            Some("Blocked handoff written".to_string()),
            None,
            Some(path.display().to_string()),
            None,
            None,
            None,
        );
    }
}

/// The first and last lines of a verifier's output, from a tool result JSON.
///
/// Both ends matter: compilers name the first error early, test runners put the
/// failures last. Large output is saved to a file and arrives as `preview`; the
/// path lets the model read the rest instead of running a slow suite again.
pub(super) fn summarize_verification_output(result: &serde_json::Value) -> String {
    const EDGE_LINES: usize = 20;
    let field = |key: &str| result.get(key).and_then(serde_json::Value::as_str).map(str::trim);
    let Some(text) = ["output", "preview", "stderr", "stdout"]
        .into_iter()
        .filter_map(field)
        .find(|text| !text.is_empty())
    else {
        return String::new();
    };
    let lines: Vec<_> = text.lines().collect();
    let mut summary = if lines.len() > 2 * EDGE_LINES {
        let (head, rest) = lines.split_at(EDGE_LINES);
        let (_, tail) = rest.split_at(rest.len() - EDGE_LINES);
        format!("{}\n...\n{}", head.join("\n"), tail.join("\n"))
    } else {
        lines.join("\n")
    };
    if let Some(path) = field("spool_path") {
        summary.push_str(&format!("\nFull output: {path}"));
    }
    summary
}

/// Map a FinishReason to a stop_reason string for the turn event.
pub(super) fn stop_reason_from_finish_reason(finish_reason: &FinishReason) -> String {
    match finish_reason {
        FinishReason::Stop => "end_turn".to_string(),
        FinishReason::Length => "max_tokens".to_string(),
        FinishReason::ToolCalls => "tool_calls".to_string(),
        FinishReason::ContentFilter => "content_filter".to_string(),
        FinishReason::Pause => "pause_turn".to_string(),
        FinishReason::Refusal => "refusal".to_string(),
        FinishReason::Error(message) => message.clone(),
    }
}

/// Prepare request messages for responses-style continuation.
pub(super) fn prepare_responses_request_messages<'a>(
    previous_chains: &mut crate::llm::provider::ResponsesContinuationStore,
    provider_name: &str,
    provider_supports_responses_compaction: bool,
    model: &str,
    messages: &'a [Message],
) -> (std::borrow::Cow<'a, [Message]>, Option<String>) {
    previous_chains.prepare_request_messages(provider_name, provider_supports_responses_compaction, model, messages)
}
