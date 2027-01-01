//! Tool execution entrypoints for ToolRegistry.

mod authorize;
mod dispatch;
mod execute;
mod gates;
mod preflight;
mod record;
mod route;

use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::future::Future;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{trace, warn};
use vtcode_commons::ErrorCategory;

use crate::config::constants::tools;
use crate::core::agent::harness_kernel::PreparedToolCall;
use crate::tool_policy::ToolExecutionDecision;
use crate::tools::error_messages::agent_execution;
use crate::tools::recovery_guidance::NEXT_ACTION_KEY;
use crate::tools::tool_intent;

use super::assembly::public_tool_name_candidates;
use super::execution_kernel;
use super::execution_stages::ToolRoute;
use super::mcp_facade::MCP_CIRCUIT;
use super::reentrancy::ToolReentrancyGuard;
use super::{
    ExecSettlementMode, ExecutionPolicySnapshot, ToolErrorType, ToolExecutionError, ToolExecutionOutcome,
    ToolExecutionRecord, ToolExecutionRequest, ToolRegistry,
};
use vtcode_config::constants::execution::{LOOP_THROTTLE_MAX_MS, LOOP_THROTTLE_REGISTRY_BASE_MS};

/// A repeated call let through because a verifier rerun may still be needed.
struct RepeatRecovery {
    generation: u64,
    repeat_count: usize,
    limit: usize,
}

/// Owned call state threaded through the execution stages. Built by
/// `prepare_call`, filled in by the preflight gates, then consumed by the
/// authorize, route, execute, and record stages.
struct CallContext {
    tool_name: String,
    display_name: String,
    requested_name: String,
    args: Value,
    args_for_recording: Value,
    context_snapshot: crate::tools::registry::execution_history::HarnessContextSnapshot,
    is_verification_command: bool,
    output_budget: super::spool_processing::OutputBudget,
    readonly_classification: bool,
    fresh_patch_read: bool,
    timeout_category: super::ToolTimeoutCategory,
    shared_circuit_breaker: Option<Arc<crate::tools::circuit_breaker::CircuitBreaker>>,
    repeat_recovery: Option<RepeatRecovery>,
    /// Remote tool name when the call is routed to an MCP server.
    mcp_tool: Option<String>,
    effective_timeout: Option<Duration>,
    execution_started_at: Instant,
    workspace_baseline: Option<super::workspace_fingerprint::WorkspaceFingerprint>,
    command_write_baseline: Option<crate::tools::edited_file_monitor::CommandWriteBaseline>,
}

impl ToolRegistry {
    async fn execute_tool_ref_internal(
        &self,
        name: &str,
        args: &Value,
        prevalidated: bool,
        exec_settlement_mode: ExecSettlementMode,
    ) -> Result<Value> {
        let mut ctx = self.prepare_call(name, args).await?;
        let _reentrancy_guard = self.check_tool_reentrancy(&ctx, prevalidated)?;
        ctx.readonly_classification = self.validate_preflight_and_planning(&ctx, prevalidated)?;
        self.admit_call(&mut ctx).await?;

        let execution_span = tracing::debug_span!(
            "tool_execution",
            tool = %ctx.tool_name,
            requested = %name,
            session_id = %ctx.context_snapshot.session_id,
            task_id = %ctx.context_snapshot.task_id.as_deref().unwrap_or("")
        );
        let _span_guard = execution_span.enter();

        self.warn_on_call_rate(&ctx);
        ctx.fresh_patch_read = self.consume_patch_recovery_read(&ctx.tool_name, &ctx.args);
        if let ControlFlow::Break(value) = self.check_loop_gate(&mut ctx).await {
            return Ok(value);
        }
        self.authorize_call(&mut ctx).await?;

        // Dropping the guard ends the PTY session, so it must outlive the call.
        let _pty_guard = match self.route_call(&mut ctx).await {
            ControlFlow::Break(value) => return Ok(value),
            ControlFlow::Continue(guard) => guard,
        };
        match self.execute_call(&mut ctx, exec_settlement_mode).await? {
            ControlFlow::Break(value) => Ok(value),
            ControlFlow::Continue(result) => self.record_outcome(&mut ctx, result).await,
        }
    }

    /// History stores the canonical pre-projection value; replay serves
    /// re-project per caller budget.
    fn record_success(&self, ctx: &CallContext, value: Value) {
        self.record_result(ctx, Ok(value));
    }

    fn record_failure(&self, ctx: &CallContext, message: impl Into<String>) {
        self.record_result(ctx, Err(message.into()));
    }

    fn record_result(&self, ctx: &CallContext, result: Result<Value, String>) {
        self.execution_history.add_record(ToolExecutionRecord::new(
            ctx.tool_name.clone(),
            ctx.args_for_recording.clone(),
            result,
        ));
    }
}
