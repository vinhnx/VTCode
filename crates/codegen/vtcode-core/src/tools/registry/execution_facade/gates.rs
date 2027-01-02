//! Execution guard gates for `execute_tool_ref_internal`.
//!
//! Fast-reuse and identical-call loop detection run before policy checks so
//! repeated read-only calls short-circuit without another round-trip.

use super::*;
use crate::tools::registry::read_only_gate::read_only_denial_error;

/// When a read-only tool call has been repeated this many times, stop returning
/// cached results and return a hard error instead.  Must be greater than
/// MIN_READONLY_IDENTICAL_LIMIT (currently 2).
const LOOP_HARD_BLOCK_REPEAT_COUNT: usize = 5;
const FAST_REUSE_MAX_AGE: Duration = Duration::from_secs(60);
const LOOP_REUSE_MAX_AGE: Duration = Duration::from_secs(120);

/// Read-only tools whose every call records new state (decisions, user posts,
/// tracker and matrix updates). Their results are never reused from a cache.
fn emits_per_call_state(tool_name: &str) -> bool {
    matches!(tool_name, tools::RECORD_DECISION | tools::MESSAGE_USER | tools::TASK_TRACKER | tools::MATRIX)
}

async fn throttle_repeat(repeat_count: usize) {
    let delay_ms = (LOOP_THROTTLE_REGISTRY_BASE_MS * repeat_count as u64).min(LOOP_THROTTLE_MAX_MS);
    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
}

impl ToolRegistry {
    /// Find a recent success of this exact call and project it for this caller.
    ///
    /// Returns the canonical stored value with the served projection. Source
    /// observation reads the canonical value, as fresh execution does: the
    /// projection may lack the inspected `path`.
    async fn recent_result(&self, ctx: &CallContext, max_age: Duration) -> Option<(Value, Value)> {
        let history = &self.execution_history;
        let stored = history
            .find_recent_spooled_result(&ctx.tool_name, &ctx.args, max_age)
            .or_else(|| history.find_recent_successful_result(&ctx.tool_name, &ctx.args, max_age))?;
        self.observe_source_output(&ctx.tool_name, &ctx.args, &stored).await;
        let mut served =
            crate::tools::output_limits::project_output_fields(stored.clone(), &ctx.output_budget.output_fields);
        if let Some(obj) = served.as_object_mut() {
            obj.insert("reused_recent_result".into(), json!(true));
            obj.insert("tool".into(), json!(ctx.display_name));
        }
        Some((stored, served))
    }

    /// Fast-reuse recent read-only results and block repeated identical calls.
    ///
    /// Verification commands (`cargo check`, `cargo nextest run`, `cargo fmt
    /// --check`, and pure `&&` chains thereof) are read-only by intent but must
    /// always re-execute: reusing a stale success would clear the
    /// anti-blind-editing gate without verifying the current worktree, and
    /// reusing a stale failure would keep the gate pending after a fix.
    /// Matrix verification observes the current canonical task for the same reason.
    pub(super) async fn check_loop_gate(&self, ctx: &mut CallContext) -> ControlFlow<Value> {
        if self
            .should_skip_loop_detection_for_exec_continuation(&ctx.tool_name, &ctx.args)
            .await
        {
            trace!(
                tool = %ctx.tool_name,
                "Skipping identical-call loop detection for stateful exec continuation"
            );
            return ControlFlow::Continue(());
        }

        let matrix_verification = self
            .matrix_worker
            .read()
            .as_ref()
            .is_some_and(|worker| worker.assignment.phase == crate::exec::events::matrix::MatrixPhase::Verify);
        let reusable = ctx.readonly_classification
            && !matrix_verification
            && !emits_per_call_state(&ctx.tool_name)
            && !ctx.is_verification_command
            && !ctx.fresh_patch_read;

        if reusable && let Some((stored, mut served)) = self.recent_result(ctx, FAST_REUSE_MAX_AGE).await {
            if let Some(obj) = served.as_object_mut() {
                let note = if obj.get("spool_path").is_some_and(Value::is_string) {
                    "Reusing a recent spooled output for this identical read-only call. Continue from the spool file instead of re-running the tool."
                } else {
                    "Reusing a recent successful output for this identical read-only call."
                };
                obj.insert("reused_result_note".into(), json!(note));
            }
            // Record the reuse so loop detection counts this call, with the
            // canonical value so later replays re-project from the full preview.
            self.record_success(ctx, stored);
            trace!(tool = %ctx.tool_name, "Fast-reusing recent successful read-only result");
            return ControlFlow::Break(served);
        }

        let detection = self.execution_history.detect_loop(&ctx.tool_name, &ctx.args);
        if !detection.detected {
            return ControlFlow::Continue(());
        }
        let limit = self.execution_history.loop_limit_for(&ctx.tool_name, &ctx.args);
        let repeat_count = detection.repeat_count;
        let recovery_generation = self.completion_verifier_repeat_recovery_generation(&ctx.tool_name, &ctx.args);
        if repeat_count > 1 {
            throttle_repeat(repeat_count).await;
        }
        warn!(
            tool = %ctx.tool_name,
            repeats = repeat_count,
            "Loop detected: agent calling same tool with identical parameters {repeat_count} times"
        );
        if let Some(generation) = recovery_generation {
            ctx.repeat_recovery = Some(RepeatRecovery { generation, repeat_count, limit });
            return ControlFlow::Continue(());
        }

        // Far beyond the limit, a reused result reads as "success" and keeps the
        // model retrying, so the hard block returns an error instead.
        if reusable
            && repeat_count < LOOP_HARD_BLOCK_REPEAT_COUNT
            && let Some((_, mut served)) = self.recent_result(ctx, LOOP_REUSE_MAX_AGE).await
        {
            if let Some(obj) = served.as_object_mut() {
                let note = if obj.get("spool_path").is_some_and(Value::is_string) {
                    "Loop detected: this identical read-only call has been repeated, so the earlier result was reused. The full output is in the spool file and the conversation history; further repeats return an error instead."
                } else {
                    "Loop detected: this identical read-only call has been repeated with no new information, so the earlier result was reused. It is already in the conversation history; further repeats return an error instead."
                };
                obj.insert("loop_detected".into(), json!(true));
                obj.insert("repeat_count".into(), json!(repeat_count));
                obj.insert("limit".into(), json!(limit));
                obj.insert("loop_detected_note".into(), json!(note));
            }
            return ControlFlow::Break(served);
        }

        throttle_repeat(repeat_count).await;
        ControlFlow::Break(self.block_repeated_call(ctx, repeat_count, limit))
    }

