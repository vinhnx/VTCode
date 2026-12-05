//! Finish a turn after tool-free recovery failed, including the planning-mode
//! notice policy and best-effort persistence of a salvaged plan.

use vtcode_core::llm::provider as uni;

use super::super::RECOVERY_CONTRACT_VIOLATION_REASON;
use super::super::responses::{
    PLANNING_BUDGET_EXHAUSTED_NO_DRAFT_NOTICE, PLANNING_BUDGET_EXHAUSTED_USER_NOTICE,
    PLANNING_INTERVIEW_DENIED_NO_DRAFT_NOTICE, PLANNING_RECOVERY_EXHAUSTED_NO_DRAFT_NOTICE,
    PLANNING_RECOVERY_EXHAUSTED_USER_NOTICE, PLANNING_RECOVERY_SYNTHESIS_FALLBACK,
    PLANNING_RECOVERY_SYNTHESIS_FALLBACK_NO_INTERVIEW, PLANNING_RECOVERY_SYNTHESIS_FALLBACK_NO_RETRY,
    RECOVERY_SYNTHESIS_FALLBACK_FINAL_ANSWER,
};
use super::failure::is_transient_recovery_error;
use super::fallback::{build_recovery_fallback, plan_mode_recovery_fallback};
use super::{PlanRecoveryEventContext, ready_plan_text};
use crate::agent::runloop::unified::planning_workflow::{
    PlanningWorkflowState, emit_plan_ready_events, persist_plan_draft, persisted_plan_is_ready,
};
use crate::agent::runloop::unified::planning_workflow_state::{
    PLANNING_WORKFLOW_NO_APPROVAL_READY_PLAN_HINT, PlanningWorkflowSessionState, short_confirmation_hint,
};
use crate::agent::runloop::unified::run_loop_context::HarnessTurnState;
use crate::agent::runloop::unified::turn::context::TurnLoopResult;

/// The exhaustion state of the planning session that determines which
/// final-answer notice the recovery path emits. Extracted from the nested
/// if/else chain that previously lived inline in
/// `complete_turn_after_failed_tool_free_recovery_with_events` so all six
/// combinations are independently testable without async harness state
/// (checkpoint turn_902 was caused by the wrong combination firing — the
/// ready-draft prompt was shown when no draft existed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum PlanningRecoveryOutcome {
    BudgetExhausted { plan_ready: bool },
    RecoveryExhausted { plan_ready: bool },
    InterviewDenied { plan_ready: bool },
}

impl PlanningRecoveryOutcome {
    /// Build the outcome from the live session state and readiness flag.
    /// Reads only (`&self` methods on the session) — no mutation, no I/O.
    pub(super) fn from_session(session: &PlanningWorkflowSessionState, plan_ready: bool) -> Self {
        if session.is_budget_exhausted() {
            Self::BudgetExhausted { plan_ready }
        } else if session.is_recovery_exhausted() {
            Self::RecoveryExhausted { plan_ready }
        } else {
            Self::InterviewDenied { plan_ready }
        }
    }
}

/// Pure mapping from a planning-recovery outcome to the user-facing notice.
/// No side effects, no async, no I/O — the message policy lives here so the
/// async orchestration function only decides *whether* to finalize, not *what*
/// message to show. The critical invariant: a ready-draft prompt (promising
/// "Review the plan below" with `yes`/`implement`/`no`/`edit` choices) is
/// returned ONLY when `plan_ready == true`. When no draft was persisted the
/// no-draft variants are used instead, which are consistent with the appended
/// `PLANNING_WORKFLOW_NO_APPROVAL_READY_PLAN_HINT`.
pub(super) fn planning_finalize_notice(outcome: PlanningRecoveryOutcome) -> &'static str {
    match outcome {
        PlanningRecoveryOutcome::BudgetExhausted { plan_ready: true } => PLANNING_BUDGET_EXHAUSTED_USER_NOTICE,
        PlanningRecoveryOutcome::BudgetExhausted { plan_ready: false } => PLANNING_BUDGET_EXHAUSTED_NO_DRAFT_NOTICE,
        PlanningRecoveryOutcome::RecoveryExhausted { plan_ready: true } => PLANNING_RECOVERY_EXHAUSTED_USER_NOTICE,
        PlanningRecoveryOutcome::RecoveryExhausted { plan_ready: false } => PLANNING_RECOVERY_EXHAUSTED_NO_DRAFT_NOTICE,
        PlanningRecoveryOutcome::InterviewDenied { plan_ready: true } => {
            PLANNING_RECOVERY_SYNTHESIS_FALLBACK_NO_INTERVIEW
        }
        PlanningRecoveryOutcome::InterviewDenied { plan_ready: false } => PLANNING_INTERVIEW_DENIED_NO_DRAFT_NOTICE,
    }
}

