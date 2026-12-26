//! Record stage for `execute_tool_ref_internal`: breaker bookkeeping,
//! adaptive-timeout decay, output preparation, history records, and
//! middleware completion callbacks for the finished handler call.

use super::*;

impl ToolRegistry {
    /// Output of earlier commands is outdated once this call may have written:
    /// it is not read-only, it watched a command that can write, or it reports
    /// on an agent that works in the same files.
    pub(super) fn note_possible_file_change(&self, ctx: &CallContext) {
        if !ctx.readonly_classification || ctx.command_write_baseline.is_some() || ctx.tool_name == tools::AGENT {
            self.execution_history.note_files_may_have_changed();
        }
    }

    pub(super) async fn record_outcome(
        &self,
        ctx: &mut CallContext,
        recorder: &FailureRecorder<'_>,
        result: Result<Value>,
    ) -> Result<Value> {
        let middleware_req = match ctx.middleware_req.as_ref() {
            Some(request) => request,
            None => {
                return Err(anyhow!("middleware request missing after execution for '{}'", ctx.tool_name_owned));
            }
        };
        let execution_started_at = ctx.execution_started_at;
        match result {
            Ok(value) => {
                if let Some(breaker) = ctx.shared_circuit_breaker.as_ref() {
                    breaker.record_success_for_tool(&ctx.tool_name_owned);
                }
                if ctx.is_mcp_tool {
                    self.mcp_circuit_breaker.record_success();
                }
                self.reset_tool_failure(ctx.timeout_category);
                let should_decay = {
                    let mut state = self.resiliency.lock();
                    let success_streak = state.adaptive_tuning.success_streak;
                    if let Some(counter) = state.success_trackers.get_mut(&ctx.timeout_category) {
                        *counter = counter.saturating_add(1);
                        let counter_val = *counter;
                        if counter_val >= success_streak {
                            *counter = 0;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if should_decay {
                    self.decay_adaptive_timeout(ctx.timeout_category);
                }
                self.record_tool_latency(ctx.timeout_category, execution_started_at.elapsed());
                if !ctx.readonly_classification && tool_intent::is_command_tool(&ctx.tool_name) {
                    self.mark_command_session_writable(&ctx.args_for_recording, &value).await;
                }
                let super::super::execution_results::ExecutionOutput {
                    normalized_value,
                    record_value,
                    structured_error,
                } = self
                    .prepare_execution_output_with_baseline(
                        &ctx.tool_name_owned,
                        &ctx.args_for_recording,
                        value,
                        ctx.is_mcp_tool,
                        &ctx.output_budget,
                        ctx.workspace_baseline.take(),
                    )
                    .await;

                if !ctx.readonly_classification {
                    self.invalidate_mutated_reads(&ctx.tool_name_owned, &ctx.args_for_recording);
                }
                self.note_possible_file_change(ctx);
                self.reconcile_command_writes(ctx.command_write_baseline.take()).await;

                if let Some(error_msg) = structured_error {
                    self.execution_history.add_record(ToolExecutionRecord::failure(
                        ctx.tool_name_owned.clone(),
                        ctx.requested_name.clone(),
                        ctx.is_mcp_tool,
                        ctx.mcp_provider.clone(),
                        ctx.args_for_recording.clone(),
                        error_msg,
                        ctx.context_snapshot.clone(),
                        ctx.timeout_category_label.clone(),
                        ctx.base_timeout_ms,
                        ctx.adaptive_timeout_ms,
                        ctx.effective_timeout_ms,
                        false,
                    ));
                } else {
                    // History stores the canonical pre-projection value;
                    // replay serves re-project per caller budget.
                    self.execution_history.add_record(ToolExecutionRecord::success(
                        ctx.tool_name_owned.clone(),
                        ctx.requested_name.clone(),
                        ctx.is_mcp_tool,
                        ctx.mcp_provider.clone(),
                        ctx.args_for_recording.clone(),
                        record_value,
                        ctx.context_snapshot.clone(),
                        ctx.timeout_category_label.clone(),
                        ctx.base_timeout_ms,
                        ctx.adaptive_timeout_ms,
                        ctx.effective_timeout_ms,
                        false,
                    ));
                }

                let _ = self
                    .middleware
                    .after_execute(
                        middleware_req,
                        &ToolCallResponse {
                            id: middleware_req.id.clone(),
                            success: true,
                            result: Some(normalized_value.clone()),
                            error: None,
                            duration_ms: Some(execution_started_at.elapsed().as_millis() as u64),
                            cache_hit: None,
                        },
                    )
                    .await;

                Ok(normalized_value)
            }
            Err(err) => {
                // Reentrancy violations must surface as hard errors rather
                // than wrapped Ok(error_object) so nested callers see the
                // failure and can react appropriately.
                if err.to_string().contains("tool reentrancy blocked") {
                    return Err(err);
                }

                if !ctx.readonly_classification {
                    self.invalidate_mutated_reads(&ctx.tool_name_owned, &ctx.args_for_recording);
                }
                self.note_possible_file_change(ctx);
                self.reconcile_command_writes(ctx.command_write_baseline.take()).await;

                let error = ToolExecutionError::from_anyhow(
                    ctx.tool_name_owned.clone(),
                    &err,
                    0,
                    false,
                    false,
                    Some("tool_registry"),
                )
                .with_tool_call_context(&ctx.tool_name_owned, &ctx.args_for_recording);
                self.grant_patch_recovery_read(&error).await;
                let error_category = error.category;
                if error.circuit_breaker_impact
                    && let Some(breaker) = ctx.shared_circuit_breaker.as_ref()
                {
                    breaker.record_failure_category_for_tool(&ctx.tool_name_owned, error_category);
                }
                if error.circuit_breaker_impact && ctx.is_mcp_tool {
                    self.mcp_circuit_breaker.record_failure_category(error_category);
                }

                let tripped = if error.circuit_breaker_impact {
                    let tripped = self.record_tool_failure(ctx.timeout_category);
                    if tripped {
                        warn!(
                            tool = %ctx.tool_name_owned,
                            category = %ctx.timeout_category.label(),
                            "Tool circuit breaker tripped after consecutive failures"
                        );
                    }
                    tripped
                } else {
                    false
                };

                let mut payload = error.to_json_value();
                Self::annotate_timeout_error_payload(
                    &mut payload,
                    ctx.timeout_category.label(),
                    ctx.effective_timeout_ms.unwrap_or(0),
                    tripped,
                );

                recorder.record(
                    ctx.tool_name_owned.clone(),
                    ctx.is_mcp_tool,
                    ctx.mcp_provider.clone(),
                    ctx.args_for_recording.clone(),
                    format!("Tool execution failed: {err}"),
                    ctx.timeout_category_label.clone(),
                    ctx.base_timeout_ms,
                    ctx.adaptive_timeout_ms,
                    ctx.effective_timeout_ms,
                    tripped,
                );

                let _ = self
                    .middleware
                    .on_error(
                        middleware_req,
                        &UnifiedToolError::new(
                            UnifiedErrorKind::from(vtcode_commons::classify_anyhow_error(&err)),
                            err.to_string(),
                        ),
                    )
                    .await;

                Ok(payload)
            }
        }
    }
}
