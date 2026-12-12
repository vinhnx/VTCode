use super::recovery_guidance::{
    empty_response_notice, empty_response_recovery_mode, empty_response_recovery_reason,
    planning_empty_response_synthesis_directive, recovery_empty_fallback_safety_message,
    recovery_empty_response_fallback_message,
};
use anyhow::Result;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use vtcode_core::llm::provider as uni;
use vtcode_tui_runtime::utils::ansi::MessageStyle;

use crate::agent::runloop::unified::run_loop_context::RecoveryMode;
use crate::agent::runloop::unified::state::missing_executable_hint;
use crate::agent::runloop::unified::stop_requests::{await_with_stop, stop_outcome};
use crate::agent::runloop::unified::turn::context::{
    PreparedAssistantToolCall, TurnHandlerOutcome, TurnLoopResult, TurnProcessingContext, TurnProcessingResult,
};
use crate::agent::runloop::unified::turn::guards::handle_turn_balancer;
use crate::agent::runloop::unified::turn::tool_outcomes::{ToolOutcomeContext, handle_tool_calls, helpers};
use crate::agent::runloop::unified::turn::turn_loop::{
    PENDING_VERIFICATION_BLOCK_REASON, RECOVERY_CONTRACT_VIOLATION_REASON, budget_recovery_final_response,
};
use crate::agent::runloop::unified::turn::turn_loop_helpers::declares_imminent_edit;

mod empty;
mod pending_verification;
mod text_response;
mod tool_calls;

use empty::handle_empty_result;
pub(crate) use pending_verification::PendingVerificationTextOutcome;
use text_response::handle_text_response_result;
use tool_calls::handle_tool_calls_result;

/// Result of processing a single turn.
pub(crate) struct HandleTurnProcessingResultParams<'a> {
    pub ctx: &'a mut TurnProcessingContext<'a>,
    pub processing_result: TurnProcessingResult,
    pub response_streamed: bool,
    pub step_count: usize,
    pub repeated_tool_attempts: &'a mut helpers::LoopTracker,
    pub turn_modified_files: &'a mut BTreeSet<PathBuf>,
    /// Pre-computed tool repeat limit for efficiency.
    pub tool_repeat_limit: usize,
}

/// Withheld completion, owned only while checks run; never projected into history.
struct CompletionDraft {
    text: String,
    reasoning: Vec<vtcode_core::llm::providers::ReasoningSegment>,
    reasoning_details: Option<Vec<String>>,
    response_streamed: bool,
    mutation_generation: u64,
    user_messages: usize,
}

impl CompletionDraft {
    fn is_current(&self, ctx: &TurnProcessingContext<'_>) -> bool {
        !ctx.runtime_steering.has_pending_follow_up_inputs()
            && self.mutation_generation == ctx.tool_registry.completion_mutation_generation()
            && self.user_messages == user_message_count(ctx.working_history)
    }
}

fn user_message_count(history: &[uni::Message]) -> usize {
    history.iter().filter(|message| message.role == uni::MessageRole::User).count()
}