/// Outcome of the best-effort salvaged-plan persistence in plan-mode recovery.
pub(super) struct SalvagedPlanPersistence {
    /// The salvaged prose, kept only when persistence passed the readiness gate.
    persisted_salvage: Option<String>,
    /// The recovered `<proposed_plan>` text, when one was persisted.
    recovered_plan_text: Option<String>,
    /// Whether the session plan file holds a validated, ready draft.
    persisted_plan_ready: bool,
}

/// Best-effort persistence of a salvaged `<proposed_plan>`: write failures are
/// logged and never dead-end the turn, and the salvaged prose is only surfaced
/// when persistence passed the readiness gate.
pub(super) async fn persist_salvaged_plan(
    plan_state: Option<&PlanningWorkflowState>,
    salvaged_text: Option<&str>,
) -> SalvagedPlanPersistence {
    let mut persisted_salvage = None;
    let mut recovered_plan_text = None;
    if let (Some(state), Some(salvaged)) = (plan_state, salvaged_text)
        && let Some(plan_text) = ready_plan_text(salvaged)
    {
        match persist_plan_draft(state, &plan_text).await {
            Ok(persisted) if persisted.validation.is_ready() && persisted_plan_is_ready(state).await => {
                persisted_salvage = Some(plan_text.clone());
                recovered_plan_text = Some(plan_text);
            }
            Ok(_) => {
                tracing::warn!("plan-mode recovery: persisted salvage failed the readiness gate");
            }
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "plan-mode recovery: failed to persist salvaged plan to session plan file"
                );
            }
        }
    }
    let persisted_plan_ready = if let Some(state) = plan_state {
        persisted_plan_is_ready(state).await
    } else {
        false
    };
    SalvagedPlanPersistence {
        persisted_salvage,
        recovered_plan_text,
        persisted_plan_ready,
    }
}

#[cfg(test)]
pub(in super::super) async fn complete_turn_after_failed_tool_free_recovery(
    working_history: &mut Vec<uni::Message>,
    failure_stage: &str,
    err: Option<&anyhow::Error>,
    salvaged_text: Option<String>,
    plan_session: Option<&mut PlanningWorkflowSessionState>,
    plan_state: Option<&PlanningWorkflowState>,
) -> TurnLoopResult {
    complete_turn_after_failed_tool_free_recovery_with_events(
        working_history,
        failure_stage,
        err,
        salvaged_text,
        plan_session,
        plan_state,
        None,
        None,
    )
    .await
}

