//! Routing stage for `execute_tool_ref_internal`: resolve the execution
//! route, reject unknown tools, apply the MCP circuit breaker, and start
//! the PTY session. The orchestrator holds the returned PTY guard until the
//! call completes.

use super::super::pty::PtySessionGuard;
use super::*;
use crate::tools::circuit_breaker::OpenCircuit;

impl ToolRegistry {
    pub(super) async fn route_call(&self, ctx: &mut CallContext) -> ControlFlow<Value, Option<PtySessionGuard>> {
        match self.resolve_execution_route(&ctx.requested_name, &ctx.tool_name).await {
            ToolRoute::Missing { lookup_error } => {
                return ControlFlow::Break(self.unknown_tool_payload(ctx, lookup_error).await);
            }
            ToolRoute::Local => {
                trace!(tool = %ctx.tool_name, requested = %ctx.requested_name, "Resolved local tool route");
                return ControlFlow::Continue(None);
            }
            ToolRoute::Mcp { tool, provider } => {
                if let Err(open) = self.mcp_circuit_breaker.admit(MCP_CIRCUIT) {
                    return ControlFlow::Break(self.open_mcp_breaker_payload(ctx, provider, open));
                }
                ctx.mcp_tool = Some(tool);
            }
        }
        trace!(tool = %ctx.tool_name, requested = %ctx.requested_name, "Resolved MCP tool route");
        match self.start_pty_session() {
            Ok(guard) => ControlFlow::Continue(Some(guard)),
            Err(err) => {
                let message = "Failed to start PTY session";
                self.record_failure(ctx, message);
                let error = ToolExecutionError::with_original_error(
                    ctx.tool_name.clone(),
                    ToolErrorType::ExecutionError,
                    message.to_string(),
                    err.to_string(),
                );
                ControlFlow::Break(error.to_json_value())
            }
        }
    }

    pub(super) async fn unknown_tool_payload(&self, ctx: &CallContext, lookup_error: Option<anyhow::Error>) -> Value {
        if let Some(err) = lookup_error {
            let message = format!("Failed to resolve MCP tool '{}': {err}", ctx.display_name);
            self.record_failure(ctx, message.clone());
            return ToolExecutionError::with_original_error(
                ctx.tool_name.clone(),
                ToolErrorType::ExecutionError,
                message,
                err.to_string(),
            )
            .to_json_value();
        }
        let (all_tool_names, similar_tools) = self.public_tool_catalog_for_error(&ctx.requested_name).await;
        let suggestion = if similar_tools.is_empty() {
            String::new()
        } else {
            format!(" Did you mean: {}?", similar_tools.join(", "))
        };
        let message =
            format!("Unknown tool: {}. Available tools: {}.{suggestion}", ctx.display_name, all_tool_names.join(", "));
        self.record_failure(ctx, message.clone());
        ToolExecutionError::new(ctx.tool_name.clone(), ToolErrorType::ToolNotFound, message).to_json_value()
    }

    fn open_mcp_breaker_payload(&self, ctx: &CallContext, provider: Option<String>, open: OpenCircuit) -> Value {
        let error = ToolExecutionError::new(
            ctx.tool_name.clone(),
            ToolErrorType::ExecutionError,
            "MCP circuit breaker Open; skipping execution".to_string(),
        );
        let payload = json!({
            "error": error.to_json_value(),
            "circuit_breaker_state": "Open",
            "consecutive_failures": open.failures,
            "note": "MCP provider circuit breaker open; execution skipped",
            "last_failed_at_ago_ms": open.last_failure.elapsed().as_millis() as u64,
            "current_timeout_seconds": open.backoff.as_secs(),
            "mcp_provider": provider,
        });
        warn!(
            tool = %ctx.tool_name,
            payload = %payload,
            "Skipping MCP tool execution due to circuit breaker"
        );
        self.record_failure(ctx, "MCP circuit breaker Open; execution skipped");
        payload
    }
}
