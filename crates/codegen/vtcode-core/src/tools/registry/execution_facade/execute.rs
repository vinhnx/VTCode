//! Execution stage for `execute_tool_ref_internal`: middleware gate,
//! repeat-recovery recheck, write baselines, handler dispatch, and the
//! effective-timeout wrapper. Baseline and middleware state needed by the
//! record stage is stored back into the call context.

use super::*;

/// How the call proceeds after the execution stage.
pub(super) enum ExecuteOutcome {
    EarlyReturn(Value),
    Completed(Result<Value>),
}

impl ToolRegistry {
    pub(super) async fn execute_call(
        &self,
        ctx: &mut CallContext,
        recorder: &FailureRecorder<'_>,
        exec_settlement_mode: ExecSettlementMode,
    ) -> Result<ExecuteOutcome> {
        // Execute the appropriate tool based on its type
        ctx.execution_started_at = Instant::now();
        // Effective timeout: explicit waits self-bound inside the command
        // session executor (no outer deadline); long-running runs get the
        // generous long-running ceiling. See `effective_timeout_for_call`.
        let effective_timeout = self.effective_timeout_for_call(ctx.timeout_category, &ctx.args);
        let effective_timeout_ms = effective_timeout.map(|d| d.as_millis() as u64);
        ctx.effective_timeout_ms = effective_timeout_ms;

        let fail_open = self.optimization_config.tool_registry.middleware_fail_open;
        let middleware_req = ToolCallRequest {
            id: ctx.requested_name.clone(),
            tool_name: ctx.tool_name.as_str().into(),
            args: ctx.args.clone(),
            metadata: None,
        };
        if let Err(err) = self.middleware.before_execute_opt(&middleware_req, fail_open).await {
            if !fail_open {
                let error_msg = format!("Middleware denied execution: {err}");
                recorder.record(
                    ctx.tool_name_owned.clone(),
                    ctx.is_mcp_tool,
                    ctx.mcp_provider.clone(),
                    ctx.args_for_recording.clone(),
                    error_msg.clone(),
                    ctx.timeout_category_label.clone(),
                    ctx.base_timeout_ms,
                    ctx.adaptive_timeout_ms,
                    None,
                    false,
                );
                return Err(anyhow!(error_msg).context("tool denied by middleware"));
            }
        }
        ctx.middleware_req = Some(middleware_req);

        if let Some(generation) = ctx.repeat_recovery_generation
            && !self.consume_completion_verifier_repeat_recovery(&ctx.tool_name, &ctx.args, generation)
        {
            let payload = loop_detection_block_payload(
                &ctx.tool_name_owned,
                &ctx.display_name,
                ctx.loop_repeat_count,
                ctx.loop_limit,
            );
            recorder.record(
                ctx.tool_name_owned.clone(),
                ctx.is_mcp_tool,
                ctx.mcp_provider.clone(),
                ctx.args_for_recording.clone(),
                "Tool call blocked due to repeated identical invocations".to_string(),
                ctx.timeout_category_label.clone(),
                ctx.base_timeout_ms,
                ctx.adaptive_timeout_ms,
                None,
                false,
            );
            return Ok(ExecuteOutcome::EarlyReturn(payload));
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
        ctx.workspace_baseline = if !ctx.is_mcp_tool && self.exec_needs_workspace_proof(&ctx.tool_name, &ctx.args) {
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

        // Owned copies for the dispatch future. The handler args move into
        // the future, so the context field is left as Null afterwards;
        // nothing downstream reads it (recording uses args_for_recording).
        let tool_name = ctx.tool_name.clone();
        let tool_name_owned = ctx.tool_name_owned.clone();
        let display_name = ctx.display_name.clone();
        let requested_name = ctx.requested_name.clone();
        let is_mcp_tool = ctx.is_mcp_tool;
        let mcp_provider = ctx.mcp_provider.clone();
        let mcp_tool_name = ctx.mcp_tool_name.clone();
        let cached_tool = ctx.cached_tool.clone();
        let args_for_recording = ctx.args_for_recording.clone();
        let timeout_category_label = ctx.timeout_category_label.clone();
        let base_timeout_ms = ctx.base_timeout_ms;
        let adaptive_timeout_ms = ctx.adaptive_timeout_ms;
        let args = std::mem::take(&mut ctx.args);
        let exec_future = async {
            if is_mcp_tool {
                let mcp_name = mcp_tool_name
                    .as_deref()
                    .context("MCP tool routing inconsistency: resolved MCP tool name missing")?;
                self.execute_mcp_tool(mcp_name, args).await
            } else if exec_settlement_mode.settle_noninteractive()
                && matches!(tool_name.as_str(), tools::UNIFIED_EXEC | tools::EXEC_COMMAND | tools::EXEC_PTY_CMD)
            {
                let exec_args = match tool_name.as_str() {
                    tools::EXEC_COMMAND => {
                        super::super::executors::normalize_command_session_run_alias_args(&args, false)?
                    }
                    tools::EXEC_PTY_CMD => {
                        super::super::executors::normalize_command_session_run_alias_args(&args, true)?
                    }
                    _ => args.clone(),
                };
                if self.optimization_config.memory_pool.enabled {
                    let _execution_guard = self.memory_pool.get_value();
                    let _string_guard = self.memory_pool.get_string();
                    let _vec_guard = self.memory_pool.get_vec();
                    self.execute_command_session_internal(exec_args, exec_settlement_mode).await
                } else {
                    self.execute_command_session_internal(exec_args, exec_settlement_mode).await
                }
            } else if exec_settlement_mode.settle_noninteractive() && tool_name == tools::WRITE_STDIN {
                self.execute_write_stdin(args, exec_settlement_mode).await
            } else if let Some(registration) = self.inventory.registration_for(&tool_name) {
                self.execute_registered_handler(&tool_name, &registration, args, cached_tool.as_ref())
                    .await
            } else {
                // This should theoretically never happen since we checked tool_exists above
                // Generate helpful error message with available tools
                let (tool_names, similar_tools) = self.public_tool_catalog_for_error(&requested_name).await;
                let available_tool_list = tool_names.join(", ");

                let suggestion = if !similar_tools.is_empty() {
                    format!(" Did you mean: {}?", similar_tools.join(", "))
                } else {
                    String::new()
                };

                let error_msg = format!(
                    "Tool '{display_name}' not found in registry. Available tools: {available_tool_list}.{suggestion}"
                );

                let error =
                    ToolExecutionError::new(tool_name_owned.clone(), ToolErrorType::ToolNotFound, error_msg.clone());

                recorder.record(
                    tool_name_owned.clone(),
                    is_mcp_tool,
                    mcp_provider.clone(),
                    args_for_recording.clone(),
                    error_msg,
                    timeout_category_label.clone(),
                    base_timeout_ms,
                    adaptive_timeout_ms,
                    effective_timeout_ms,
                    false,
                );

                Ok(error.to_json_value())
            }
        };

        let result = if let Some(limit) = effective_timeout {
            trace!(
                tool = %tool_name_owned,
                category = %ctx.timeout_category.label(),
                timeout_ms = %limit.as_millis(),
                "Executing tool with effective timeout"
            );
            match tokio::time::timeout(limit, exec_future).await {
                Ok(res) => res,
                Err(_) => {
                    let timeout_ms = limit.as_millis() as u64;
                    let tripped = self.record_tool_failure(ctx.timeout_category);
                    if tripped {
                        warn!(
                            tool = %tool_name_owned,
                            category = %ctx.timeout_category.label(),
                            "Tool circuit breaker tripped after consecutive timeout failures"
                        );
                    }
                    let retry_after = self.should_circuit_break(ctx.timeout_category);

                    let mut timeout_error = ToolExecutionError::new(
                        tool_name_owned.clone(),
                        ToolErrorType::Timeout,
                        format!(
                            "Operation '{}' exceeded the {} timeout ceiling ({}s)",
                            tool_name_owned,
                            ctx.timeout_category.label(),
                            limit.as_secs()
                        ),
                    )
                    .with_tool_call_context(&tool_name_owned, &ctx.args_for_recording)
                    .with_surface("tool_registry")
                    .with_debug_metadata("timeout_category", ctx.timeout_category.label())
                    .with_debug_metadata("timeout_ms", timeout_ms.to_string());

                    if tool_name_owned == tools::UNIFIED_EXEC {
                        timeout_error.recovery_suggestions = vec![
                            Cow::Borrowed("Use write_stdin with empty chars to poll command progress"),
                            Cow::Borrowed("Use exec_command with a fresh command if the original session is stale"),
                            Cow::Borrowed("Ask for manual cleanup if a stale session is still active"),
                        ];
                    }

                    if let Some(delay) = retry_after {
                        timeout_error.retry_after_ms = Some(delay.as_millis().min(u128::from(u64::MAX)) as u64);
                    }

                    let mut timeout_payload = timeout_error.to_json_value();
                    Self::annotate_timeout_error_payload(
                        &mut timeout_payload,
                        ctx.timeout_category.label(),
                        timeout_ms,
                        tripped,
                    );

                    if let Some(breaker) = ctx.shared_circuit_breaker.as_ref() {
                        breaker.record_failure_category_for_tool(&tool_name_owned, ErrorCategory::Timeout);
                    }
                    if is_mcp_tool {
                        self.mcp_circuit_breaker.record_failure_category(ErrorCategory::Timeout);
                    }
                    if !ctx.readonly_classification {
                        self.invalidate_mutated_reads(&tool_name_owned, &ctx.args_for_recording);
                    }
                    self.note_possible_file_change(ctx);
                    // The command may have rewritten files before the ceiling
                    // cancelled the future; adopt those writes so a retry does
                    // not report a self-inflicted conflict.
                    self.reconcile_command_writes(ctx.command_write_baseline.take()).await;
                    recorder.record(
                        tool_name_owned.clone(),
                        is_mcp_tool,
                        mcp_provider.clone(),
                        ctx.args_for_recording.clone(),
                        timeout_error.user_message(),
                        ctx.timeout_category_label.clone(),
                        ctx.base_timeout_ms,
                        ctx.adaptive_timeout_ms,
                        Some(timeout_ms),
                        tripped,
                    );
                    return Ok(ExecuteOutcome::EarlyReturn(timeout_payload));
                }
            }
        } else {
            exec_future.await
        };
        Ok(ExecuteOutcome::Completed(result))
    }
}
