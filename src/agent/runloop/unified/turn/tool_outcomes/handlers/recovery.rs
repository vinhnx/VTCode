use anyhow::Result;
use serde_json::Value;

use crate::agent::runloop::unified::turn::context::{TurnContext, TurnHandlerOutcome, TurnLoopResult};

use super::ValidationResult;
use super::fallbacks::build_validation_error_content_with_fallback;

fn circuit_breaker_default_blocked(
    ctx: &mut TurnContext<'_>,
    tool_call_id: &str,
    canonical_tool_name: &str,
    fallback_tool: Option<String>,
    fallback_tool_args: Option<Value>,
) -> ValidationResult {
    ctx.push_tool_response(
        tool_call_id,
        Some(canonical_tool_name),
        build_validation_error_content_with_fallback(
            format!(
                "Tool '{canonical_tool_name}' is temporarily disabled due to high failure rate (Circuit Breaker OPEN)."
            ),
            "circuit_breaker",
            fallback_tool,
            fallback_tool_args,
        ),
    );
    ValidationResult::Blocked
}

pub(super) async fn apply_recovery_action(
    ctx: &mut TurnContext<'_>,
    tool_call_id: &str,
    action: crate::agent::runloop::unified::turn::recovery_flow::RecoveryAction,
) -> Result<Option<ValidationResult>> {
    use crate::agent::runloop::unified::turn::recovery_flow::RecoveryAction;

    match action {
        RecoveryAction::ResetAllCircuits => {
            ctx.circuit_breaker.reset_all();
            tracing::info!("Recovery: user chose Reset All & Retry");
            Ok(None)
        }
        RecoveryAction::Continue => {
            tracing::info!(action = ?action, "Recovery: user chose to continue");
            Ok(None)
        }
        RecoveryAction::SkipStep => {
            tracing::info!("Recovery: user chose Skip This Step");
            ctx.push_tool_response(
                tool_call_id,
                None,
                serde_json::json!({
                    "skipped": true,
                    "reason": "Skipped by user via recovery wizard. Try a different approach."
                })
                .to_string(),
            );
            Ok(Some(ValidationResult::Handled))
        }
        RecoveryAction::SaveAndExit => {
            tracing::info!("Recovery: user chose Save & Exit");
            Ok(Some(ValidationResult::Outcome(TurnHandlerOutcome::Break(TurnLoopResult::Exit))))
        }
    }
}

/// Attempt interactive recovery when a circuit breaker blocks a tool.
pub(crate) async fn try_interactive_circuit_recovery(
    ctx: &mut TurnContext<'_>,
    tool_call_id: &str,
    canonical_tool_name: &str,
    fallback_tool: Option<String>,
    fallback_tool_args: Option<Value>,
) -> Result<Option<ValidationResult>> {
    use crate::agent::runloop::unified::turn::recovery_flow;

    if ctx.full_auto || !ctx.error_recovery.read().await.can_prompt_user() {
        return Ok(Some(circuit_breaker_default_blocked(
            ctx,
            tool_call_id,
            canonical_tool_name,
            fallback_tool,
            fallback_tool_args,
        )));
    }

    let prompt_args = {
        let open_circuits = ctx.circuit_breaker.open_circuits();
        let recovery = ctx.error_recovery.read().await;
        recovery_flow::build_recovery_prompt(&open_circuits, &recovery.recent_errors).build()
    };
    ctx.error_recovery.write().await.mark_prompt_shown();

    let action = recovery_flow::execute_recovery_prompt(
        ctx.handle,
        ctx.session,
        &prompt_args,
        ctx.ctrl_c_state,
        ctx.ctrl_c_notify,
    )
    .await
    .ok()
    .and_then(|r| recovery_flow::parse_recovery_response(&r));

    let Some(action) = action else {
        return Ok(Some(circuit_breaker_default_blocked(
            ctx,
            tool_call_id,
            canonical_tool_name,
            fallback_tool,
            fallback_tool_args,
        )));
    };

    apply_recovery_action(ctx, tool_call_id, action).await
}
