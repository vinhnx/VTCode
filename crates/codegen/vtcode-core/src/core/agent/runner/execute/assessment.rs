//! Completion-assessment gate for the `execute_task` turn loop.
//!
//! Detects response loops, resolves completion candidates through tracker
//! and verification state, and force-continues text-only turns while the
//! task tracker still has incomplete steps.

use anyhow::Result;
use serde_json::json;
use vtcode_commons::diagnostics::{Diagnostic, DiagnosticSeverity};

use super::super::AgentRunner;
use super::super::completion::AssessmentResolution;
use super::super::continuation::{
    CompletionAssessment, ContinuationController, build_old_failure_prompt, build_verification_failure_payload,
    tracker_incomplete_continue_prompt, tracker_status_force_continue_eligible,
};
use crate::config::constants::tools;
use crate::core::agent::completion::{
    check_completion_candidate, check_for_response_loop, idle_reply_is_answer, is_repeated_response,
    review_reply_is_answer,
};
use crate::core::agent::events::ExecEventRecorder;
use crate::core::agent::runtime::AgentRuntime;
use crate::core::agent::task::{Task, TaskOutcome};
use crate::exec::events::HarnessEventKind;
use crate::exec::events::planning::{PlanningOutcome, PlanningRecoverySnapshot};
use crate::llm::provider::{LLMResponse, ToolCall};
use crate::utils::colors::style;

/// How often one task may be asked to verify its own change before it ends
/// unverified.
const MAX_CORRECTIVE_CONTINUATIONS: u8 = 2;

/// Ends every request for a check: removing a test is a code change, so a model
/// that tidies its test away loses the result it was asked for.
const KEEP_ADDED_TESTS: &str =
    "Keep any test you add to the project: deleting it afterwards changes the code and cancels the result.";

/// Mutable completion-gate state threaded through turn assessment.
pub(super) struct CompletionGate<'a> {
    pub runtime: &'a mut AgentRuntime,
    pub event_recorder: &'a mut ExecEventRecorder,
    pub response: &'a LLMResponse,
    pub effective_tool_calls: &'a Option<Vec<ToolCall>>,
    pub planning_recovery: &'a PlanningRecoverySnapshot,
    pub provider_name: &'a str,
    pub turn_model: &'a str,
    pub turn: usize,
    pub effective_task: &'a Task,
    pub continuation_controller: &'a mut ContinuationController,
    pub verification_recovery_used: &'a mut bool,
    /// Corrective continuations spent on pending-verification accepts
    /// (auto_execute off). Separate from `verification_recovery_used`
    /// (Verify-arm recovery) so the two recoveries cannot starve each other.
    pub corrective_continuations_used: &'a mut u8,
    pub orchestration_enabled: bool,
    pub revision_rounds_used: &'a mut usize,
    pub max_revision_rounds: usize,
    pub should_write_blocked_handoff: &'a mut bool,
    pub forced_continuation: &'a mut bool,
    /// The response is a final `message_user` post: always a completion candidate.
    pub final_post: bool,
}

/// How the turn loop proceeds after the completion gate.
pub(super) enum CompletionGateFlow {
    FallThrough,
    Break,
    ReturnErr(anyhow::Error),
}

