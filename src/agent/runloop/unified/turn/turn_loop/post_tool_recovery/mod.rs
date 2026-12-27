//! Turn-loop helpers for recovering after tool output when the follow-up LLM phase fails.

use anyhow::Result;
use vtcode_commons::ErrorCategory;
use vtcode_core::llm::provider as uni;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};

use super::responses::MAX_POST_TOOL_RECOVERY_CYCLES;
use super::{
    POST_TOOL_RECOVERY_REASON, POST_TOOL_RECOVERY_REASON_PLAN_MODE, POST_TOOL_RESUME_DIRECTIVE,
    POST_TOOL_TOOL_ENABLED_RETRY_DIRECTIVE,
};
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::plan_blocks::extract_any_plan;
use crate::agent::runloop::unified::planning_workflow::{PlanningWorkflowState, validate_plan_content};
use crate::agent::runloop::unified::planning_workflow_state::PlanningWorkflowSessionState;
use crate::agent::runloop::unified::run_loop_context::HarnessTurnState;
use crate::agent::runloop::unified::turn::context::TurnLoopResult;
use crate::agent::runloop::unified::turn::turn_processing::is_unmatched_tool_result_error;

mod failure;
mod fallback;
mod tool_free;
#[cfg(test)]
pub(super) use tool_free::PlanningRecoveryOutcome;
#[cfg(test)]
pub(super) use tool_free::complete_turn_after_failed_tool_free_recovery;
#[cfg(test)]
pub(super) use tool_free::normalize_tool_free_recovery_break_outcome;
pub(super) use tool_free::{
    complete_turn_after_failed_tool_free_recovery_with_events, normalize_tool_free_recovery_break_outcome_with_events,
};

pub(super) use failure::{
    PlanRecoveryEventContext, PostToolFailureRecovery, has_tool_response_since, is_misconfiguration_error,
    is_provider_context_capacity_failure, misconfiguration_guidance, recovery_retry_allowed,
};

pub(in crate::agent::runloop::unified::turn::turn_loop) const POST_TOOL_TOOL_ENABLED_RETRY_FAILED_REASON: &str = "Post-tool recovery could not confirm the requested work after one bounded tool-enabled retry. The completed tool outputs and resume handoff were retained; retry from the pending step.";
pub(in crate::agent::runloop::unified::turn::turn_loop) const UNMATCHED_TOOL_RESULT_BLOCK_REASON: &str = "Provider rejected an unmatched tool result after one bounded request-history repair. The turn is blocked with a resumable handoff.";
pub(super) const POST_TOOL_CONTEXT_COMPACTION_FAILED_REASON: &str = "The provider rejected the follow-up because the context exceeded its capacity, and the bounded recovery compaction could not reduce the request. Completed tool outputs were retained; retry after reducing context or switching model.";
const MAX_PLANNING_SYNTHESIS_RECOVERY_RETRIES: u8 = 1;

fn planning_synthesis_retry_allowed(
    tool_free_recovery: bool,
    planning_active: bool,
    err: &anyhow::Error,
    plan_session: Option<&PlanningWorkflowSessionState>,
    harness_state: &HarnessTurnState,
) -> bool {
    tool_free_recovery
        && planning_active
        && recovery_retry_allowed(err)
        && harness_state.recovery_retry_count() < MAX_PLANNING_SYNTHESIS_RECOVERY_RETRIES
        && !harness_state.wall_clock_exhausted_emitted
        && !harness_state.wall_clock_exhausted()
        && plan_session.is_some_and(|session| !session.is_budget_exhausted() && !session.is_recovery_exhausted())
}

fn ensure_recent_system_message(working_history: &mut Vec<uni::Message>, content: &str) {
    let already_present = working_history
        .iter()
        .rev()
        .take(3)
        .any(|message| message.role == uni::MessageRole::System && message.content.as_text() == content);
    if already_present {
        return;
    }

    working_history.push(uni::Message::system(content.to_string()));
}

fn ready_plan_text(text: &str) -> Option<String> {
    let extraction = extract_any_plan(text);
    if let Some(plan_text) = extraction.plan_text {
        return validate_plan_content(&plan_text).is_ready().then_some(plan_text);
    }

    validate_plan_content(text).is_ready().then(|| text.trim().to_string())
}