    /// Record the blocked repeat and build the payload the model sees.
    pub(super) fn block_repeated_call(&self, ctx: &CallContext, repeat_count: usize, limit: usize) -> Value {
        self.record_failure(ctx, "Tool call blocked due to repeated identical invocations");
        let error = ToolExecutionError::new(
            ctx.tool_name.clone(),
            ToolErrorType::PolicyViolation,
            agent_execution::loop_detection_block_message(&ctx.display_name, repeat_count as u64),
        );
        let mut payload = error.to_json_value();
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("loop_detected".into(), json!(true));
            obj.insert("repeat_count".into(), json!(repeat_count));
            obj.insert("limit".into(), json!(limit));
            obj.insert("tool".into(), json!(ctx.display_name));
            obj.insert(
                NEXT_ACTION_KEY.into(),
                json!("Identical calls to this tool are blocked. Use the data already in the conversation history; for different information, change the arguments or use another tool."),
            );
        }
        payload
    }

    /// Enter the tool reentrancy guard, rejecting recursive invocation.
    pub(super) fn check_tool_reentrancy(&self, ctx: &CallContext, prevalidated: bool) -> Result<ToolReentrancyGuard> {
        let allow_parallel_sibling = prevalidated && tool_intent::is_parallel_safe_call(&ctx.tool_name, &ctx.args);
        ToolReentrancyGuard::enter(&ctx.tool_name, allow_parallel_sibling).map_err(|violation| {
            let message = format!(
                "Reentrancy guard: tool '{}' is already running in this call stack, so this recursive call was blocked. \
                 Repeating the same call is blocked the same way; change the control flow or use a different tool.\n\
                 Current stack depth: {}. Re-entry count for this tool in the current task: {}.\n\
                 Stack trace: {}",
                ctx.display_name,
                violation.stack_depth,
                violation.tool_reentry_count + 1,
                violation.stack_trace
            );
            self.record_failure(ctx, message.clone());
            anyhow!(message).context("tool reentrancy blocked")
        })
    }

    /// Validate the resolved call, enforce read-only mode, and report whether
    /// the call is read-only.
    ///
    /// The intent is classified once: a prevalidated call is classified here,
    /// otherwise the kernel's classification of the validated args is reused, so
    /// the read-only gate cannot disagree with the returned classification.
    pub(super) fn validate_preflight_and_planning(&self, ctx: &CallContext, prevalidated: bool) -> Result<bool> {
        let intent = if prevalidated {
            #[cfg(debug_assertions)]
            if let Err(err) = execution_kernel::preflight_validate_resolved_call(self, &ctx.tool_name, &ctx.args) {
                debug_assert!(
                    err.downcast_ref::<vtcode_commons::SafeguardDenial>().is_some(),
                    "prevalidated execution received invalid call for '{}': {err}",
                    ctx.tool_name
                );
            }
            tool_intent::classify_tool_intent(&ctx.tool_name, &ctx.args)
        } else {
            execution_kernel::preflight_validate_resolved_call(self, &ctx.tool_name, &ctx.args)
                .inspect_err(|err| self.record_failure(ctx, err.to_string()))?
                .intent
        };

        // Read-only enforcement is a safety invariant, so it runs for
        // prevalidated calls too.
        if let Some(denial) = self.read_only_denial(&ctx.tool_name, &ctx.display_name, &ctx.args, &intent) {
            self.record_failure(ctx, denial.to_string());
            return Err(read_only_denial_error(denial));
        }
        Ok(!intent.mutating)
    }
}
