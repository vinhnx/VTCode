//! Empty-response outcome handling for a processed turn.

use super::*;

/// Handle a turn that produced no actionable output: advance or exhaust
/// the recovery pass according to the classified failure shape.
pub(super) async fn handle_empty_result(
    ctx: &mut TurnProcessingContext<'_>,
    facts: crate::agent::runloop::unified::turn::context::NoOutputFacts,
) -> Result<TurnHandlerOutcome> {
    if ctx.is_recovery_active() && ctx.recovery_pass_used() {
        let recovery_mode = if ctx.recovery_is_tool_free() {
            RecoveryMode::ToolFreeSynthesis
        } else {
            RecoveryMode::ToolEnabledRetry
        };

        // Planning gets one deterministic tool-free synthesis after
        // the second empty response. Do not spend another retry here:
        // an empty synthesis must become a resumable blocked handoff,
        // not another request cycle.
        if ctx.is_planning_active() && matches!(recovery_mode, RecoveryMode::ToolEnabledRetry) {
            ctx.finish_recovery_pass();
            ctx.switch_to_tool_free_recovery();
            let directive = planning_empty_response_synthesis_directive(
                ctx.working_history,
                ctx.tool_registry.workspace_root().as_path(),
            );
            ctx.push_system_message(directive);
            ctx.renderer
                .line(
                    MessageStyle::Info,
                    "[!] Two empty planning responses detected; scheduling one tool-free plan synthesis pass.",
                )
                .unwrap_or(());
            tracing::warn!("Two empty planning responses received; scheduling bounded tool-free plan synthesis.");
            return Ok(TurnHandlerOutcome::Continue);
        }

        if ctx.is_planning_active() && matches!(recovery_mode, RecoveryMode::ToolFreeSynthesis) {
            // A violated synthesis that still carried plan-like prose
            // gets the same bounded validation-repair as tagged
            // drafts instead of an immediate handoff. Junk prose
            // falls through to the handoff below.
            if facts.dropped_tool_calls
                && let Some(voided) = facts.voided_text.as_deref()
                && ctx.try_planning_violation_repair(voided)?
            {
                return Ok(TurnHandlerOutcome::Continue);
            }
            // Every response failure uses the same persisted admission
            // allowance; private reasoning never becomes a draft.
            if ctx.try_planning_empty_output_salvage(&facts)? {
                return Ok(TurnHandlerOutcome::Continue);
            }
            // Keep the detail honest: only a response with neither
            // tokens nor tool calls may claim plain emptiness.
            // Structured classification retains the actual failure shape.
            let detail = if facts.dropped_tool_calls {
                "the synthesis response attempted native tool calls on a tool-free pass".to_string()
            } else if facts.reasoning_only {
                "the synthesis returned private reasoning without final content".to_string()
            } else if facts.has_completion_tokens() {
                crate::agent::runloop::unified::turn::context::planning_tokens_without_content_handoff_detail(
                    facts.completion_tokens,
                )
            } else {
                crate::agent::runloop::unified::turn::context::PLANNING_RECOVERY_EMPTY_SYNTHESIS_DETAIL.to_string()
            };
            return ctx.break_planning_recovery_with_handoff(&detail, None).await;
        }
        let recovery_reason = if ctx.recovery_is_tool_free() {
            "Recovery mode requested a final synthesis pass, but the model returned no answer."
        } else {
            "Recovery retry requested another autonomous pass, but the model still returned no answer."
        };
        let fallback_message = recovery_empty_response_fallback_message(recovery_mode);

        let final_fallback = if fallback_message.trim().is_empty() {
            recovery_empty_fallback_safety_message(recovery_mode)
        } else {
            fallback_message
        };
        let final_fallback =
            budget_recovery_final_response(ctx.is_planning_active(), ctx.harness_state).unwrap_or(final_fallback);
        ctx.harness_state.mark_final_response_fallback();
        ctx.handle_assistant_response(
            final_fallback.clone(),
            Vec::new(),
            None,
            false,
            Some(uni::AssistantPhase::FinalAnswer),
        )?;
        ctx.finish_recovery_pass();
        tracing::warn!(
            mode = ?recovery_mode,
            reason = recovery_reason,
            fallback_chars = final_fallback.len(),
            "Recovery pass returned no content; emitted deterministic fallback answer."
        );
        return Ok(TurnHandlerOutcome::Break(TurnLoopResult::Completed { plan_approved_execution_pending: false }));
    }

    let recovery_mode =
        empty_response_recovery_mode(ctx.working_history, ctx.is_planning_active(), ctx.is_approved_plan_execution());
    let recovery_reason = empty_response_recovery_reason(recovery_mode).to_string();
    ctx.activate_recovery_with_mode(recovery_reason.clone(), recovery_mode);
    ctx.renderer
        .line(MessageStyle::Info, empty_response_notice(recovery_mode))
        .unwrap_or(());
    ctx.working_history.push(uni::Message::system(recovery_reason));

    Ok(TurnHandlerOutcome::Continue)
}
