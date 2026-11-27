//! Code Mode interpreter execution and apply_patch handling for
//! `ToolRegistry` exec sessions.

use super::*;

impl ToolRegistry {
    pub(super) async fn execute_code(&self, args: Value) -> Result<Value> {
        acquire_executor_rate_limit("unified_exec:code", 2.0)?;

        // Code Mode pilot gate: agent-written snippet execution that can
        // compose tool calls is experimental and off by default. Direct tool
        // calls stay the default path. Enable via `[tools.code_mode] enabled`
        // in vtcode.toml or the VTCODE_EXPERIMENTAL_CODE_MODE env var (env
        // wins); resolved once per session in `apply_config_policies`. Fail
        // closed so a misconfigured session cannot silently run composed
        // plans through the interpreter.
        if !self.is_code_mode_enabled() {
            return Err(anyhow!(
                "code execution (Code Mode pilot) is disabled. Direct tool calls remain available; set [tools.code_mode] enabled = true or {}=1 to opt in to experimental agent-written snippet execution",
                crate::exec::code_mode::CODE_MODE_ENV_VAR
            ));
        }

        let code = args
            .get("command")
            .or_else(|| args.get("code"))
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Missing code/command in execute_code"))?;

        let cwd = self.workspace_root();
        // Arbitrary interpreter code has the same file-writing authority as a
        // shell script. It cannot be a route around guarded file mutations.
        self.edited_file_monitor_ref().source_inspection().check_shell(&args, cwd)?;
        let language = code_language_from_args(&args);

        // The `code` action spawns the interpreter directly, so it must clear
        // the same command policy as `run`: a policy that excludes
        // `python3`/`node` must not be bypassed through code mode.
        let interpreter = language.interpreter().to_string();
        if !self.inventory.command_policy_allows(std::slice::from_ref(&interpreter)) {
            return Err(anyhow!("code execution via '{interpreter}' is not permitted by the execution policy"));
        }

        let track_files = args.get("track_files").and_then(|v| v.as_bool()).unwrap_or(false);

        let mcp_client = self.mcp_client().ok_or_else(|| anyhow!("MCP client not available"))?;

        let workspace_root = self.workspace_root_owned();
        // Expose built-in tools to the snippet as callable library functions
        // (curated, non-recursive subset) when a weak self-reference was
        // installed at session bootstrap.
        let builtin_executor = self.builtin_executor_for_code();
        let executor =
            crate::exec::code_executor::CodeExecutor::new(language, mcp_client.clone(), workspace_root.clone())
                .with_builtin_executor(builtin_executor);
        let execution_start = SystemTime::now();
        // Monotonic start for the audit `duration_ms`. `SystemTime` feeds
        // file tracking; `Instant` measures the snippet wall clock. It must
        // be captured before `execute` — creating it after always reads ~0ms.
        let execution_instant = std::time::Instant::now();

        let result = executor.execute(code).await?;

        let mut response = json!(result);

        // Pilot audit: record the executed snippet (with inner-call names, if
        // the IPC layer reported any) as JSONL under the workspace log dir so
        // every code plan is attributable and replayable. Best-effort: an
        // audit-write failure must not fail the tool call itself, but it is
        // surfaced in the response for visibility.
        let inner_calls: Vec<crate::exec::code_mode::CodeInnerCall> = response
            .get("inner_calls")
            .and_then(|v| v.as_array())
            .map(|calls| {
                calls
                    .iter()
                    .filter_map(|c| {
                        c.get("tool")
                            .and_then(|t| t.as_str())
                            .map(|tool| crate::exec::code_mode::CodeInnerCall {
                                tool_name: tool.to_string(),
                                args: c.get("args").cloned().unwrap_or(Value::Null),
                                success: c.get("ok").and_then(|v| v.as_bool()).unwrap_or(false),
                                duration_ms: c.get("duration_ms").and_then(|v| v.as_u64()).unwrap_or(0) as u128,
                            })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let audit_record = crate::exec::code_mode::CodeAuditRecord {
            language: language.as_str().to_string(),
            code: code.to_string(),
            inner_calls,
            duration_ms: execution_instant.elapsed().as_millis(),
        };
        let audit_path = workspace_root.join(".vtcode").join("logs").join("code_mode_audit.jsonl");
        if let Some(parent) = audit_path.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                tracing::warn!(error = %e, "Code Mode audit log dir creation failed");
            }
        }
        match std::fs::OpenOptions::new().create(true).append(true).open(&audit_path) {
            Ok(mut file) => {
                use std::io::Write as _;
                match audit_record.to_json() {
                    Ok(json) => {
                        if let Err(e) = writeln!(file, "{json}") {
                            tracing::warn!(error = %e, "Code Mode audit log write failed");
                        }
                    }
                    Err(e) => tracing::warn!(error = %e, "Code Mode audit record serialization failed"),
                }
            }
            Err(e) => tracing::warn!(error = %e, "Code Mode audit log open failed"),
        }

        if track_files {
            let tracker = FileTracker::new(workspace_root);
            match tracker.detect_new_files(execution_start).await {
                Ok(changes) => {
                    response["generated_files"] = json!({
                        "count": changes.len(),
                        "files": changes,
                        "summary": tracker.generate_file_summary(&changes),
                    });
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "FileTracker failed to detect new files after code execution"
                    );
                }
            }
        }

        Ok(response)
    }

    pub(super) async fn execute_apply_patch(&self, args: Value) -> Result<Value> {
        let (patch_args, patch_input_bytes, patch_base64) = self.prepare_apply_patch_args(args)?;
        let context = self.harness_context_snapshot();
        tracing::debug!(
            tool = tools::APPLY_PATCH,
            payload_bytes = serialized_payload_size_bytes(&patch_args),
            patch_input_bytes,
            patch_base64,
            patch_decoded_bytes = patch_args
                .get("input")
                .and_then(|v| v.as_str())
                .map(|s| s.len())
                .unwrap_or(0),
            session_id = %context.session_id,
            task_id = %context.task_id.as_deref().unwrap_or(""),
            "Prepared apply_patch payload"
        );

        self.execute_apply_patch_internal(patch_args).await
    }

    pub(super) fn prepare_apply_patch_args(&self, args: Value) -> Result<(Value, usize, bool)> {
        let patch_input = crate::tools::apply_patch::decode_apply_patch_input(&args)?
            .ok_or_else(|| anyhow!("Missing patch input {}", crate::tools::error_helpers::PATCH_PARAMETER_HINT))?;
        let patch_input_bytes = patch_input.source_bytes;
        let patch_base64 = patch_input.was_base64;

        // Guard against a bare-string `args` (some callers pass the patch text
        // directly as a JSON string rather than an object). Indexing a
        // `Value::String` with `["input"]` panics in serde_json, so normalize
        // to an object first.
        let mut patch_args = if args.is_object() { args } else { json!({}) };
        patch_args["input"] = json!(patch_input.text);
        Ok((patch_args, patch_input_bytes, patch_base64))
    }

}
