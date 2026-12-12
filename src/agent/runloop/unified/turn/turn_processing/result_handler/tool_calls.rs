//! Tool-call outcome handling for a processed turn.

use super::*;

/// Handle a turn that produced tool calls: recovery-synthesis guard,
/// assistant-response recording, tool execution, and turn balancing.
#[allow(
    clippy::too_many_arguments,
    reason = "outcome handler mirrors the params fields it consumes"
)]
pub(super) async fn handle_tool_calls_result(
    ctx: &mut TurnProcessingContext<'_>,
    tool_calls: Vec<PreparedAssistantToolCall>,
    assistant_text: String,
    reasoning: Vec<vtcode_core::llm::providers::ReasoningSegment>,
    reasoning_details: Option<Vec<String>>,
    response_streamed: bool,
    step_count: usize,
    repeated_tool_attempts: &mut helpers::LoopTracker,
    turn_modified_files: &mut BTreeSet<PathBuf>,
    tool_repeat_limit: usize,
) -> Result<TurnHandlerOutcome> {
    if ctx.is_recovery_active() && ctx.recovery_pass_used() && ctx.recovery_is_tool_free() {
        // Preserve any accompanying prose so an exhausted-retries
        // fallback can salvage it instead of discarding the turn.
        if ctx.is_planning_active() {
            if ctx.try_planning_violation_repair(&assistant_text)? {
                return Ok(TurnHandlerOutcome::Continue);
            }
            return ctx
                .break_planning_recovery_with_handoff(
                    "the synthesis response attempted a tool call while tools were disabled",
                    (!assistant_text.trim().is_empty()).then_some(assistant_text.as_str()),
                )
                .await;
        }
        ctx.harness_state
            .record_recovery_rejected_synthesis(assistant_text.trim().to_string());
        return Ok(TurnHandlerOutcome::Break(TurnLoopResult::Blocked {
            reason: Some(RECOVERY_CONTRACT_VIOLATION_REASON.to_string()),
        }));
    }

    let assistant_text = if should_suppress_pre_tool_result_claim(&assistant_text, &tool_calls) {
        String::new()
    } else {
        assistant_text
    };
    let assistant_text_len = assistant_text.len();
    let reasoning_segments = reasoning.len();
    let reasoning_details_count = reasoning_details.as_ref().map_or(0, Vec::len);
    let history_len_before_assistant = ctx.working_history.len();
    ctx.handle_assistant_response(
        assistant_text,
        reasoning,
        reasoning_details,
        response_streamed,
        Some(uni::AssistantPhase::Commentary),
    )?;
    record_assistant_tool_calls(ctx.working_history, &tool_calls, history_len_before_assistant);
    tracing::info!(
        target: "vtcode.turn.metrics",
        metric = "tool_call_turn_start",
        run_id = %ctx.harness_state.run_id.0,
        turn_id = %ctx.harness_state.turn_id.0,
        tool_calls = tool_calls.len(),
        assistant_text_len,
        reasoning_segments,
        reasoning_details = reasoning_details_count,
        history_len = ctx.working_history.len(),
        "turn metric"
    );

    let outcome = {
        let mut t_ctx_inner = ToolOutcomeContext {
            ctx: &mut *ctx,
            repeated_tool_attempts: &mut *repeated_tool_attempts,
            turn_modified_files: &mut *turn_modified_files,
        };

        handle_tool_calls(&mut t_ctx_inner, &tool_calls).await?
    };

    if let Some(res) = outcome {
        tracing::info!(
            target: "vtcode.turn.metrics",
            metric = "tool_call_turn_outcome",
            run_id = %ctx.harness_state.run_id.0,
            turn_id = %ctx.harness_state.turn_id.0,
            outcome = "direct_break",
            "turn metric"
        );
        return Ok(res);
    }

    let balancer_outcome =
        handle_turn_balancer(&mut *ctx, step_count, &mut *repeated_tool_attempts, tool_repeat_limit).await;
    tracing::info!(
        target: "vtcode.turn.metrics",
        metric = "tool_call_turn_outcome",
        run_id = %ctx.harness_state.run_id.0,
        turn_id = %ctx.harness_state.turn_id.0,
        outcome = match &balancer_outcome {
            TurnHandlerOutcome::Continue => "continue",
            TurnHandlerOutcome::Break(_) => "break",
            TurnHandlerOutcome::SwitchPrimaryAgent(_) => "switch_primary_agent",
            TurnHandlerOutcome::SwitchPrimaryAgentWithPolicy { .. } => "switch_primary_agent",
            TurnHandlerOutcome::BreakWithPolicy { .. } => "break",
        },
        "turn metric"
    );
    Ok(balancer_outcome)
}