fn should_suppress_pre_tool_result_claim(assistant_text: &str, tool_calls: &[PreparedAssistantToolCall]) -> bool {
    if assistant_text.trim().is_empty() {
        return false;
    }
    if !tool_calls.iter().any(PreparedAssistantToolCall::is_command_execution) {
        return false;
    }

    let lower = assistant_text.to_ascii_lowercase();
    [
        "found ",
        "warning",
        "warnings",
        "error",
        "errors",
        "passed",
        "failed",
        "no issues",
        "completed successfully",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}
fn record_assistant_tool_calls(
    history: &mut Vec<uni::Message>,
    tool_calls: &[PreparedAssistantToolCall],
    history_len_before_assistant: usize,
) {
    if tool_calls.is_empty() {
        return;
    }

    let raw_tool_calls = tool_calls
        .iter()
        .map(|tool_call| tool_call.raw_call().clone())
        .collect::<Vec<_>>();

    let appended_assistant_message = history.len() > history_len_before_assistant
        && history
            .last()
            .is_some_and(|message| message.role == uni::MessageRole::Assistant && message.tool_calls.is_none());

    if appended_assistant_message {
        if let Some(last) = history.last_mut() {
            last.tool_calls = Some(raw_tool_calls);
            last.phase = Some(uni::AssistantPhase::Commentary);
        }
        return;
    }

    // Preserve call/output pairing even when the assistant text was merged into
    // a prior message or omitted; OpenAI-compatible providers require tool call IDs.
    history.push(
        uni::Message::assistant_with_tools(String::new(), raw_tool_calls)
            .with_phase(Some(uni::AssistantPhase::Commentary)),
    );
}

/// Find the latest tool response for `call_id` within `history[window_start..]`,
/// if any. The window must start where the current execution's assistant
/// message was appended: the harness reuses one fixed call id across turns,
/// so an unbounded scan could attribute a previous turn's response to this
/// execution and inflate the never-passing escalation counter for work that
/// never ran. Out-of-range starts yield `None` (fail-safe: a missed count,
/// never a phantom one).
/// Used to attribute the harness auto-verification outcome (and bound its
/// failure excerpt) without threading pipeline internals through the caller.
mod verifier;
use verifier::{last_tool_response_text, verifier_response_has_nonzero_exit, verifier_response_is_running_session};

/// Execute a missing check on the harness's behalf at attempted completion.
///
/// The synthesized call flows through the normal [`handle_tool_calls`]
/// pipeline — mutation guard, validation, permissions, budget, repetition
/// tracker — so harness execution can neither bypass policy nor corrupt gate
/// accounting: a model-issued verifier and this call converge on identical
/// `LoopTracker`/`SessionStats` transitions. Outcomes:
///
/// - Gate cleared → record success (drops the consecutive-failure count),
///   note it in history, and continue the turn.
/// - Gate still pending → preserve bounded failure evidence and end this
///   completion attempt. The session owns the request's corrective pass.
/// - Break outcome from the pipeline (exit, cancel, budget synthesis) →
///   bookkeep the same way, then honor it.
/// - No tool response landed (pre-flight rejection, guard block) → do not
///   count it as a verifier failure; fall through to the turn balancer so a
///   denial surfaces through the established recovery paths instead of
///   polluting the escalation counter.
pub(crate) async fn execute_harness_auto_verification(
    ctx: &mut TurnProcessingContext<'_>,
    repeated_tool_attempts: &mut helpers::LoopTracker,
    turn_modified_files: &mut BTreeSet<PathBuf>,
    step_count: usize,
    tool_repeat_limit: usize,
    command: String,
) -> Result<TurnHandlerOutcome> {
    use vtcode_core::config::constants::tools as tool_names;

    // A fresh internal turn may still own the previous turn's verifier. Reuse
    // a current-generation execution covering this check, never archived handles.
    let previous_verifier_session = repeated_tool_attempts.pending_verifier_session_id.clone();
    repeated_tool_attempts.pending_verifier_session_id =
        ctx.tool_registry.pending_completion_verifier_session(&command);
    if repeated_tool_attempts.pending_verifier_session_id != previous_verifier_session {
        // A different (or finished) verifier starts a fresh wait window.
        repeated_tool_attempts.reset_verifier_wait_polls();
    }

    if let Some(reason) = ctx.verification_execution_blocker(turn_modified_files) {
        return Ok(TurnHandlerOutcome::Break(TurnLoopResult::Blocked { reason: Some(reason) }));
    }
    let pending_session = repeated_tool_attempts.pending_verifier_session_id.clone();
    let (tool_name, args) = match pending_session {
        Some(session_id) => {
            // The wait returns as soon as the verifier produces output, so a
            // growing window cuts redundant polls without delaying detection.
            let wait_timeout_seconds = repeated_tool_attempts.next_verifier_wait_timeout_secs();
            (
                tool_names::WRITE_STDIN,
                serde_json::json!({"session_id": session_id, "action": "wait", "wait_timeout_seconds": wait_timeout_seconds, "max_output_tokens": 4000}),
            )
        }
        None => (
            tool_names::EXEC_COMMAND,
            serde_json::json!({"cmd": command, "yield_time_ms": 1000, "max_output_tokens": 4000}),
        ),
    };

    let required_before = ctx.tool_registry.next_required_completion_verifier();
    let announce = !repeated_tool_attempts.auto_verification_executed;
    repeated_tool_attempts.record_auto_verification_executed();
    let action = if tool_name == tool_names::WRITE_STDIN {
        "waiting for the existing verifier"
    } else {
        "running the project verifier"
    };
    if announce {
        ctx.renderer
            .line(MessageStyle::Info, &format!("Harness auto-verification: {action}: `{command}`"))
            .unwrap_or(());
        ctx.working_history.push(uni::Message::system(format!(
            "Harness auto-verification: {action}: `{command}` via {tool_name} (output capped). \
            This call is harness-issued autonomous recovery, not a model action; its result carries the same weight as a model-run verifier."
        )));
    }

    let call_id = format!("{}-{}", helpers::HARNESS_AUTO_VERIFY_CALL_ID, uuid::Uuid::new_v4());
    let raw_call = uni::ToolCall::function(call_id.clone(), tool_name.to_string(), args.to_string());
    let synthetic = PreparedAssistantToolCall::new(raw_call);
    if synthetic.args().is_none() {
        // We built the JSON above; absence means a serialization regression.
        // Fail closed to the manual handoff rather than executing blind.
        return Ok(TurnHandlerOutcome::Break(TurnLoopResult::Blocked {
            reason: Some(PENDING_VERIFICATION_BLOCK_REASON.to_string()),
        }));
    }
    let history_len_before_assistant = ctx.working_history.len();
    record_assistant_tool_calls(ctx.working_history, std::slice::from_ref(&synthetic), history_len_before_assistant);

    let break_outcome = {
        let mut t_ctx_inner = ToolOutcomeContext {
            ctx: &mut *ctx,
            repeated_tool_attempts: &mut *repeated_tool_attempts,
            turn_modified_files: &mut *turn_modified_files,
        };
        let outcome = handle_tool_calls(&mut t_ctx_inner, std::slice::from_ref(&synthetic)).await?;
        let passed = t_ctx_inner.ctx.tool_registry.completion_verifier_passed(&command);
        let pending = t_ctx_inner.ctx.tool_registry.completion_verification_pending();
        if passed && !pending {
            t_ctx_inner.repeated_tool_attempts.mark_verification_complete();
        }
        if t_ctx_inner.repeated_tool_attempts.pending_verifier_session_id.is_some() {
            // A running session has no verdict and must not consume failure budget.
        } else if passed && pending {
            t_ctx_inner.repeated_tool_attempts.mark_verification_pending();
            if required_before.as_deref() == Some(command.as_str())
                && t_ctx_inner.ctx.tool_registry.next_required_completion_verifier() != required_before
            {
                // Advancing a mandatory check permits execution of the next
                // one, without replenishing reminder or cross-turn budgets.
                t_ctx_inner.repeated_tool_attempts.auto_verification_executed = false;
            }
            t_ctx_inner
                .ctx
                .working_history
                .push(uni::Message::system(t_ctx_inner.ctx.tool_registry.unverified_completion_reason()));
        } else if t_ctx_inner.repeated_tool_attempts.verification_is_pending() {
            // Count only an observed non-zero exit. Policy/preflight rejections
            // and missing results are not executed verification failures.
            if let Some(response_text) =
                last_tool_response_text(t_ctx_inner.ctx.working_history, &call_id, history_len_before_assistant)
                    .filter(|text| verifier_response_has_nonzero_exit(text))
            {
                let failures = t_ctx_inner
                    .ctx
                    .session_stats
                    .record_verification_auto_failure(command.clone(), &response_text);
                let (shape_note, repeat_note) = t_ctx_inner
                    .ctx
                    .session_stats
                    .last_verification_failure()
                    .map_or((String::new(), String::new()), |failure| {
                        (failure.shape_note(), failure.repeated_shape_note())
                    });
                let mut coaching = format!(
                    "Harness auto-verification `{command}` did not clear the gate (consecutive failure {failures} this episode). \
                    Repair the reported failure before attempting completion again."
                );
                coaching.push_str(&shape_note);
                coaching.push_str(&repeat_note);
                if let Some(hint) = missing_executable_hint(&response_text) {
                    coaching.push(' ');
                    coaching.push_str(&hint);
                }
                t_ctx_inner.ctx.working_history.push(uni::Message::system(coaching));
            }
        } else if t_ctx_inner.ctx.tool_registry.completion_verification_pending() {
            // A required check remains, or this verifier predates a later edit.
            t_ctx_inner.repeated_tool_attempts.mark_verification_pending();
            t_ctx_inner
                .ctx
                .working_history
                .push(uni::Message::system(t_ctx_inner.ctx.tool_registry.unverified_completion_reason()));
        } else {
            t_ctx_inner.ctx.session_stats.record_verification_auto_success();
            t_ctx_inner.ctx.working_history.push(uni::Message::system(format!(
                "Harness auto-verification `{command}` exited 0; the verification gate is cleared. Publish the retained completion once."
            )));
        }
        t_ctx_inner
            .ctx
            .session_stats
            .set_verification_snapshot(t_ctx_inner.repeated_tool_attempts.verification_snapshot());
        outcome
    };

    if let Some(res) = break_outcome {
        return Ok(res);
    }

    if let Some(session_id) = repeated_tool_attempts.pending_verifier_session_id.as_deref() {
        let response = last_tool_response_text(ctx.working_history, &call_id, history_len_before_assistant);
        if !response
            .as_deref()
            .is_some_and(|text| verifier_response_is_running_session(text, session_id))
        {
            let evidence = response.as_deref().unwrap_or("No current verifier wait result was observed.");
            let evidence = vtcode_commons::formatting::truncate_byte_budget(evidence, 1024, " [result truncated]");
            return Ok(TurnHandlerOutcome::Break(TurnLoopResult::Blocked {
                reason: Some(format!(
                    "Verification is still pending: verifier admission or wait did not produce a fresh running result. {evidence}"
                )),
            }));
        }
    }

    if ctx.tool_registry.completion_verification_pending()
        && repeated_tool_attempts.pending_verifier_session_id.is_none()
        && repeated_tool_attempts.auto_verification_executed
    {
        return Ok(TurnHandlerOutcome::Break(TurnLoopResult::Blocked {
            reason: Some(ctx.tool_registry.unverified_completion_reason()),
        }));
    }

    // Mirror the ToolCalls branch: run the balancer before continuing so
    // navigation churn converging during verification still converges.
    Ok(handle_turn_balancer(ctx, step_count, repeated_tool_attempts, tool_repeat_limit).await)
}

/// Match the headless verifier's per-command ceiling and owned-session cleanup.
/// Explicit waits do not spend the turn budgets, so they cannot supply this bound.
async fn block_verification_execution_limit(
    ctx: &mut TurnProcessingContext<'_>,
    tracker: &mut helpers::LoopTracker,
    command: &str,
) -> TurnHandlerOutcome {
    let mut reason = format!(
        "Verification is still pending: execution limit exhausted for `{command}`. The completion draft was withheld."
    );
    if let Some(session_id) = ctx.tool_registry.pending_completion_verifier_session(command) {
        if let Err(error) = ctx.tool_registry.terminate_harness_exec_session(&session_id).await {
            reason.push_str(&format!(" Verifier cleanup: {error:#}"));
        }
        if let Err(error) = ctx.tool_registry.close_harness_exec_session(&session_id).await {
            reason.push_str(&format!(" Verifier release: {error:#}"));
        }
    }
    tracker.pending_verifier_session_id = ctx.tool_registry.pending_completion_verifier_session(command);
    ctx.session_stats.set_verification_snapshot(tracker.verification_snapshot());
    if let Some(stop) = stop_outcome(ctx.ctrl_c_state) {
        return TurnHandlerOutcome::Break(stop);
    }
    TurnHandlerOutcome::Break(TurnLoopResult::Blocked {
        reason: Some(vtcode_commons::formatting::truncate_byte_budget(&reason, 2048, " [cleanup details truncated]")),
    })
}

/// Dispatch the appropriate response handler based on the processing result.
pub(crate) async fn handle_turn_processing_result<'a>(
    params: HandleTurnProcessingResultParams<'a>,
) -> Result<TurnHandlerOutcome> {
    // Declared-edit enforcement (approved execution only): an explicit
    // "now applying" claim arms a bounded inspection grace, enforced in
    // validation; a mutation clears it, and a text-only answer without a
    // declaration clears it outside recovery (false-positive valve).
    match &params.processing_result {
        TurnProcessingResult::ToolCalls { assistant_text, .. } => {
            if params.ctx.is_approved_plan_execution()
                && let Some(declaration) = declares_imminent_edit(assistant_text)
            {
                params.ctx.harness_state.arm_declared_edit(declaration);
            }
        }
        TurnProcessingResult::TextResponse { text, .. } if params.ctx.is_approved_plan_execution() => {
            match declares_imminent_edit(text) {
                Some(declaration) => params.ctx.harness_state.arm_declared_edit(declaration),
                // The valve is normal flow only: a recovery synthesis pass
                // must not launder a pending declaration, or refuse → fuse
                // → recover → disarm cycles would repeat the stall slowly
                // instead of forcing the edit.
                None if !params.ctx.is_recovery_active() => params.ctx.harness_state.clear_declared_edit(),
                None => {}
            }
        }
        _ => {}
    }
    match params.processing_result {
        TurnProcessingResult::ToolCalls {
            tool_calls,
            assistant_text,
            reasoning,
            reasoning_details,
        } => {
            handle_tool_calls_result(
                params.ctx,
                tool_calls,
                assistant_text,
                reasoning,
                reasoning_details,
                params.response_streamed,
                params.step_count,
                params.repeated_tool_attempts,
                params.turn_modified_files,
                params.tool_repeat_limit,
            )
            .await
        }
        TurnProcessingResult::TextResponse { text, reasoning, reasoning_details, proposed_plan } => {
            handle_text_response_result(
                params.ctx,
                text,
                reasoning,
                reasoning_details,
                proposed_plan,
                params.response_streamed,
                params.step_count,
                params.repeated_tool_attempts,
                params.turn_modified_files,
                params.tool_repeat_limit,
            )
            .await
        }
        TurnProcessingResult::Refusal { reason } => {
            tracing::warn!(reason = %reason, "Provider refused the turn; ending it without recovery retries.");
            params.ctx.harness_state.mark_turn_refused();
            Ok(TurnHandlerOutcome::Break(TurnLoopResult::Blocked { reason: Some(reason) }))
        }
        TurnProcessingResult::Empty { facts } => handle_empty_result(params.ctx, facts).await,
    }
}

#[cfg(test)]
mod tests;