pub(super) fn ensure_post_tool_resume_directive(working_history: &mut Vec<uni::Message>) {
    ensure_recent_system_message(working_history, POST_TOOL_RESUME_DIRECTIVE);
}

pub(crate) fn prepare_post_tool_tool_free_recovery(working_history: &mut Vec<uni::Message>, reason: &str) {
    // Deliberately do NOT push POST_TOOL_RESUME_DIRECTIVE here: it instructs
    // the model to follow tool-output guidance (`next_action`, `fallback_tool`,
    // `rerun_hint`), which contradicts the tool-free recovery contract and
    // encourages emitting tool-call markup (observed in checkpoint turn_621,
    // where three stacked, conflicting system directives preceded a failed
    // synthesis). Only the tools-disabled recovery reason is injected.
    ensure_recent_system_message(working_history, reason);
}

#[cfg(test)]
pub(super) fn maybe_recover_after_post_tool_llm_failure(
    renderer: &mut AnsiRenderer,
    working_history: &mut Vec<uni::Message>,
    err: &anyhow::Error,
    step_count: usize,
    turn_history_start_len: usize,
    failure_stage: &'static str,
    allow_tool_free_retry: bool,
    allow_tool_enabled_retry: bool,
    planning_active: bool,
) -> Result<PostToolFailureRecovery> {
    maybe_recover_after_post_tool_llm_failure_with_progress(PostToolLlmRecoveryInputs {
        renderer,
        working_history,
        err,
        step_count,
        turn_history_start_len,
        failure_stage,
        allow_tool_free_retry,
        allow_tool_enabled_retry,
        planning_active,
        out_of_band_tool_progress: false,
    })
}

/// Bundled inputs for the post-tool LLM-failure recovery decision. Follows the
/// `PostToolRecoveryContext` guard-rail pattern: one named struct instead of
/// ten positional parameters at the call sites.
struct PostToolLlmRecoveryInputs<'a> {
    renderer: &'a mut AnsiRenderer,
    working_history: &'a mut Vec<uni::Message>,
    err: &'a anyhow::Error,
    step_count: usize,
    turn_history_start_len: usize,
    failure_stage: &'static str,
    allow_tool_free_retry: bool,
    allow_tool_enabled_retry: bool,
    planning_active: bool,
    out_of_band_tool_progress: bool,
}

