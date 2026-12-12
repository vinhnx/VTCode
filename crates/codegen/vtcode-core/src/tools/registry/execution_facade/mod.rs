//! Tool execution entrypoints for ToolRegistry.

mod authorize;
mod dispatch;
mod execute;
mod gates;
mod optimizations;
mod preflight;
mod record;
mod route;
use crate::tools::recovery_guidance::NEXT_ACTION_KEY;
use gates::FailureRecorder;

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::future::Future;
use std::sync::Arc;
use std::time::Instant;
use tracing::{trace, warn};
use vtcode_commons::ErrorCategory;

use crate::config::constants::tools;
use crate::core::agent::harness_kernel::PreparedToolCall;
use crate::tool_policy::ToolExecutionDecision;
use crate::tools::error_messages::agent_execution;
use crate::tools::request_response::{ToolCallRequest, ToolCallResponse};
use crate::tools::tool_intent;
use crate::tools::unified_error::UnifiedErrorKind;
use crate::tools::unified_error::UnifiedToolError;

use super::assembly::public_tool_name_candidates;
use super::execution_kernel;
use super::reentrancy::ToolReentrancyGuard;
use super::{
    ExecSettlementMode, ExecutionPolicySnapshot, ToolErrorType, ToolExecutionError, ToolExecutionOutcome,
    ToolExecutionRecord, ToolExecutionRequest, ToolRegistry,
};
use vtcode_config::constants::execution::{LOOP_THROTTLE_MAX_MS, LOOP_THROTTLE_REGISTRY_BASE_MS};

fn loop_detection_block_payload(tool_name: &str, display_name: &str, repeat_count: usize, limit: usize) -> Value {
    let error = ToolExecutionError::new(
        tool_name.to_owned(),
        ToolErrorType::PolicyViolation,
        agent_execution::loop_detection_block_message(display_name, repeat_count as u64, None),
    );
    let mut payload = error.to_json_value();
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("loop_detected".into(), json!(true));
        obj.insert("repeat_count".into(), json!(repeat_count));
        obj.insert("limit".into(), json!(limit));
        obj.insert("tool".into(), json!(display_name));
        obj.insert(
            NEXT_ACTION_KEY.into(),
            json!("Identical calls to this tool are blocked. Use the data already in the conversation history; for different information, change the arguments or use another tool."),
        );
    }
    payload
}

/// Owned call state threaded through the execution stages. Built by
/// `prepare_call`, filled in by the preflight gates, then consumed by the
/// authorize, route, execute, and record stages.
struct CallContext {
    tool_name: String,
    tool_name_owned: String,
    display_name: String,
    requested_name: String,
    args: Value,
    args_for_recording: Value,
    context_snapshot: crate::tools::registry::execution_history::HarnessContextSnapshot,
    cached_tool: Option<Arc<dyn crate::tools::traits::Tool>>,
    is_verification_command: bool,
    output_budget: super::spool_processing::OutputBudget,
    readonly_classification: bool,
    fresh_patch_read: bool,
    timeout_category: super::ToolTimeoutCategory,
    timeout_category_label: Option<String>,
    base_timeout_ms: Option<u64>,
    adaptive_timeout_ms: Option<u64>,
    shared_circuit_breaker: Option<Arc<crate::tools::circuit_breaker::CircuitBreaker>>,
    repeat_recovery_generation: Option<u64>,
    loop_repeat_count: usize,
    loop_limit: usize,
    is_mcp_tool: bool,
    mcp_provider: Option<String>,
    mcp_tool_name: Option<String>,
    effective_timeout_ms: Option<u64>,
    middleware_req: Option<ToolCallRequest>,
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
        let (mut ctx, _pool_guard) = self.prepare_call(name, args).await?;
        let recorder =
            FailureRecorder::new(&self.execution_history, ctx.requested_name.clone(), ctx.context_snapshot.clone());
        let _reentrancy_guard = self.check_tool_reentrancy(
            &ctx.tool_name,
            &ctx.display_name,
            prevalidated,
            &ctx.args,
            &ctx.args_for_recording,
            &recorder,
        )?;

        ctx.readonly_classification = self.validate_preflight_and_planning(
            &ctx.tool_name,
            &ctx.display_name,
            &ctx.args,
            prevalidated,
            &ctx.args_for_recording,
            &recorder,
        )?;

        self.admit_call(&mut ctx).await?;

        let execution_span = tracing::debug_span!(
            "tool_execution",
            tool = %ctx.tool_name,
            requested = %name,
            session_id = %ctx.context_snapshot.session_id,
            task_id = %ctx.context_snapshot.task_id.as_deref().unwrap_or("")
        );
        let _span_guard = execution_span.enter();

        trace!(
            tool = %ctx.tool_name,
            session_id = %ctx.context_snapshot.session_id,
            task_id = %ctx.context_snapshot.task_id.as_deref().unwrap_or(""),
            "Executing tool with harness context"
        );

        if ctx.tool_name != name {
            trace!(
                requested = %name,
                canonical = %ctx.tool_name,
                "Resolved tool alias to canonical name"
            );
        }

        match self.run_loop_gate(&mut ctx, &recorder).await? {
            preflight::PreflightOutcome::EarlyReturn(value) => return Ok(value),
            preflight::PreflightOutcome::Proceed => {}
        }

        self.authorize_call(&mut ctx, &recorder).await?;

        let _pty_guard = match self.route_call(&mut ctx, &recorder).await {
            route::RouteOutcome::EarlyReturn(value) => return Ok(value),
            route::RouteOutcome::Proceed(guard) => guard,
        };

        // Execute the appropriate tool based on its type
        // The _pty_guard will automatically decrement the session count when dropped
        let result = match self.execute_call(&mut ctx, &recorder, exec_settlement_mode).await? {
            execute::ExecuteOutcome::EarlyReturn(value) => return Ok(value),
            execute::ExecuteOutcome::Completed(result) => result,
        };

        // Handle the execution result and record it
        self.record_outcome(&mut ctx, &recorder, result).await
    }
}
