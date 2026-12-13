//! Admission stages for `execute_tool_ref_internal`: call preparation and
//! the pre-policy gates (shared circuit breaker, timeout ceilings, loop
//! gate). Extracted from the orchestrator so it stays a linear funnel.

use std::time::{Duration, Instant};

use super::gates::{LoopGate, LoopGateOutcome};
use super::*;

/// How execution proceeds after the loop gate.
pub(super) enum PreflightOutcome {
    EarlyReturn(Value),
    Proceed,
}

impl ToolRegistry {
    /// Resolve the call, capture the checkpoint pre-image, and build the
    /// owned call context. Also returns the memory-pool string guard,
    /// which the orchestrator holds for the whole call.
    pub(super) async fn prepare_call(&self, name: &str, args: &Value) -> Result<(CallContext, Option<String>)> {
        let resolved_name = self.resolve_tool_name_with_display(name);
        self.enforce_matrix_role(&resolved_name.canonical)?;
        if let Err(error) = crate::core::agent::snapshots::declare_prompt_edit(
            self.harness_context_snapshot().session_id,
            name.to_owned(),
            args.clone(),
        )
        .await
        {
            tracing::warn!(
                tool = %name,
                error = %error,
                "Checkpoint pre-image capture failed; rewind may not restore this edit"
            );
        }
        // PERFORMANCE OPTIMIZATION: Use memory pool for string allocations if enabled
        let pool_guard = if self.optimization_config.memory_pool.enabled {
            Some(self.memory_pool.get_string())
        } else {
            None
        };

        let tool_name = resolved_name.canonical;
        let tool_name_owned = tool_name.clone();
        let display_name = resolved_name.display;

        let cached_tool = self.apply_call_optimizations(name, &tool_name);

        let execution_args = self.prepare_execution_args(&tool_name, args)?;
        let is_verification_command = execution_args.is_verification_command;
        let output_budget = execution_args.output_budget;
        let handler_args = execution_args.handler_args.into_owned();
        let requested_name = name.to_string();

        // Clone args once at the start for error recording paths (clone only here)
        let args_for_recording = handler_args.clone();
        // Capture harness context snapshot for structured telemetry and history
        let context_snapshot = self.harness_context_snapshot();

        Ok((
            CallContext {
                tool_name,
                tool_name_owned,
                display_name,
                requested_name,
                args: handler_args,
                args_for_recording,
                context_snapshot,
                cached_tool,
                is_verification_command,
                output_budget,
                readonly_classification: false,
                fresh_patch_read: false,
                timeout_category: super::super::ToolTimeoutCategory::Default,
                timeout_category_label: None,
                base_timeout_ms: None,
                adaptive_timeout_ms: None,
                shared_circuit_breaker: None,
                repeat_recovery_generation: None,
                loop_repeat_count: 0,
                loop_limit: 0,
                is_mcp_tool: false,
                mcp_provider: None,
                mcp_tool_name: None,
                effective_timeout_ms: None,
                middleware_req: None,
                execution_started_at: Instant::now(),
                workspace_baseline: None,
                command_write_baseline: None,
            },
            pool_guard,
        ))
    }

    /// Shared-breaker denial, timeout category, and breaker backoff. Runs
    /// before the execution span opens, exactly as in the orchestrator.
    pub(super) async fn admit_call(&self, ctx: &mut CallContext) -> Result<()> {
        let shared_circuit_breaker = self.shared_circuit_breaker();
        if let Some(breaker) = shared_circuit_breaker.as_ref()
            && !breaker.allow_request_for_tool(&ctx.tool_name)
        {
            let diagnostics = breaker.get_diagnostics(&ctx.tool_name);
            let retry_after = diagnostics
                .remaining_backoff
                .map(|backoff| format!(" retry_after={}s.", backoff.as_secs()))
                .unwrap_or_default();
            let error_msg = format!(
                "Tool '{}' is temporarily disabled due to high failure rate (Circuit Breaker OPEN).{retry_after}",
                ctx.display_name
            );
            self.execution_history.add_record(
                ToolExecutionRecord::failure(
                    ctx.tool_name_owned.clone(),
                    ctx.requested_name.clone(),
                    false,
                    None,
                    ctx.args_for_recording.clone(),
                    error_msg.clone(),
                    ctx.context_snapshot.clone(),
                    None,
                    None,
                    None,
                    None,
                    true,
                )
                .with_circuit_breaker_state(format!("{:?}", diagnostics.status))
                .with_retry_after(diagnostics.remaining_backoff),
            );
            return Err(anyhow!(error_msg).context("tool denied by circuit breaker"));
        }
        ctx.shared_circuit_breaker = shared_circuit_breaker;

        let timeout_category = self.timeout_category_for_args(&ctx.tool_name, &ctx.args).await;
        ctx.timeout_category = timeout_category;

        if let Some(backoff) = self.should_circuit_break(timeout_category) {
            warn!(
                tool = %ctx.tool_name,
                category = %timeout_category.label(),
                delay_ms = %backoff.as_millis(),
                "Circuit breaker active for tool category; backing off before execution"
            );
            tokio::time::sleep(backoff).await;
        }
        Ok(())
    }

