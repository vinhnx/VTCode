//! Request-only retirement of expired controls and redundant runtime observations.
//!
//! Projections act on the unsent tail of canonical history; the sealed prefix
//! (see `state::SealedRequestPrefix`) replays exactly as it was last sent.

use std::collections::HashSet;
use vtcode_core::llm::provider as uni;
use vtcode_core::types::CompactStr;

pub(super) use crate::agent::runloop::unified::planning_workflow::{
    EXECUTION_HANDOFF_ENDED_NOTICE, EXECUTION_HANDOFF_PREFIX,
};
use crate::agent::runloop::unified::turn::tool_outcomes::helpers::HARNESS_AUTO_VERIFY_CALL_ID;

const VERIFIER_WAIT_OUTPUT_BYTES: usize = 16_384;

struct VerifierBatch {
    start: usize,
    end: usize,
    response_index: usize,
    session_id: CompactStr,
    is_wait: bool,
    terminal: bool,
    output: String,
}

/// Only runtime-owned, complete call/result batches may be compacted. Unknown
/// result fields (including diagnostics and spool evidence) form boundaries.
fn verifier_batch(messages: &[uni::Message], start: usize) -> Option<VerifierBatch> {
    let first = messages.get(start)?;
    let assistant_index = if first.role == uni::MessageRole::System
        && first.content.as_text().starts_with("Harness auto-verification:")
    {
        start.checked_add(1)?
    } else {
        start
    };
    let assistant = messages.get(assistant_index)?;
    if assistant.role != uni::MessageRole::Assistant
        || !assistant.content.trim().is_empty()
        || assistant.reasoning.is_some()
        || assistant.reasoning_details.is_some()
    {
        return None;
    }
    let [call] = assistant.tool_calls.as_deref()? else {
        return None;
    };
    if call.id != HARNESS_AUTO_VERIFY_CALL_ID && !call.id.starts_with(&format!("{HARNESS_AUTO_VERIFY_CALL_ID}-")) {
        return None;
    }
    let function = call.function.as_ref()?;
    let args: serde_json::Value = serde_json::from_str(&function.arguments).ok()?;
    let is_wait = match function.name.as_str() {
        "exec_command" => false,
        "write_stdin" if args["action"] == "wait" => true,
        _ => return None,
    };
    let response_index = assistant_index.checked_add(1)?;
    let response = messages.get(response_index)?;
    if response.role != uni::MessageRole::Tool || response.tool_call_id.as_deref() != Some(call.id.as_str()) {
        return None;
    }
    let result: serde_json::Value = serde_json::from_str(&response.content.as_text()).ok()?;
    let fields = result.as_object()?;
    if !fields.keys().all(|key| {
        matches!(
            key.as_str(),
            "output"
                | "backend"
                | "background"
                | "lifecycle_state"
                | "child_pid"
                | "pid"
                | "output_truncated"
                | "total_output_bytes"
                | "next_continue_args"
                | "next_wait_args"
                | "next_action_hint"
                | "waited_seconds"
                | "wait_deadline_seconds"
                | "exit_code"
                | "session_id"
        )
    }) || result["output_truncated"] == true
    {
        return None;
    }
    let returned_session = vtcode_core::tools::command_args::session_id_text(&result)
        .or_else(|| {
            result
                .get("next_wait_args")
                .and_then(vtcode_core::tools::command_args::session_id_text)
        })
        .or_else(|| {
            result
                .get("next_continue_args")
                .and_then(vtcode_core::tools::command_args::session_id_text)
        });
    let session_id = if is_wait {
        let expected = vtcode_core::tools::command_args::session_id_text(&args)?;
        if returned_session.is_some_and(|returned| returned != expected) {
            return None;
        }
        expected
    } else {
        returned_session?
    };
    let terminal = result.get("exit_code").and_then(serde_json::Value::as_i64).is_some();
    if !terminal && result["lifecycle_state"] != "running" {
        return None;
    }
    Some(VerifierBatch {
        start,
        end: response_index.checked_add(1)?,
        response_index,
        session_id: session_id.into(),
        is_wait,
        terminal,
        output: result.get("output").map_or(Some(""), serde_json::Value::as_str)?.to_owned(),
    })
}

