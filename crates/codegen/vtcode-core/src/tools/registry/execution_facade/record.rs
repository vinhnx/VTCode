//! Record stage for `execute_tool_ref_internal`: breaker bookkeeping,
//! adaptive-timeout decay, output preparation, and history records for the
//! finished handler call.

use super::*;

impl ToolRegistry {
    /// Account for files this call may have changed.
    ///
    /// Output of earlier commands is outdated once the call may have written:
    /// it is not read-only, it watched a command that can write, or it reports
    /// on an agent that works in the same files.
    pub(super) async fn settle_file_changes(&self, ctx: &mut CallContext) {
        if !ctx.readonly_classification {
            self.invalidate_mutated_reads(&ctx.tool_name, &ctx.args_for_recording);
        }
        let baseline = ctx.command_write_baseline.take();
        if !ctx.readonly_classification || baseline.is_some() || ctx.tool_name == tools::AGENT {
            self.execution_history.note_files_may_have_changed();
        }
        self.reconcile_command_writes(baseline).await;
    }

    pub(super) async fn record_outcome(&self, ctx: &mut CallContext, result: Result<Value>) -> Result<Value> {
        match result {
            Ok(value) => Ok(self.record_handler_success(ctx, value).await),
            // Reentrancy violations must surface as hard errors rather than
            // wrapped Ok(error_object) so nested callers see the failure.
            Err(err) if err.to_string().contains("tool reentrancy blocked") => Err(err),
            Err(err) => Ok(self.record_handler_error(ctx, &err).await),
        }
    }

    async fn record_handler_success(&self, ctx: &mut CallContext, value: Value) -> Value {
        if let Some(breaker) = ctx.shared_circuit_breaker.as_ref() {
            breaker.record_success(&ctx.tool_name);
        }
        if ctx.mcp_tool.is_some() {
            self.mcp_circuit_breaker.record_success(MCP_CIRCUIT);
        }
        self.reset_tool_failure(ctx.timeout_category);
        if self.success_streak_completed(ctx.timeout_category) {
            self.decay_adaptive_timeout(ctx.timeout_category);
        }
        self.record_tool_latency(ctx.timeout_category, ctx.execution_started_at.elapsed());
        if !ctx.readonly_classification && tool_intent::is_command_tool(&ctx.tool_name) {
            self.mark_command_session_writable(&ctx.args_for_recording, &value).await;
        }
        let output = self
            .prepare_execution_output_with_baseline(
                &ctx.tool_name,
                &ctx.args_for_recording,
                value,
                ctx.mcp_tool.is_some(),
                &ctx.output_budget,
                ctx.workspace_baseline.take(),
            )
            .await;
        self.settle_file_changes(ctx).await;
        self.record_result(ctx, output.structured_error.map_or(Ok(output.record_value), Err));
        output.normalized_value
    }

    /// Count a success and report whether it completed the configured streak.
    fn success_streak_completed(&self, category: super::super::ToolTimeoutCategory) -> bool {
        let mut state = self.resiliency.lock();
        let success_streak = state.adaptive_tuning.success_streak;
        let Some(counter) = state.success_trackers.get_mut(&category) else {
            return false;
        };
        *counter = counter.saturating_add(1);
        let completed = *counter >= success_streak;
        if completed {
            *counter = 0;
        }
        completed
    }

    async fn record_handler_error(&self, ctx: &mut CallContext, err: &anyhow::Error) -> Value {
        self.settle_file_changes(ctx).await;
        let error = ToolExecutionError::from_anyhow(ctx.tool_name.clone(), err, 0, false, Some("tool_registry"))
            .with_tool_call_context(&ctx.tool_name, &ctx.args_for_recording);
        self.grant_patch_recovery_read(&error).await;

        let mut tripped = false;
        if error.circuit_breaker_impact {
            if let Some(breaker) = ctx.shared_circuit_breaker.as_ref() {
                breaker.record_failure(&ctx.tool_name, error.category);
            }
            if ctx.mcp_tool.is_some() {
                self.mcp_circuit_breaker.record_failure(MCP_CIRCUIT, error.category);
            }
            tripped = self.record_tool_failure(ctx.timeout_category);
        }
        if tripped {
            warn!(
                tool = %ctx.tool_name,
                category = %ctx.timeout_category.label(),
                "Tool circuit breaker tripped after consecutive failures"
            );
        }
        self.record_failure(ctx, format!("Tool execution failed: {err}"));

        let mut payload = error.to_json_value();
        Self::annotate_timeout_error_payload(
            &mut payload,
            ctx.timeout_category.label(),
            ctx.effective_timeout.map_or(0, |limit| limit.as_millis() as u64),
            tripped,
        );
        payload
    }
}