    /// Timeout ceilings, the observability-only rate-limit warning, and the
    /// identical-call loop gate.
    pub(super) async fn run_loop_gate(
        &self,
        ctx: &mut CallContext,
        recorder: &FailureRecorder<'_>,
    ) -> Result<PreflightOutcome> {
        let timeout_category = ctx.timeout_category;
        ctx.base_timeout_ms = self
            .timeout_policy
            .read()
            .ceiling_for(timeout_category)
            .map(|d| d.as_millis() as u64);
        ctx.adaptive_timeout_ms = self
            .resiliency
            .lock()
            .adaptive_timeout_ceiling
            .get(&timeout_category)
            .filter(|d| d.as_millis() > 0)
            .map(|d| d.as_millis() as u64);
        ctx.timeout_category_label = Some(timeout_category.label().to_string());

        if let Some(rate_limit) = self.execution_history.rate_limit_per_minute() {
            let calls_last_minute = self.execution_history.calls_in_window(Duration::from_secs(60));
            if calls_last_minute >= rate_limit {
                warn!(
                    tool = %ctx.tool_name_owned,
                    requested = %ctx.requested_name,
                    calls_last_minute,
                    rate_limit,
                    "Execution history rate-limit threshold exceeded (observability-only)"
                );
            }
        }

        ctx.fresh_patch_read = self.consume_patch_recovery_read(&ctx.tool_name, &ctx.args);
        // Stateful tracker/decision calls must observe the current canonical
        // task, including identical calls after request or permission changes.
        let matrix_verification = self
            .matrix_worker
            .read()
            .as_ref()
            .is_some_and(|worker| worker.assignment.phase == crate::exec::events::matrix::MatrixPhase::Verify);
        let reusable_result =
            ctx.readonly_classification && !matrix_verification && !gates::emits_per_call_state(ctx.tool_name.as_str());
        let skip_loop_detection = self
            .should_skip_loop_detection_for_exec_continuation(&ctx.tool_name, &ctx.args)
            .await;
        match self
            .check_loop_gate(LoopGate {
                skip_loop_detection,
                reusable_result,
                is_verification_command: ctx.is_verification_command,
                fresh_patch_read: ctx.fresh_patch_read,
                tool_name: &ctx.tool_name,
                display_name: &ctx.display_name,
                tool_name_owned: &ctx.tool_name_owned,
                args: &ctx.args,
                requested_name: &ctx.requested_name,
                args_for_recording: &ctx.args_for_recording,
                context_snapshot: &ctx.context_snapshot,
                timeout_category_label: &ctx.timeout_category_label,
                base_timeout_ms: ctx.base_timeout_ms,
                adaptive_timeout_ms: ctx.adaptive_timeout_ms,
                recorder,
                output_budget: &ctx.output_budget,
            })
            .await?
        {
            LoopGateOutcome::EarlyReturn(value) => Ok(PreflightOutcome::EarlyReturn(value)),
            LoopGateOutcome::Proceed {
                repeat_recovery_generation,
                loop_repeat_count,
                loop_limit,
            } => {
                ctx.repeat_recovery_generation = repeat_recovery_generation;
                ctx.loop_repeat_count = loop_repeat_count;
                ctx.loop_limit = loop_limit;
                Ok(PreflightOutcome::Proceed)
            }
        }
    }
}