fn maybe_recover_after_post_tool_llm_failure_with_progress(
    PostToolLlmRecoveryInputs {
        renderer,
        working_history,
        err,
        step_count,
        turn_history_start_len,
        failure_stage,
        allow_tool_free_retry,
        allow_tool_enabled_retry,
        planning_active,
        out_of_band_tool_progress,
    }: PostToolLlmRecoveryInputs<'_>,
) -> Result<PostToolFailureRecovery> {
    let config_guidance = misconfiguration_guidance(err);

    if is_unmatched_tool_result_error(&err.to_string()) {
        // A repaired retry has already been attempted, or the request was
        // already clean. Preserve the existing resume handoff and do not
        // schedule another provider or tool-free retry with the same wire
        // shape.
        ensure_post_tool_resume_directive(working_history);
        if let Some(guidance) = config_guidance.as_ref() {
            renderer.line(MessageStyle::Warning, &guidance.user_message())?;
        }
        renderer.line(
            MessageStyle::Warning,
            "The provider rejected tool history after a bounded repair check; the turn is paused for resume.",
        )?;
        return Ok(PostToolFailureRecovery::StopAfterDirective);
    }

    let has_partial_tool_progress =
        out_of_band_tool_progress || has_tool_response_since(working_history, turn_history_start_len);
    if !has_partial_tool_progress {
        return Ok(PostToolFailureRecovery::NotApplicable);
    }

    // If we are in planning mode and the assistant has already successfully written
    // a non-empty text response (e.g. a plan draft) during this turn before the LLM
    // call failed (e.g. streaming disconnected at the very end), do not trigger recovery.
    // Completing the turn preserves the generated plan for the user to confirm/edit.
    let has_plan_in_history = planning_active
        && working_history.get(turn_history_start_len..).is_some_and(|recent| {
            recent.iter().any(|msg| {
                msg.role == uni::MessageRole::Assistant
                    && !crate::agent::runloop::unified::planning_workflow::recovery_state::is_harness_retained_context(
                        msg,
                    )
                    && ready_plan_text(&msg.content.as_text()).is_some()
            })
        });
    if has_plan_in_history {
        return Ok(PostToolFailureRecovery::StopAfterDirective);
    }

    let err_cat = vtcode_commons::classify_anyhow_error(err);
    let misconfiguration = is_misconfiguration_error(err);
    let context_capacity_failure = is_provider_context_capacity_failure(failure_stage, err);
    let retry_scheduled = allow_tool_free_retry || allow_tool_enabled_retry;
    let retry_allowed = recovery_retry_allowed(err);
    let transient_hint = if err_cat.is_retryable() && !misconfiguration && !context_capacity_failure {
        if !retry_allowed {
            " (transient; the provider asked for a longer wait)"
        } else if retry_scheduled {
            " (transient; bounded retry scheduled)"
        } else {
            " (transient; retry budget exhausted)"
        }
    } else {
        ""
    };
    let summary = match config_guidance.as_ref() {
        Some(guidance) => format!("{} {}", follow_up_failure_status_line(transient_hint), guidance.user_message()),
        None => follow_up_failure_status_line(transient_hint),
    };
    let should_retry_tool_enabled = !misconfiguration
        && allow_tool_enabled_retry
        && (retry_allowed || context_capacity_failure)
        && !vtcode_core::retry::retry_after_exceeds_limit(err);
    let should_retry_tool_free = !misconfiguration
        && allow_tool_free_retry
        && (retry_allowed || matches!(err_cat, ErrorCategory::ExecutionError))
        && !vtcode_core::retry::retry_after_exceeds_limit(err);
    // Strict 2-line TUI diagnostic contract: status + one action. Category and
    // tip text fold into the action or drop; forensics stay out of the
    // transcript.
    renderer.line(MessageStyle::Info, &summary)?;
    if should_retry_tool_enabled {
        ensure_recent_system_message(working_history, POST_TOOL_TOOL_ENABLED_RETRY_DIRECTIVE);
    } else if should_retry_tool_free {
        // Tool-free recovery: inject only the tools-disabled recovery reason.
        // The resume directive would contradict it (see
        // `prepare_post_tool_tool_free_recovery`). In plan mode use the
        // plan-aware reason so the model finalizes the `<proposed_plan>` from
        // gathered research instead of re-attempting tool calls.
        let reason = if planning_active {
            POST_TOOL_RECOVERY_REASON_PLAN_MODE
        } else {
            POST_TOOL_RECOVERY_REASON
        };
        prepare_post_tool_tool_free_recovery(working_history, reason);
    } else {
        // Turn ends here; the resume directive guides the *next* turn to
        // reuse this turn's tool outputs instead of re-running exploration.
        ensure_post_tool_resume_directive(working_history);
    }
    let action = if should_retry_tool_enabled {
        PostToolFailureRecovery::RetryToolEnabled
    } else if should_retry_tool_free {
        PostToolFailureRecovery::RetryToolFree
    } else {
        PostToolFailureRecovery::StopAfterDirective
    };
    let action_text = follow_up_failure_action_line(
        action,
        context_capacity_failure,
        planning_active,
        !misconfiguration && !err_cat.is_retryable(),
    );
    renderer.line(MessageStyle::Info, &format!("  • {action_text}"))?;

    tracing::warn!(
        error = %err,
        step = step_count,
        stage = failure_stage,
        category = ?err_cat,
        retryable = err_cat.is_retryable() && !misconfiguration,
        context_capacity_failure,
        recovery_action = ?action,
        "Recovered turn after post-tool LLM phase failure"
    );
    Ok(action)
}

/// Status line for a post-tool model follow-up failure (2-line diagnostic contract).
fn follow_up_failure_status_line(transient_hint: &str) -> String {
    format!("Tool execution completed, but the model follow-up failed{transient_hint}. Output above is valid.")
}