pub(in super::super) async fn complete_turn_after_failed_tool_free_recovery_with_events(
    working_history: &mut Vec<uni::Message>,
    failure_stage: &str,
    err: Option<&anyhow::Error>,
    salvaged_text: Option<String>,
    plan_session: Option<&mut PlanningWorkflowSessionState>,
    plan_state: Option<&PlanningWorkflowState>,
    events: Option<PlanRecoveryEventContext<'_>>,
    mut harness_state: Option<&mut HarnessTurnState>,
) -> TurnLoopResult {
    // This helper always concludes with a deterministic fallback answer, never
    // a confirmed model synthesis. Mark the fallback flag explicitly so the
    // outer turn loop converts the `Completed` into a resumable `Blocked`
    // without relying on the `!rendered` heuristic in
    // `ensure_completed_turn_response` (which mislabels valid streamed model
    // answers that simply missed the render flag as fallbacks).
    if let Some(state) = harness_state.as_mut() {
        state.mark_final_response_fallback();
    }
    // In plan mode, the recovery salvage (the inline `<proposed_plan>` the model
    // produced) must be persisted to the session plan file even though tools
    // were disabled during the tool-free recovery pass. Otherwise the plan
    // exists only in chat history while the user-facing notices promise it is
    // "preserved in the session plan file (.vtcode/plans/)". Best-effort: a
    // write failure is logged and must never dead-end the turn.
    let mut plan_session = plan_session;
    let SalvagedPlanPersistence {
        persisted_salvage,
        recovered_plan_text,
        persisted_plan_ready,
    } = persist_salvaged_plan(plan_state, salvaged_text.as_deref()).await;

    if let Some(event_context) = events
        && let (Some(session), Some(state), Some(plan_text)) =
            (plan_session.as_deref_mut(), plan_state, recovered_plan_text.as_deref())
    {
        if let Err(error) = emit_plan_ready_events(
            session,
            state,
            event_context.emitter,
            event_context.thread_id,
            event_context.turn_id,
            plan_text,
        )
        .await
        {
            tracing::warn!(%error, "failed to persist planning approval state");
            session.recovery.outcome = vtcode_core::exec::events::planning::PlanningOutcome::AwaitingInput;
            return TurnLoopResult::Blocked {
                reason: Some("planning persistence failed; awaiting input".into()),
            };
        }
    }

    // Plan mode: never dead-end. Preserve the planning session and re-force
    // the interview on the next turn (unless budget/recovery is exhausted).
    // A rejected synthesis usually leaves only a garbled recovery monologue
    // with tool-call markup stripped out — not a plan. We therefore only
    // surface the salvaged prose when it actually contains a `<proposed_plan>`
    // (a real, if partial, plan); otherwise we fall back to the structured
    // plan-aware message, which still lists the files read this turn, so we
    // never inject garbage as the proposed plan. See `plan_mode_recovery_fallback`.
    //
    // EXCEPTION:
    // If the budget is exhausted, do NOT mark interview as pending because no
    // further LLM calls are possible and re-forcing the interview would loop
    // forever. Instead, finalize the plan from gathered evidence.
    //
    // Transient (retryable) errors are intentionally NOT finalized here. The
    // interview-synthesis call now retries internally and falls back to an
    // adaptive interview, so re-forcing the interview on the next turn makes
    // forward progress instead of dead-ending. We keep the planning session
    // alive and preserve the research gathered this turn.
    let is_transient_error = err.is_some_and(is_transient_recovery_error);
    if let Some(plan_session) = plan_session {
        if plan_session.is_budget_exhausted()
            || plan_session.is_recovery_exhausted()
            || plan_session.is_interview_denied()
        {
            // NOTE: use the USER-facing notices here, not the `*_FINALIZE`
            // model directives. No LLM call follows this path, so a model
            // directive pushed as the final answer just shows the user a bare
            // instruction and dead-ends the turn (checkpoint turn_655). The
            // planning session stays alive, so append the confirmation hint —
            // the user can type `implement` to execute the drafted plan or
            // `keep planning` to revise it.
            // Select the user-facing notice through the pure policy function
            // so all six (exhaustion × draft-ready) combinations are
            // independently testable and the invariant — a ready-draft prompt
            // is shown ONLY when a plan was actually persisted — is enforced
            // in one place (turn_902).
            let outcome = PlanningRecoveryOutcome::from_session(plan_session, persisted_plan_ready);
            let finalize_message = planning_finalize_notice(outcome);
            let mut planning_fallback =
                plan_mode_recovery_fallback(persisted_salvage, finalize_message, working_history);
            planning_fallback.push_str("\n\n");
            if persisted_plan_ready {
                planning_fallback.push_str(short_confirmation_hint());
            } else {
                planning_fallback.push_str(PLANNING_WORKFLOW_NO_APPROVAL_READY_PLAN_HINT);
            }
            push_final_answer_if_absent(working_history, &planning_fallback);
            tracing::warn!(
                stage = failure_stage,
                budget_exhausted = plan_session.is_budget_exhausted(),
                recovery_exhausted = plan_session.is_recovery_exhausted(),
                interview_denied = plan_session.is_interview_denied(),
                "Plan-mode tool-free recovery failed; finalizing plan from gathered evidence."
            );
            return TurnLoopResult::Completed { plan_approved_execution_pending: false };
        }
        if recovered_plan_text.is_some() && persisted_plan_ready {
            plan_session.clear_interview_pending();
        } else {
            plan_session.mark_interview_pending();
        }
        let fallback_notice = if is_transient_error {
            PLANNING_RECOVERY_SYNTHESIS_FALLBACK
        } else {
            PLANNING_RECOVERY_SYNTHESIS_FALLBACK_NO_RETRY
        };
        let mut planning_fallback = plan_mode_recovery_fallback(persisted_salvage, fallback_notice, working_history);
        planning_fallback.push_str("\n\n");
        if persisted_plan_ready {
            planning_fallback.push_str(short_confirmation_hint());
        } else {
            planning_fallback.push_str(PLANNING_WORKFLOW_NO_APPROVAL_READY_PLAN_HINT);
        }
        push_final_answer_if_absent(working_history, &planning_fallback);
        tracing::warn!(
            stage = failure_stage,
            transient_error = is_transient_error,
            "Plan-mode tool-free recovery failed; marking interview pending for next turn."
        );
        return TurnLoopResult::Completed { plan_approved_execution_pending: false };
    }

    // Prefer prose salvaged from a rejected synthesis response over the
    // canned fallback string: a partially cleaned answer still reflects the
    // tool outputs gathered this turn, while the canned string discards them.
    if let Some(salvaged) = salvaged_text.filter(|text| !text.trim().is_empty()) {
        let answer = format!(
            "[!] Recovery synthesis was interrupted; best-effort answer below \
             (tool-call markup removed):\n\n{salvaged}"
        );
        push_final_answer_if_absent(working_history, &answer);
        tracing::warn!(
            stage = failure_stage,
            "Tool-free recovery failed; concluding turn with salvaged synthesis prose."
        );
        return TurnLoopResult::Completed { plan_approved_execution_pending: false };
    }

    let fallback = build_recovery_fallback(working_history, RECOVERY_SYNTHESIS_FALLBACK_FINAL_ANSWER);
    push_final_answer_if_absent(working_history, &fallback);

    tracing::warn!(
        stage = failure_stage,
        error = ?err,
        "Final tool-free recovery pass failed; concluding turn with deterministic fallback answer."
    );

    TurnLoopResult::Completed { plan_approved_execution_pending: false }
}