impl AgentRunner {
    /// Run the completion-assessment gate for a text-only turn.
    pub(super) async fn assess_completion_gate(&mut self, gate: CompletionGate<'_>) -> Result<CompletionGateFlow> {
        let CompletionGate {
            runtime,
            event_recorder,
            response,
            effective_tool_calls,
            planning_recovery,
            provider_name,
            turn_model,
            turn,
            effective_task,
            continuation_controller,
            verification_recovery_used,
            corrective_continuations_used,
            orchestration_enabled,
            revision_rounds_used,
            max_revision_rounds,
            should_write_blocked_handoff,
            forced_continuation,
            final_post,
        } = gate;
        if runtime.state.loop_synthesis_pending {
            // The tool-free turn after a hard loop stop is final whatever it says.
            runtime.state.loop_synthesis_pending = false;
            runtime.state.is_completed = true;
            runtime.state.outcome = TaskOutcome::LoopDetected;
            return Ok(CompletionGateFlow::Break);
        }
        if !*forced_continuation
            && !runtime.state.is_completed
            && effective_tool_calls.as_ref().is_none_or(|tool_calls| tool_calls.is_empty())
            && !response.content_text().trim().is_empty()
        {
            // A validated persisted plan may repeat a previously truncated draft.
            // Its successful repair is progress, even when the public text matches.
            let repeated_reply = planning_recovery.outcome != PlanningOutcome::AwaitingApproval
                && is_repeated_response(response.content_text(), &runtime.state);
            let reply_is_answer = if self.tool_registry.is_inspection_only() {
                review_reply_is_answer(response.content_text())
            } else {
                idle_reply_is_answer(response.content_text())
            };
            // A restated answer is usually the model repeating itself because
            // nothing accepted it: assess it once (below) and only stop as a
            // loop if it repeats after that. A restated non-answer (question,
            // stuck report, preamble) is never assessed, so it loops at once.
            if repeated_reply
                && (runtime.state.idle_completion_assessed || !reply_is_answer)
                && check_for_response_loop(response.content_text(), &mut runtime.state)
            {
                self.record_diagnostic(
                    event_recorder,
                    &Diagnostic {
                        severity: DiagnosticSeverity::Warning,
                        code: "agent.response_loop".into(),
                        summary: "Repeated assistant responses stopped this task.".into(),
                        agent_details: json!({"provider": provider_name, "model": turn_model, "turn": turn + 1,
                        "outcome": "loop_detected"})
                        .to_string(),
                        correlation_id: format!("agent:{}:response-loop", self.session_id),
                        actions: vec![],
                    },
                );
                runtime.state.outcome = TaskOutcome::LoopDetected;
                return Ok(CompletionGateFlow::Break);
            }

            // The last reply an idle stretch allows, or a restated one, may be
            // the model's answer even without a completion phrase: assess it
            // once. `idle_reply_is_answer` keeps questions, unresolved work,
            // stuck reports, and safety handoffs out, because an assessment
            // that skips continuation (no adopted tracker, continuation off)
            // accepts the reply as success without further gates.
            //
            // A run that nothing will continue (continuation off, review,
            // planning) takes its first finished answer: asking again could
            // only make the model repeat it.
            let settles_now = !continuation_controller.continuation_enabled()
                && matches!(response.finish_reason, crate::llm::provider::FinishReason::Stop);
            let idle_limit = self.config().agent.idle_turn_limit;
            let final_idle_reply = !runtime.state.idle_completion_assessed
                && (repeated_reply
                    || settles_now
                    || runtime.state.consecutive_idle_turns.saturating_add(1) >= idle_limit)
                && reply_is_answer;
            if final_idle_reply {
                runtime.state.idle_completion_assessed = true;
            }
            // An answer given once the adopted checklist is complete finishes
            // the run: asking again only makes the model repeat its checks.
            let tracker_adopted = self.tool_registry.tracker_adopted_for_request();
            let answers_finished_checklist = reply_is_answer
                && tracker_adopted
                && matches!(response.finish_reason, crate::llm::provider::FinishReason::Stop)
                && continuation_controller
                    .incomplete_tracker_labels(tracker_adopted)
                    .await?
                    .is_empty();
            if final_post
                || final_idle_reply
                || answers_finished_checklist
                || (self.tool_registry.is_planning_active()
                    && matches!(response.finish_reason, crate::llm::provider::FinishReason::Stop))
                || check_completion_candidate(response.content_text())
                || self.tool_registry.completion_verification_pending()
            {
                self.runner_println(format_args!(
                    "[{}] {}",
                    self.agent_type,
                    style("Completion candidate detected; checking tracker and verification state.")
                        .green()
                        .bold()
                ));
                let mut assessment = continuation_controller
                    .assess_completion(effective_task, &runtime.state, self.tool_registry.tracker_adopted_for_request())
                    .await?;

                // `auto_execute = false` disables automatic (default-detected)
                // verification execution, matching its config contract.
                // Explicit tracker-required commands still run through the
                // Verify arm below.
                let verification_auto_execute = self.config().agent.harness.verification.auto_execute;
                // Set when the harness has no command of its own to run, so the
                // model has to name the check that fits its change.
                let mut needs_model_verifier = false;
                if verification_auto_execute
                    && self.tool_registry.completion_verification_pending()
                    && !matches!(assessment, CompletionAssessment::Continue { .. })
                {
                    let mut commands = match &assessment {
                        CompletionAssessment::Verify { commands } => commands.clone(),
                        _ => Vec::new(),
                    };
                    if commands.is_empty() {
                        commands = self.tool_registry.missing_required_completion_verifiers();
                    }
                    if commands.is_empty() {
                        let override_command =
                            self.config().agent.harness.verification.default_verifier_override.as_deref();
                        commands = override_command
                            .filter(|command| {
                                crate::tools::tool_intent::classify_shell_activity(
                                    tools::EXEC_COMMAND,
                                    &json!({"cmd":command}),
                                ) == crate::tools::tool_intent::ShellActivity::Verification
                            })
                            .map(str::to_owned)
                            .or_else(|| crate::tools::tool_intent::default_verifier_for_workspace(&self._workspace))
                            .into_iter()
                            .collect();
                    }
                    if !commands.is_empty() {
                        assessment = CompletionAssessment::Verify { commands };
                    } else if *corrective_continuations_used < MAX_CORRECTIVE_CONTINUATIONS {
                        needs_model_verifier = true;
                    } else {
                        runtime.state.outcome =
                            TaskOutcome::failed(self.tool_registry.unverified_completion_reason(), vec![], None, None);
                        *should_write_blocked_handoff = true;
                        return Ok(CompletionGateFlow::Break);
                    }
                }

                // Embedder waiver (eval): outcome grading is external, so
                // tracker/auto verifiers never run on this path.
                if matches!(assessment, CompletionAssessment::Verify { .. })
                    && self.tool_registry.completion_verification_waived()
                {
                    assessment = CompletionAssessment::Accept;
                }

                // With auto_execute off, or with no command the harness could
                // run itself, pending verification converts an accept into a
                // corrective continuation instead of an instant unverified
                // failure: the model runs the verifier itself, and the run
                // still fails closed if it never does within the turn budget.
                if needs_model_verifier
                    || (!verification_auto_execute
                        && *corrective_continuations_used < MAX_CORRECTIVE_CONTINUATIONS
                        && self.tool_registry.completion_verification_pending()
                        && matches!(assessment, CompletionAssessment::Accept | CompletionAssessment::SkipAccept { .. }))
                {
                    // Bounded corrective continuations: if the model still
                    // finishes without evidence, finalize fails closed with
                    // the pending reason instead of looping to max_turns.
                    *corrective_continuations_used += 1;
                    let verifier_hint = self
                        .tool_registry
                        .missing_required_completion_verifiers()
                        .into_iter()
                        .next()
                        .or_else(|| {
                            self.config()
                                .agent
                                .harness
                                .verification
                                .default_verifier_override
                                .as_deref()
                                .filter(|command| {
                                    crate::tools::tool_intent::classify_shell_activity(
                                        tools::EXEC_COMMAND,
                                        &json!({"cmd":command}),
                                    ) == crate::tools::tool_intent::ShellActivity::Verification
                                })
                                .map(str::to_owned)
                        })
                        .or_else(|| crate::tools::tool_intent::default_verifier_for_workspace(&self._workspace));
                    let prompt = match verifier_hint {
                        Some(command) => format!(
                            "Changed code has no current-generation verifier evidence. Run `{command}` (or an exact verifier for this change), observe terminal exit zero, then finish. {KEEP_ADDED_TESTS}"
                        ),
                        None => format!(
                            "Changed code has no current-generation verifier evidence. Run an exact verifier command for this change as a standalone command, such as {}, observe terminal exit zero, then finish. {KEEP_ADDED_TESTS}",
                            crate::tools::tool_intent::GENERIC_VERIFIER_DESCRIPTION
                        ),
                    };
                    assessment = CompletionAssessment::Continue {
                        reason: self.tool_registry.unverified_completion_reason(),
                        prompt,
                    };
                }

                // Verify requires running verification commands before
                // re-dispatching the after_verification result through the
                // same helper. All other variants are resolved directly.
                if let CompletionAssessment::Verify { commands } = &assessment {
                    event_recorder.harness_event(
                        HarnessEventKind::VerificationStarted,
                        Some(format!("Running verification: {}", commands.join(", "))),
                        commands.first().cloned(),
                        None,
                        None,
                        None,
                        None,
                    );
                    let verification_results =
                        self.run_verification_commands(commands, event_recorder, runtime).await?;
                    self.emit_verification_outcome(event_recorder, commands, &verification_results);
                    if matches!(runtime.state.outcome, TaskOutcome::Cancelled) {
                        return Ok(CompletionGateFlow::Break);
                    }

                    let mut post_verification =
                        continuation_controller.after_verification(&verification_results).await?;
                    if let CompletionAssessment::Continue { reason, .. } = &post_verification {
                        let policy = &self.config().agent.harness.verification;
                        if *verification_recovery_used
                            || !policy.auto_execute
                            || policy.in_turn_attempts == 0
                            || policy.cross_turn_turns == 0
                            || policy.max_consecutive_failures <= 1
                        {
                            let evidence = verification_results
                                .iter()
                                .find(|result| !result.success || result.exit_code != Some(0))
                                .map(build_verification_failure_payload)
                                .unwrap_or_else(|| reason.clone());
                            let evidence = vtcode_commons::formatting::truncate_byte_budget(
                                &evidence,
                                2000,
                                "\n[verification evidence truncated]",
                            );
                            runtime.state.outcome = TaskOutcome::failed(
                                format!("Unverified: completion verification did not pass. {evidence}"),
                                vec![],
                                None,
                                None,
                            );
                            *should_write_blocked_handoff = true;
                            return Ok(CompletionGateFlow::Break);
                        }
                        *verification_recovery_used = true;
                    }
                    if let CompletionAssessment::Continue { prompt, .. } = &mut post_verification
                        && let Some(failure) = verification_results.iter().find(|result| !result.success)
                    {
                        let comparison = self
                            .compare_with_code_before_task(
                                failure,
                                continuation_controller.start_commit(),
                                event_recorder,
                                runtime,
                            )
                            .await;
                        if matches!(runtime.state.outcome, TaskOutcome::Cancelled) {
                            return Ok(CompletionGateFlow::Break);
                        }
                        if let Some(comparison) = comparison {
                            *prompt = build_old_failure_prompt(failure, &comparison);
                            runtime.state.push_warning(comparison.warning(&failure.command));
                        }
                    }
                    match self
                        .resolve_completion_assessment(
                            post_verification,
                            &verification_results,
                            effective_task,
                            runtime,
                            event_recorder,
                            orchestration_enabled,
                            revision_rounds_used,
                            max_revision_rounds,
                            should_write_blocked_handoff,
                        )
                        .await?
                    {
                        AssessmentResolution::Break => return Ok(CompletionGateFlow::Break),
                        AssessmentResolution::ForceContinue => {
                            *forced_continuation = true;
                        }
                        // `after_verification` never yields `Verify`.
                        AssessmentResolution::VerifyNotHandled => {}
                    }
                } else {
                    match self
                        .resolve_completion_assessment(
                            assessment,
                            &[],
                            effective_task,
                            runtime,
                            event_recorder,
                            orchestration_enabled,
                            revision_rounds_used,
                            max_revision_rounds,
                            should_write_blocked_handoff,
                        )
                        .await?
                    {
                        AssessmentResolution::Break => return Ok(CompletionGateFlow::Break),
                        AssessmentResolution::ForceContinue => {
                            *forced_continuation = true;
                        }
                        AssessmentResolution::VerifyNotHandled => {
                            // Verify is handled in the if-branch above;
                            // the helper only returns this for Verify.
                            return Ok(CompletionGateFlow::ReturnErr(anyhow::anyhow!(
                                "unexpected VerifyNotHandled from assess_completion"
                            )));
                        }
                    }
                }
            } else {
                // Tracker-aware status continuation: text-only responses
                // that are not completion candidates still must not end
                // the run while the task tracker has incomplete steps.
                //
                // Use a read-only tracker probe — never `assess_completion`
                // — so status text cannot create/complete the internal
                // scaffold or invent a pending verify step under
                // ContinuationPolicy::All.
                let tracker_auto_continue = self.config().agent.harness.continuation.auto_continue_tracker;
                let idle_limit_hit = runtime.state.consecutive_idle_turns >= idle_limit;
                let asks_user = response.content_text().contains('?');
                if tracker_auto_continue && !idle_limit_hit && !asks_user {
                    let status_text = response.content_text();
                    let safety_handoff =
                        crate::core::agent::completion::tracker_final_text_is_safety_handoff(status_text);
                    if !safety_handoff {
                        let incomplete = continuation_controller
                            .incomplete_tracker_labels(self.tool_registry.tracker_adopted_for_request())
                            .await?;
                        if !incomplete.is_empty() {
                            let joined = incomplete.join(", ");
                            let reason = format!("Task tracker is incomplete: {joined}.");
                            if tracker_status_force_continue_eligible(
                                tracker_auto_continue,
                                idle_limit_hit,
                                asks_user,
                                &reason,
                            ) {
                                let prompt = tracker_incomplete_continue_prompt(&joined);
                                self.runner_println(format_args!(
                                    "[{}] {}: {}",
                                    self.agent_type,
                                    style("[TRACKER CONTINUE]").yellow().bold(),
                                    reason
                                ));
                                // Not a forced continuation: the loop continues
                                // while turns remain, and a nag must still count
                                // as an idle turn or `idle_limit_hit` above can
                                // never bound it.
                                runtime.state.add_synthetic_user_message(prompt);
                            }
                        }
                    }
                }
            }
        }
        Ok(CompletionGateFlow::FallThrough)
    }
}