/// Action line body (no bullet prefix) for a post-tool follow-up failure.
/// Pure so the 2-line TUI contract is unit-testable without a renderer.
/// `tip_eligible` is `!misconfiguration && !err_retryable` at the call site.
fn follow_up_failure_action_line(
    recovery: PostToolFailureRecovery,
    context_capacity_failure: bool,
    planning_active: bool,
    tip_eligible: bool,
) -> &'static str {
    match recovery {
        PostToolFailureRecovery::RetryToolEnabled => {
            if context_capacity_failure {
                "Context capacity exceeded; compacting and scheduling one tool-enabled recovery pass."
            } else {
                "Scheduling one tool-enabled recovery pass."
            }
        }
        PostToolFailureRecovery::RetryToolFree => "Scheduling a final tool-free recovery pass.",
        PostToolFailureRecovery::StopAfterDirective if tip_eligible => {
            if planning_active {
                "Planning evidence is preserved; type `keep planning` to continue, or switch provider/model if this repeats."
            } else {
                "Retry with a narrower prompt or switch provider/model."
            }
        }
        PostToolFailureRecovery::StopAfterDirective | PostToolFailureRecovery::NotApplicable => {
            "Type 'continue' to resume with retained tool outputs."
        }
    }
}

/// Extract file paths from tool responses in the working history.
/// Looks for JSON tool outputs that contain a `path` field, which indicates
/// a file read operation. Returns deduplicated paths.
fn gather_files_read_this_turn(working_history: &[uni::Message]) -> Vec<String> {
    let mut files = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for msg in working_history.iter() {
        if msg.role != uni::MessageRole::Tool {
            continue;
        }
        let text = msg.content.as_text();
        // Tool outputs are JSON with a `path` field for file reads.
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(path) = val.get("path").and_then(serde_json::Value::as_str) {
                if seen.insert(path.to_string()) {
                    files.push(path.to_string());
                }
            }
        }
    }
    files
}
/// Action the turn loop should take after dispatching a post-tool failure.
#[derive(Debug)]
pub(super) enum PostToolFailureAction {
    /// Continue the loop for a bounded recovery retry.
    Continue,
    /// Break with the given result after recovery is exhausted or a cycle cap.
    Break(TurnLoopResult),
    /// Fall through to error display and abort (block A only).
    Fallthrough,
}

/// Bundled inputs for post-tool failure recovery. Replaces the nine positional
/// borrows that previously reached directly into the turn context, giving the
/// recovery module a single, stable interface (guard rail) and making it
/// independently testable without the full turn-loop context.
pub(super) struct PostToolRecoveryContext<'a> {
    pub renderer: &'a mut AnsiRenderer,
    pub working_history: &'a mut Vec<uni::Message>,
    pub harness_state: &'a mut HarnessTurnState,
    pub harness_emitter: Option<&'a HarnessEventEmitter>,
    pub plan_session: Option<&'a mut PlanningWorkflowSessionState>,
    pub plan_state: Option<&'a PlanningWorkflowState>,
    pub err: &'a anyhow::Error,
    pub step_count: usize,
    pub turn_history_start_len: usize,
    pub stage: &'static str,
    pub tool_free_recovery: bool,
}

/// Shared tail of the tool-free salvage paths: compose the stage label and
/// hand the rejected synthesis to `complete_turn_after_failed_tool_free_recovery_with_events`
/// with plan persistence and recovery events attached.
async fn complete_turn_with_salvage(
    working_history: &mut Vec<uni::Message>,
    stage: &str,
    stage_suffix: &str,
    err: Option<&anyhow::Error>,
    salvaged: Option<String>,
    plan_session: Option<&mut PlanningWorkflowSessionState>,
    plan_state: Option<&PlanningWorkflowState>,
    event_context: PlanRecoveryEventContext<'_>,
    harness_state: Option<&mut HarnessTurnState>,
) -> TurnLoopResult {
    let composite_stage = concat_compact(stage, stage_suffix);
    complete_turn_after_failed_tool_free_recovery_with_events(
        working_history,
        &composite_stage,
        err,
        salvaged,
        plan_session,
        plan_state,
        Some(event_context),
        harness_state,
    )
    .await
}

