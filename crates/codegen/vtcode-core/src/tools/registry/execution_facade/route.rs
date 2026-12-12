//! Routing stage for `execute_tool_ref_internal`: resolve the execution
//! route, reject unknown tools, apply the MCP circuit breaker, and start
//! the PTY session. The PTY guard is returned to the orchestrator, which
//! holds it until the call completes so cleanup timing is unchanged.

use super::*;

pub(super) enum RouteOutcome {
    EarlyReturn(Value),
    Proceed(Option<super::super::pty::PtySessionGuard>),
}

impl ToolRegistry {
    pub(super) async fn route_call(&self, ctx: &mut CallContext, recorder: &FailureRecorder<'_>) -> RouteOutcome {
        let super::super::execution_stages::ExecutionRoute {
            route:
                super::super::execution_stages::ToolRoute {
                    needs_pty,
                    tool_exists,
                    is_mcp: is_mcp_tool,
                    mcp_provider,
                    mcp_tool_name,
                },
            mcp_lookup_error,
        } = self.resolve_execution_route(&ctx.requested_name, &ctx.tool_name).await;
        ctx.is_mcp_tool = is_mcp_tool;
        ctx.mcp_provider = mcp_provider;
        ctx.mcp_tool_name = mcp_tool_name;

        // If tool doesn't exist in either registry, return an error
        if !tool_exists {
            if let Some(err) = mcp_lookup_error {
                let error = ToolExecutionError::with_original_error(
                    ctx.tool_name_owned.clone(),
                    ToolErrorType::ExecutionError,
                    format!("Failed to resolve MCP tool '{}': {err}", ctx.display_name),
                    err.to_string(),
                );

                recorder.record(
                    ctx.tool_name_owned.clone(),
                    ctx.is_mcp_tool,
                    ctx.mcp_provider.clone(),
                    ctx.args_for_recording.clone(),
                    format!("Failed to resolve MCP tool '{}': {err}", ctx.display_name),
                    ctx.timeout_category_label.clone(),
                    ctx.base_timeout_ms,
                    ctx.adaptive_timeout_ms,
                    None,
                    false,
                );

                return RouteOutcome::EarlyReturn(error.to_json_value());
            }

            let (all_tool_names, similar_tools) = self.public_tool_catalog_for_error(&ctx.requested_name).await;
            let suggestion = if !similar_tools.is_empty() {
                format!(" Did you mean: {}?", similar_tools.join(", "))
            } else {
                String::new()
            };
            let available_tool_list = all_tool_names.join(", ");
            let message =
                format!("Unknown tool: {}. Available tools: {available_tool_list}.{suggestion}", ctx.display_name);
            let error =
                ToolExecutionError::new(ctx.tool_name_owned.clone(), ToolErrorType::ToolNotFound, message.clone());

            recorder.record(
                ctx.tool_name_owned.clone(),
                ctx.is_mcp_tool,
                ctx.mcp_provider.clone(),
                ctx.args_for_recording.clone(),
                message,
                ctx.timeout_category_label.clone(),
                ctx.base_timeout_ms,
                ctx.adaptive_timeout_ms,
                None,
                false,
            );

            return RouteOutcome::EarlyReturn(error.to_json_value());
        }

        // MP-3: Circuit breaker check for MCP tools
        if ctx.is_mcp_tool && !self.mcp_circuit_breaker.allow_request() {
            let diag = self.mcp_circuit_breaker.diagnostics();
            let error = ToolExecutionError::new(
                ctx.tool_name_owned.clone(),
                ToolErrorType::ExecutionError,
                format!("MCP circuit breaker {:?}; skipping execution", diag.status),
            );
            let payload = json!({
                "error": error.to_json_value(),
                "circuit_breaker_state": format!("{:?}", diag.status),
                "consecutive_failures": diag.consecutive_failures,
                "note": "MCP provider circuit breaker open; execution skipped",
                "last_failed_at_ago_ms": diag.last_failure_time
                    .map(|ts| ts.elapsed().as_millis() as u64),
                "current_timeout_seconds": diag.current_timeout.as_secs(),
                "mcp_provider": ctx.mcp_provider.clone(),
            });
            warn!(
                tool = %ctx.tool_name_owned,
                payload = %payload,
                "Skipping MCP tool execution due to circuit breaker"
            );
            self.execution_history.add_record(
                ToolExecutionRecord::failure(
                    ctx.tool_name_owned.clone(),
                    ctx.requested_name.clone(),
                    ctx.is_mcp_tool,
                    ctx.mcp_provider.clone(),
                    ctx.args_for_recording.clone(),
                    format!("MCP circuit breaker {:?}; execution skipped", diag.status),
                    ctx.context_snapshot.clone(),
                    ctx.timeout_category_label.clone(),
                    ctx.base_timeout_ms,
                    ctx.adaptive_timeout_ms,
                    None,
                    false,
                )
                .with_circuit_breaker_state(format!("{:?}", diag.status))
                .with_retry_after(diag.retry_after),
            );
            return RouteOutcome::EarlyReturn(payload);
        }

        trace!(
            tool = %ctx.tool_name,
            requested = %ctx.requested_name,
            is_mcp = ctx.is_mcp_tool,
            uses_pty = needs_pty,
            alias = %if ctx.tool_name == ctx.requested_name { "" } else { ctx.requested_name.as_str() },
            mcp_provider = %ctx.mcp_provider.as_deref().unwrap_or(""),
            "Resolved tool route"
        );

        // Start PTY session if needed (using RAII guard for automatic cleanup)
        let pty_guard = if needs_pty {
            match self.start_pty_session() {
                Ok(guard) => Some(guard),
                Err(err) => {
                    let error = ToolExecutionError::with_original_error(
                        ctx.tool_name_owned.clone(),
                        ToolErrorType::ExecutionError,
                        "Failed to start PTY session".to_string(),
                        err.to_string(),
                    );

                    recorder.record(
                        ctx.tool_name_owned.clone(),
                        ctx.is_mcp_tool,
                        ctx.mcp_provider.clone(),
                        ctx.args_for_recording.clone(),
                        "Failed to start PTY session".to_string(),
                        ctx.timeout_category_label.clone(),
                        ctx.base_timeout_ms,
                        ctx.adaptive_timeout_ms,
                        None,
                        false,
                    );

                    return RouteOutcome::EarlyReturn(error.to_json_value());
                }
            }
        } else {
            None
        };
        RouteOutcome::Proceed(pty_guard)
    }
}