fn compact_verifier_waits(messages: &mut Vec<uni::Message>) {
    let mut keep = vec![true; messages.len()];
    let mut index = 0;
    while index < messages.len() {
        let Some(first) = verifier_batch(messages, index) else {
            index += 1;
            continue;
        };
        index = first.end;
        let mut batches = vec![first];
        while let Some(next) = verifier_batch(messages, index) {
            let Some(previous) = batches.last() else { break };
            if previous.terminal || !next.is_wait || previous.session_id != next.session_id {
                break;
            }
            index = next.end;
            batches.push(next);
        }
        if batches.len() < 3 {
            continue;
        }
        let Some(last) = batches.last() else { continue };
        let mut output = String::new();
        let mut output_truncated = false;
        for batch in batches.iter().skip(1).take(batches.len() - 2) {
            if !batch.output.is_empty() {
                output.push_str(&batch.output);
                if output.len() > VERIFIER_WAIT_OUTPUT_BYTES {
                    output_truncated = true;
                    let boundary = output.ceil_char_boundary(output.len() - VERIFIER_WAIT_OUTPUT_BYTES);
                    output.drain(..boundary);
                }
            }
            if let Some(range) = keep.get_mut(batch.start..batch.end) {
                range.fill(false);
            }
        }
        if let Some(response) = messages.get_mut(last.response_index)
            && let Ok(mut result) = serde_json::from_str::<serde_json::Value>(&response.content.as_text())
        {
            result["harness_waits_omitted"] = (batches.len() - 2).into();
            if !output.is_empty() {
                result["prior_harness_wait_output"] = output.into();
                result["prior_harness_wait_output_truncated"] = output_truncated.into();
            }
            response.content = uni::MessageContent::Text(result.to_string());
        }
    }
    let mut flags = keep.into_iter();
    messages.retain(|_| flags.next().unwrap_or(true));
}

/// Marks every turn-scoped tool restriction `clear_at: next_user_message` in
/// the request view, on routes with native turn-scoped system messages.
///
/// Applied on every request, so a restriction carries the same bytes from its
/// first send onward and the provider stops applying it at the next user
/// message. [`project_runtime_history`] then never has to delete an expired
/// restriction from the middle of a prefix the model already answered, which
/// would invalidate every later replayed thinking block (preserved thinking)
/// and the prompt cache. Request-only: canonical history is untouched.
pub(super) fn scope_turn_restrictions(messages: &mut [uni::Message], turn_scoped_system_messages: bool) {
    if !turn_scoped_system_messages {
        return;
    }
    for message in messages {
        if message.role == uni::MessageRole::System
            && message.clear_at.is_none()
            && crate::agent::runloop::unified::turn::turn_loop_helpers::is_turn_scoped_tool_restriction(
                &message.content.as_text(),
            )
        {
            message.clear_at = Some(uni::MessageClearAt::NextUserMessage);
        }
    }
}

fn is_execution_handoff(message: &uni::Message) -> bool {
    message.role == uni::MessageRole::System && message.content.as_text().starts_with(EXECUTION_HANDOFF_PREFIX)
}

/// Whether canonical history needs [`EXECUTION_HANDOFF_ENDED_NOTICE`]: a
/// handoff was persisted after the last end notice, and execution is no
/// longer the active mode.
pub(super) fn needs_execution_handoff_end_notice(
    history: &[uni::Message],
    planning_active: bool,
    approved_execution: bool,
) -> bool {
    if approved_execution && !planning_active {
        return false;
    }
    // The newest handoff-related message decides: a handoff means execution
    // has not been closed yet, an end notice means it already was.
    history
        .iter()
        .rev()
        .find_map(|message| {
            if is_execution_handoff(message) {
                Some(true)
            } else if message.role == uni::MessageRole::System
                && message.content.as_text() == EXECUTION_HANDOFF_ENDED_NOTICE
            {
                Some(false)
            } else {
                None
            }
        })
        .unwrap_or(false)
}

/// Full projection of canonical history with nothing sealed: used when no
/// earlier request can be reused (first request, compaction, rewind).
#[cfg(test)]
pub(super) fn project_runtime_history(
    messages: &mut Vec<uni::Message>,
    planning_active: bool,
    approved_execution: bool,
) {
    project_unsealed_tail(messages, &[], planning_active, approved_execution);
    retire_expired_controls(messages, planning_active, true);
}