/// Dispatch the post-tool failure recovery match block, deduplicating the
/// near-identical 3× match in `run_turn_loop`.
///
/// Returns the action the caller should take: continue the loop, break with a
/// result, or fall through to error display.
pub(super) async fn dispatch_post_tool_failure(ctx: PostToolRecoveryContext<'_>) -> Result<PostToolFailureAction> {
    let PostToolRecoveryContext {
        renderer,
        working_history,
        harness_state,
        harness_emitter,
        mut plan_session,
        plan_state,
        err,
        step_count,
        turn_history_start_len,
        stage,
        tool_free_recovery,
    } = ctx;
    let event_thread_id = harness_state.run_id.0.clone();
    let event_turn_id = harness_state.turn_id.0.clone();
    let event_context = PlanRecoveryEventContext {
        emitter: harness_emitter,
        thread_id: &event_thread_id,
        turn_id: &event_turn_id,
    };
    if is_unmatched_tool_result_error(&err.to_string()) {
        ensure_post_tool_resume_directive(working_history);
        renderer.line(
            MessageStyle::Warning,
            "The provider rejected tool history after a bounded repair check; the turn is blocked for resume.",
        )?;
        return Ok(PostToolFailureAction::Break(TurnLoopResult::Blocked {
            reason: Some(UNMATCHED_TOOL_RESULT_BLOCK_REASON.to_string()),
        }));
    }
    let planning_active = plan_session.is_some();
    let context_capacity_failure = is_provider_context_capacity_failure(stage, err);
    // Plan-mode: if this turn's tool wall-clock budget was exhausted, the
    // planning context is saturated — the model spent the entire budget on
    // research and the synthesis still failed. Mark the session
    // recovery-exhausted so the failure path below finalizes the plan from
    // gathered evidence instead of re-forcing the interview, which would
    // re-research the still-huge context for another full wall-clock budget
    // and loop forever across turns (observed in checkpoint turn_647).
    // `wall_clock_exhausted()` (time-based) also covers exhaustion without a
    // rejected tool call, e.g. a provider error right after a long tool batch.
    if (harness_state.wall_clock_exhausted_emitted || harness_state.wall_clock_exhausted())
        && let Some(session) = plan_session.as_deref_mut()
    {
        session.mark_recovery_exhausted();
    }
    let post_tool_retry_exhausted =
        !tool_free_recovery && harness_state.post_tool_tool_enabled_retry_used() && harness_state.recovery_pass_used();
    let planning_synthesis_retry = planning_synthesis_retry_allowed(
        tool_free_recovery,
        planning_active,
        err,
        plan_session.as_deref(),
        harness_state,
    );
    let recovery = maybe_recover_after_post_tool_llm_failure_with_progress(PostToolLlmRecoveryInputs {
        renderer: &mut *renderer,
        working_history: &mut *working_history,
        err,
        step_count,
        turn_history_start_len,
        failure_stage: stage,
        allow_tool_free_retry: (!tool_free_recovery && !post_tool_retry_exhausted) || planning_synthesis_retry,
        allow_tool_enabled_retry: !tool_free_recovery
            && !harness_state.post_tool_tool_enabled_retry_used()
            && !harness_state.recovery_pass_used(),
        planning_active,
        out_of_band_tool_progress: harness_state.has_out_of_band_tool_progress(),
    })?;

    match recovery {
        PostToolFailureRecovery::NotApplicable => {
            // Block A only: when tool_free_recovery is true and recovery is
            // not applicable, the turn still fails with a deterministic
            // fallback. Blocks B and C never reach this path.
            if tool_free_recovery {
                let salvaged = harness_state.take_recovery_rejected_synthesis();
                let result = complete_turn_with_salvage(
                    working_history,
                    stage,
                    ".direct_tool_free_failure",
                    Some(err),
                    salvaged,
                    plan_session,
                    plan_state,
                    event_context,
                    Some(&mut *harness_state),
                )
                .await;
                Ok(PostToolFailureAction::Break(result))
            } else {
                Ok(PostToolFailureAction::Fallthrough)
            }
        }
        PostToolFailureRecovery::RetryToolEnabled => {
            if harness_state.post_tool_tool_enabled_retry_used()
                || !harness_state
                    .arm_post_tool_tool_enabled_retry("post-tool follow-up failure", context_capacity_failure)
            {
                ensure_post_tool_resume_directive(working_history);
                return Ok(PostToolFailureAction::Break(TurnLoopResult::Blocked {
                    reason: Some(if context_capacity_failure {
                        POST_TOOL_CONTEXT_COMPACTION_FAILED_REASON.to_string()
                    } else {
                        POST_TOOL_TOOL_ENABLED_RETRY_FAILED_REASON.to_string()
                    }),
                }));
            }
            Ok(PostToolFailureAction::Continue)
        }
        PostToolFailureRecovery::RetryToolFree => {
            if planning_synthesis_retry && harness_state.retry_recovery_pass() {
                prepare_post_tool_tool_free_recovery(working_history, POST_TOOL_RECOVERY_REASON_PLAN_MODE);
                renderer.line(
                    MessageStyle::Warning,
                    "[!] Final plan synthesis failed transiently; retrying once from the gathered research with tools disabled.",
                )?;
                tracing::warn!(
                    retry = harness_state.recovery_retry_count(),
                    max_retries = MAX_PLANNING_SYNTHESIS_RECOVERY_RETRIES,
                    "Retrying transient plan synthesis failure without re-enabling tools"
                );
                return Ok(PostToolFailureAction::Continue);
            }
            let salvaged = harness_state.take_recovery_rejected_synthesis();
            let cycle_stage = concat_compact(stage, ".recovery_cycle_cap");
            if let Some(r) = check_recovery_cycle_cap(
                harness_state.post_tool_recovery_cycles(),
                working_history,
                &cycle_stage,
                err,
                salvaged,
                plan_session,
                plan_state,
                Some(event_context),
                Some(&mut *harness_state),
            )
            .await
            {
                return Ok(PostToolFailureAction::Break(r));
            }
            harness_state.increment_post_tool_recovery_cycle();
            harness_state.switch_to_tool_free_recovery();
            Ok(PostToolFailureAction::Continue)
        }
        PostToolFailureRecovery::StopAfterDirective => {
            let tool_enabled_retry_exhausted = !tool_free_recovery
                && harness_state.post_tool_tool_enabled_retry_used()
                && harness_state.recovery_pass_used();
            let result = if tool_enabled_retry_exhausted {
                TurnLoopResult::Blocked {
                    reason: Some(if harness_state.post_tool_context_compaction_failed() {
                        POST_TOOL_CONTEXT_COMPACTION_FAILED_REASON.to_string()
                    } else {
                        POST_TOOL_TOOL_ENABLED_RETRY_FAILED_REASON.to_string()
                    }),
                }
            } else if tool_free_recovery {
                let salvaged = harness_state.take_recovery_rejected_synthesis();
                complete_turn_with_salvage(
                    working_history,
                    stage,
                    ".stop_after_directive",
                    Some(err),
                    salvaged,
                    plan_session,
                    plan_state,
                    event_context,
                    Some(&mut *harness_state),
                )
                .await
            } else {
                TurnLoopResult::Completed { plan_approved_execution_pending: false }
            };
            Ok(PostToolFailureAction::Break(result))
        }
    }
}

