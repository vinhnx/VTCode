//! Admission stages for `execute_tool_ref_internal`: call preparation and
//! the pre-policy gates (shared circuit breaker and breaker backoff).

use super::*;

impl ToolRegistry {
    /// Resolve the call, capture the checkpoint pre-image, and build the
    /// owned call context.
    pub(super) async fn prepare_call(&self, name: &str, args: &Value) -> Result<CallContext> {
        let resolved_name = self.resolve_tool_name_with_display(name);
        self.enforce_matrix_role(&resolved_name.canonical)?;
        let context_snapshot = self.harness_context_snapshot();
        if let Err(error) = crate::core::agent::snapshots::declare_prompt_edit(
            context_snapshot.session_id.clone(),
            name.to_owned(),
            args.clone(),
        )
        .await
        {
            warn!(
                tool = %name,
                error = %error,
                "Checkpoint pre-image capture failed; rewind may not restore this edit"
            );
        }

        let execution_args = self.prepare_execution_args(&resolved_name.canonical, args)?;
        let handler_args = execution_args.handler_args.into_owned();
        Ok(CallContext {
            tool_name: resolved_name.canonical,
            display_name: resolved_name.display,
            requested_name: name.to_owned(),
            args_for_recording: handler_args.clone(),
            args: handler_args,
            context_snapshot,
            is_verification_command: execution_args.is_verification_command,
            output_budget: execution_args.output_budget,
            readonly_classification: false,
            fresh_patch_read: false,
            timeout_category: super::super::ToolTimeoutCategory::Default,
            shared_circuit_breaker: None,
            repeat_recovery: None,
            mcp_tool: None,
            effective_timeout: None,
            execution_started_at: Instant::now(),
            workspace_baseline: None,
            command_write_baseline: None,
        })
    }

    /// Shared-breaker denial, timeout category, and breaker backoff.
    pub(super) async fn admit_call(&self, ctx: &mut CallContext) -> Result<()> {
        ctx.shared_circuit_breaker = self.shared_circuit_breaker();
        if let Some(breaker) = ctx.shared_circuit_breaker.as_ref()
            && let Err(open) = breaker.admit(&ctx.tool_name)
        {
            let retry_after = open.remaining_backoff().as_secs();
            let message = format!(
                "Tool '{}' is temporarily disabled due to high failure rate (Circuit Breaker OPEN). retry_after={retry_after}s.",
                ctx.display_name
            );
            self.record_failure(ctx, message.clone());
            return Err(anyhow!(message).context("tool denied by circuit breaker"));
        }

        ctx.timeout_category = self.timeout_category_for_args(&ctx.tool_name, &ctx.args).await;
        if let Some(backoff) = self.should_circuit_break(ctx.timeout_category) {
            warn!(
                tool = %ctx.tool_name,
                category = %ctx.timeout_category.label(),
                delay_ms = %backoff.as_millis(),
                "Circuit breaker active for tool category; backing off before execution"
            );
            tokio::time::sleep(backoff).await;
        }
        Ok(())
    }

    /// Observability only: the configured rate never blocks a call.
    pub(super) fn warn_on_call_rate(&self, ctx: &CallContext) {
        let Some(rate_limit) = self.execution_history.rate_limit_per_minute() else {
            return;
        };
        let calls_last_minute = self.execution_history.calls_in_window(Duration::from_secs(60));
        if calls_last_minute >= rate_limit {
            warn!(
                tool = %ctx.tool_name,
                requested = %ctx.requested_name,
                calls_last_minute,
                rate_limit,
                "Execution history rate-limit threshold exceeded (observability-only)"
            );
        }
    }
}
