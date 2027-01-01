//! Execution stage for `execute_tool_ref_internal`: repeat-recovery recheck,
//! write baselines, handler dispatch, and the effective-timeout wrapper.
//! Baseline state needed by the record stage is stored back into the call
//! context.

use super::*;

impl ToolRegistry {
    pub(super) async fn execute_call(
        &self,
        ctx: &mut CallContext,
        exec_settlement_mode: ExecSettlementMode,
    ) -> Result<ControlFlow<Value, Result<Value>>> {
        ctx.execution_started_at = Instant::now();
        // Explicit waits self-bound inside the command session executor (no
        // outer deadline); long-running runs get the generous long-running
        // ceiling. See `effective_timeout_for_call`.
        ctx.effective_timeout = self.effective_timeout_for_call(ctx.timeout_category, &ctx.args);

        if let Some(recovery) = &ctx.repeat_recovery
            && !self.consume_completion_verifier_repeat_recovery(&ctx.tool_name, &ctx.args, recovery.generation)
        {
            return Ok(ControlFlow::Break(self.block_repeated_call(ctx, recovery.repeat_count, recovery.limit)));
        }

        // Preserve registered approval/sandbox wrappers. The nonce changes any
        // wrapper cache key and only disables file caching; it grants no authority.
        if ctx.fresh_patch_read
            && !tool_intent::is_command_run_tool_call(&ctx.tool_name, &ctx.args)
            && let Some(object) = ctx.args.as_object_mut()
        {
            object.insert(
                crate::tools::file_ops::PATCH_READ_CACHE_NONCE.to_string(),
                json!(uuid::Uuid::new_v4().to_string()),
            );
        }
        // Fingerprint only for commands whose debt would otherwise be a guess.
        ctx.workspace_baseline = if ctx.mcp_tool.is_none() && self.exec_needs_workspace_proof(&ctx.tool_name, &ctx.args)
        {
            super::super::workspace_fingerprint::WorkspaceFingerprint::capture(self.workspace_root().clone()).await
        } else {
            None
        };
        // Command execution is a blind spot for tool-mediated write
        // bookkeeping: formatters, codegen, and in-place editors rewrite
        // tracked files without calling `record_agent_write_*`. Capture a
        // metadata-only baseline so the completed command's writes can be
        // adopted as agent writes instead of surfacing as external conflicts.
        // Read-only poll/wait calls still observe a running mutating session,
        // so they capture a baseline too when that session's command can
        // write; a read-only session must never adopt an external edit.
        ctx.command_write_baseline = if tool_intent::is_command_tool(&ctx.tool_name)
            && (!ctx.readonly_classification || self.command_session_may_write(&ctx.args).await)
        {
            Some(self.edited_file_monitor_ref().capture_command_write_baseline().await)
        } else {
            None
        };

        // Nothing downstream reads the handler args; recording uses
        // `args_for_recording`.
        let args = std::mem::take(&mut ctx.args);
        let Some(limit) = ctx.effective_timeout else {
            return Ok(ControlFlow::Continue(self.run_handler(ctx, args, exec_settlement_mode).await));
        };
        trace!(
            tool = %ctx.tool_name,
            category = %ctx.timeout_category.label(),
            timeout_ms = %limit.as_millis(),
            "Executing tool with effective timeout"
        );
        let outcome = tokio::time::timeout(limit, self.run_handler(ctx, args, exec_settlement_mode)).await;
        Ok(match outcome {
            Ok(result) => ControlFlow::Continue(result),
            Err(_) => ControlFlow::Break(self.timed_out_payload(ctx, limit).await),
        })
    }

    async fn run_handler(
        &self,
        ctx: &CallContext,
        args: Value,
        exec_settlement_mode: ExecSettlementMode,
    ) -> Result<Value> {
        if let Some(mcp_tool) = &ctx.mcp_tool {
            return self.execute_mcp_tool(mcp_tool, args).await;
        }
        if exec_settlement_mode.settle_noninteractive() {
            let exec_args = match ctx.tool_name.as_str() {
                tools::WRITE_STDIN => return self.execute_write_stdin(args, exec_settlement_mode).await,
                tools::UNIFIED_EXEC => Some(args.clone()),
                tools::EXEC_COMMAND => {
                    Some(super::super::executors::normalize_command_session_run_alias_args(&args, false)?)
                }
                tools::EXEC_PTY_CMD => {
                    Some(super::super::executors::normalize_command_session_run_alias_args(&args, true)?)
                }
                _ => None,
            };
            if let Some(exec_args) = exec_args {
                return self.execute_command_session_internal(exec_args, exec_settlement_mode).await;
            }
        }
        match self.inventory.registration_for(&ctx.tool_name) {
            Some(registration) => self.execute_registered_handler(&registration, args).await,
            // Routing saw this registration, so it was removed mid-call.
            None => Ok(self.unknown_tool_payload(ctx, None).await),
        }
    }

    async fn timed_out_payload(&self, ctx: &mut CallContext, limit: Duration) -> Value {
        let timeout_ms = limit.as_millis() as u64;
        let category = ctx.timeout_category.label();
        let tripped = self.record_tool_failure(ctx.timeout_category);
        if tripped {
            warn!(
                tool = %ctx.tool_name,
                category = %category,
                "Tool circuit breaker tripped after consecutive timeout failures"
            );
        }

        let mut error = ToolExecutionError::new(
            ctx.tool_name.clone(),
            ToolErrorType::Timeout,
            format!("Operation '{}' exceeded the {category} timeout ceiling ({}s)", ctx.tool_name, limit.as_secs()),
        )
        .with_tool_call_context(&ctx.tool_name, &ctx.args_for_recording)
        .with_surface("tool_registry")
        .with_debug_metadata("timeout_category", category)
        .with_debug_metadata("timeout_ms", timeout_ms.to_string());
        if ctx.tool_name == tools::UNIFIED_EXEC {
            error.recovery_suggestions = vec![
                Cow::Borrowed("Use write_stdin with empty chars to poll command progress"),
                Cow::Borrowed("Use exec_command with a fresh command if the original session is stale"),
                Cow::Borrowed("Ask for manual cleanup if a stale session is still active"),
            ];
        }
        if let Some(delay) = self.should_circuit_break(ctx.timeout_category) {
            error.retry_after_ms = Some(delay.as_millis().min(u128::from(u64::MAX)) as u64);
        }

        if let Some(breaker) = ctx.shared_circuit_breaker.as_ref() {
            breaker.record_failure(&ctx.tool_name, ErrorCategory::Timeout);
        }
        if ctx.mcp_tool.is_some() {
            self.mcp_circuit_breaker.record_failure(MCP_CIRCUIT, ErrorCategory::Timeout);
        }
        // The command may have rewritten files before the ceiling cancelled the
        // future; adopt those writes so a retry does not report a
        // self-inflicted conflict.
        self.settle_file_changes(ctx).await;
        self.record_failure(ctx, error.user_message());

        let mut payload = error.to_json_value();
        Self::annotate_timeout_error_payload(&mut payload, category, timeout_ms, tripped);
        payload
    }
}