/// Concatenate two `&str` into a `String` for composite stage labels.
fn concat_compact(a: &str, b: &str) -> String {
    let mut buf = String::with_capacity(a.len() + b.len());
    buf.push_str(a);
    buf.push_str(b);
    buf
}

/// Shared logic for the `PostToolFailureRecovery::RetryToolFree` arm.
///
/// Checks the post-tool recovery cycle cap. If the cap is reached, completes
/// the turn with a deterministic fallback answer and returns `Some(result)`.
/// Otherwise returns `None`. The caller should increment the cycle counter,
/// switch to tool-free recovery, and `continue` the turn loop.
async fn check_recovery_cycle_cap(
    cycles: u8,
    working_history: &mut Vec<uni::Message>,
    stage: &str,
    err: &anyhow::Error,
    salvaged_text: Option<String>,
    mut plan_session: Option<&mut PlanningWorkflowSessionState>,
    plan_state: Option<&PlanningWorkflowState>,
    events: Option<PlanRecoveryEventContext<'_>>,
    harness_state: Option<&mut HarnessTurnState>,
) -> Option<TurnLoopResult> {
    if cycles >= MAX_POST_TOOL_RECOVERY_CYCLES {
        tracing::warn!(
            cycles,
            "Post-tool recovery cycle cap reached; concluding turn \
             with deterministic fallback answer"
        );
        // In plan mode, repeated tool-free synthesis failures mean the
        // planning context is saturated. Mark the session recovery-exhausted
        // so the next turn does NOT re-force the interview (which would
        // re-research the still-huge context and loop forever). The call
        // below then finalizes the plan from gathered evidence.
        if let Some(plan_session) = plan_session.as_deref_mut() {
            plan_session.mark_recovery_exhausted();
        }
        return Some(
            complete_turn_after_failed_tool_free_recovery_with_events(
                working_history,
                stage,
                Some(err),
                salvaged_text,
                plan_session,
                plan_state,
                events,
                harness_state,
            )
            .await,
        );
    }
    None
}

#[cfg(test)]
mod tests;