/// Push an `Assistant` `FinalAnswer` message only if the tail of
/// `working_history` does not already contain the same fallback text, so
/// repeated recovery attempts don't stack duplicate final answers.
pub(super) fn push_final_answer_if_absent(working_history: &mut Vec<uni::Message>, text: &str) {
    let already_present = working_history.iter().rev().take(3).any(|message| {
        message.role == uni::MessageRole::Assistant
            && message.phase == Some(uni::AssistantPhase::FinalAnswer)
            && message.content.as_text() == text
    });
    if !already_present {
        working_history
            .push(uni::Message::assistant(text.to_string()).with_phase(Some(uni::AssistantPhase::FinalAnswer)));
    }
}

#[cfg(test)]
pub(in super::super) async fn normalize_tool_free_recovery_break_outcome(
    working_history: &mut Vec<uni::Message>,
    outcome_result: TurnLoopResult,
    tool_free_recovery: bool,
    salvaged_text: Option<String>,
    plan_session: Option<&mut PlanningWorkflowSessionState>,
    plan_state: Option<&PlanningWorkflowState>,
) -> TurnLoopResult {
    normalize_tool_free_recovery_break_outcome_with_events(
        working_history,
        outcome_result,
        tool_free_recovery,
        salvaged_text,
        plan_session,
        plan_state,
        None,
        None,
    )
    .await
}

pub(in super::super) async fn normalize_tool_free_recovery_break_outcome_with_events(
    working_history: &mut Vec<uni::Message>,
    outcome_result: TurnLoopResult,
    tool_free_recovery: bool,
    salvaged_text: Option<String>,
    plan_session: Option<&mut PlanningWorkflowSessionState>,
    plan_state: Option<&PlanningWorkflowState>,
    events: Option<PlanRecoveryEventContext<'_>>,
    harness_state: Option<&mut HarnessTurnState>,
) -> TurnLoopResult {
    let should_fallback = tool_free_recovery
        && matches!(
            outcome_result,
            TurnLoopResult::Blocked {
                reason: Some(ref reason)
            } if reason == RECOVERY_CONTRACT_VIOLATION_REASON
        );

    if should_fallback {
        return complete_turn_after_failed_tool_free_recovery_with_events(
            working_history,
            "handle_turn_processing_result.tool_free_recovery_contract_violation",
            None,
            salvaged_text,
            plan_session,
            plan_state,
            events,
            harness_state,
        )
        .await;
    }

    outcome_result
}