/// Projects canonical messages appended since the last sent request.
/// `sealed_canonical` is the canonical prefix whose projection was already
/// sent; it is read for context only and never rewritten. Verifier-wait
/// compaction and handoff dedup therefore act only on unsent messages, so
/// waits or handoffs that pile up between two requests still collapse while
/// anything the model has seen replays exactly as sent.
pub(super) fn project_unsealed_tail(
    tail: &mut Vec<uni::Message>,
    sealed_canonical: &[uni::Message],
    planning_active: bool,
    approved_execution: bool,
) {
    compact_verifier_waits(tail);
    let keep_handoff = approved_execution && !planning_active;
    let last_handoff = tail.iter().rposition(is_execution_handoff);
    let mut index = 0;
    tail.retain(|message| {
        let current = index;
        index += 1;
        !is_execution_handoff(message) || (keep_handoff && Some(current) == last_handoff)
    });
    let previous_checklist = tracker_list_checklists(sealed_canonical).pop().map(|(_, checklist)| checklist);
    dedup_tracker_lists(tail, previous_checklist);
}

/// Removes controls whose expiry the provider cannot see, over the whole
/// request view (including the sealed prefix). On routes with native
/// turn-scoped system messages a restriction carries `clear_at` and the
/// provider expires it, so the only sealed edit left there is the
/// rejected-plan directive once planning ends: a stale tool-free instruction
/// during execution costs more than the replayed thinking it invalidates.
/// Routes without native support receive `clear_at` messages as plain system
/// messages, so there an expired restriction is removed even when it carries
/// `clear_at` (for example after switching away from a turn-scoped route).
pub(super) fn retire_expired_controls(
    messages: &mut Vec<uni::Message>,
    planning_active: bool,
    native_turn_scope: bool,
) {
    let last_user = messages.iter().rposition(|message| message.role == uni::MessageRole::User);
    let mut index = 0;
    messages.retain(|message| {
        let current = index;
        index += 1;
        if message.role != uni::MessageRole::System {
            return true;
        }
        let text = message.content.as_text();
        let provider_expires = native_turn_scope && message.clear_at.is_some();
        // Leaving planning mid-turn is an expiry the provider cannot see, so
        // that directive is removed on every route.
        let expired = (!provider_expires && last_user.is_some_and(|user| current < user))
            || (!planning_active && text.starts_with("Planning recovery: the proposed plan was rejected."));
        !expired || !crate::agent::runloop::unified::turn::turn_loop_helpers::is_turn_scoped_tool_restriction(&text)
    });
}

/// `(index, checklist)` for every successful `task_tracker` list result, in
/// conversation order.
fn tracker_list_checklists(messages: &[uni::Message]) -> Vec<(usize, String)> {
    let list_calls: HashSet<&str> = messages
        .iter()
        .flat_map(|message| message.tool_calls.iter().flatten())
        .filter(|call| {
            call.function.as_ref().is_some_and(|function| {
                function.name == vtcode_core::config::constants::tools::TASK_TRACKER
                    && serde_json::from_str::<serde_json::Value>(&function.arguments)
                        .is_ok_and(|args| args["action"] == "list")
            })
        })
        .map(|call| call.id.as_str())
        .collect();
    messages
        .iter()
        .enumerate()
        .filter(|(_, message)| {
            message.role == uni::MessageRole::Tool
                && message.tool_call_id.as_deref().is_some_and(|id| list_calls.contains(id))
        })
        .filter_map(|(index, message)| {
            let output = serde_json::from_str::<serde_json::Value>(&message.content.as_text()).ok()?;
            if output["status"] != "ok" {
                return None;
            }
            output.get("checklist").map(|checklist| (index, checklist.to_string()))
        })
        .collect()
}

/// Compare each list result only with the previous one, in conversation
/// order. A result is rewritten only when it repeats the list before it, so
/// the newest state is always shown in full (A, B, A keeps all three), and a
/// result the model already saw is never edited later: preserved thinking
/// binds each thinking block to the exact prefix before it.
fn dedup_tracker_lists(messages: &mut [uni::Message], mut previous_checklist: Option<String>) {
    for (index, checklist) in tracker_list_checklists(messages) {
        if previous_checklist.as_ref() == Some(&checklist)
            && let Some(message) = messages.get_mut(index)
        {
            message.content = uni::MessageContent::Text(
                serde_json::json!({
                    "status":"unchanged",
                    "message":"Repeated tracker observation omitted: identical to the previous task_tracker list result. Update the next task instead of listing again."
                })
                .to_string(),
            );
        }
        previous_checklist = Some(checklist);
    }
}

#[cfg(test)]
mod tests;
