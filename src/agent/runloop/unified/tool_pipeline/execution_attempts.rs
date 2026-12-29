use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Error;
use serde_json::Value;
use tracing::debug;
use vtcode_core::retry::RetryPolicy;
#[cfg(test)]
use vtcode_core::retry::RetryPolicyCoreExt;
use vtcode_core::tools::registry::ToolTimeoutCategory;
use vtcode_core::tools::registry::{
    ExecSettlementMode, ExecutionPolicySnapshot, ToolErrorType, ToolExecutionError, ToolExecutionRequest, ToolRegistry,
};

use super::CancellationTokens;
use super::execution_helpers::process_llm_tool_output;
use super::status::{TOOL_EXECUTION_METADATA_FIELD, ToolExecutionStatus};
use super::timeout::{TimeoutWarningGuard, create_timeout_error};
use super::{DEFAULT_TOOL_TIMEOUT, MAX_RETRY_BACKOFF, RETRY_BACKOFF_BASE};
use crate::agent::runloop::unified::progress::ProgressReporter;
use crate::agent::runloop::unified::state::CtrlCState;
use crate::agent::runloop::unified::wait_feedback::{
    WAIT_KEEPALIVE_INITIAL, WAIT_KEEPALIVE_INTERVAL, wait_keepalive_message,
};

/// The registry owns the actual command-wait deadline. The outer harness
/// timeout is only a cancellation guard, so leave room for result draining
/// and response construction after that inner deadline expires.
const LONG_RUNNING_COMMAND_OUTER_HEADROOM: Duration = Duration::from_secs(5);

#[cfg(test)]
pub(crate) async fn execute_tool_with_timeout(
    registry: &ToolRegistry,
    name: &str,
    args: Value,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<tokio::sync::Notify>,
    progress_reporter: Option<&ProgressReporter>,
    max_tool_retries: usize,
) -> ToolExecutionStatus {
    execute_tool_with_timeout_ref_mode(
        registry,
        name,
        &args,
        &CancellationTokens::new(ctrl_c_state, ctrl_c_notify),
        progress_reporter,
        max_tool_retries,
        false,
        ExecSettlementMode::Manual,
        false,
        None,
    )
    .await
}

#[allow(
    clippy::too_many_arguments,
    reason = "Threads one tool call's identity and policy to its attempts."
)]
#[cfg_attr(feature = "profiling", hotpath::measure)]
pub(crate) async fn execute_tool_with_timeout_ref_prevalidated(
    registry: &ToolRegistry,
    name: &str,
    args: &Value,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<tokio::sync::Notify>,
    progress_reporter: Option<&ProgressReporter>,
    max_tool_retries: usize,
    exec_settlement_mode: ExecSettlementMode,
    safety_prevalidated: bool,
    invocation_id: Option<&str>,
) -> ToolExecutionStatus {
    execute_tool_with_timeout_ref_mode(
        registry,
        name,
        args,
        &CancellationTokens::new(ctrl_c_state, ctrl_c_notify),
        progress_reporter,
        max_tool_retries,
        true,
        exec_settlement_mode,
        safety_prevalidated,
        invocation_id,
    )
    .await
}

#[allow(
    clippy::too_many_arguments,
    reason = "Threads one tool call's identity and policy to its attempts."
)]
async fn execute_tool_with_timeout_ref_mode(
    registry: &ToolRegistry,
    name: &str,
    args: &Value,
    tokens: &CancellationTokens,
    progress_reporter: Option<&ProgressReporter>,
    max_tool_retries: usize,
    prevalidated: bool,
    exec_settlement_mode: ExecSettlementMode,
    safety_prevalidated: bool,
    invocation_id: Option<&str>,
) -> ToolExecutionStatus {
    let created_local_reporter = progress_reporter.is_none();
    let fallback_progress_reporter = ProgressReporter::new();
    let progress_reporter = progress_reporter.unwrap_or(&fallback_progress_reporter);

    let timeout_category = registry.timeout_category_for_args(name, args).await;
    let configured_timeout = registry
        .timeout_policy()
        .ceiling_for(timeout_category)
        .unwrap_or(DEFAULT_TOOL_TIMEOUT);
    let timeout_ceiling = if timeout_category == ToolTimeoutCategory::LongRunningCommand {
        configured_timeout.saturating_add(LONG_RUNNING_COMMAND_OUTER_HEADROOM)
    } else {
        configured_timeout
    };
    let retry_allowed = is_retry_safe_tool(registry, name, args);
    let mut retry_policy =
        RetryPolicy::from_retries(max_tool_retries as u32, RETRY_BACKOFF_BASE, MAX_RETRY_BACKOFF, 2.0);
    retry_policy.jitter = 0.15;

    if !retry_allowed && max_tool_retries > 0 {
        debug!(
            target: "vtcode.tool.exec",
            tool = name,
            "tool classified as non-idempotent; retries disabled"
        );
    }

    let result = execute_tool_with_progress(
        registry,
        name,
        args,
        tokens,
        progress_reporter,
        timeout_ceiling,
        timeout_category,
        retry_allowed,
        &retry_policy,
        prevalidated,
        exec_settlement_mode,
        safety_prevalidated,
        invocation_id,
    )
    .await;

    if created_local_reporter {
        fallback_progress_reporter.complete().await;
    }
    result
}

#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)] // internal pipeline function, all params needed
async fn execute_tool_with_progress(
    registry: &ToolRegistry,
    name: &str,
    args: &Value,
    tokens: &CancellationTokens,
    progress_reporter: &ProgressReporter,
    tool_timeout: Duration,
    timeout_category: ToolTimeoutCategory,
    retry_allowed: bool,
    retry_policy: &RetryPolicy,
    prevalidated: bool,
    exec_settlement_mode: ExecSettlementMode,
    safety_prevalidated: bool,
    invocation_id: Option<&str>,
) -> ToolExecutionStatus {
    let deadline = Instant::now() + tool_timeout;
    let kernel_max_retries = if retry_allowed {
        retry_policy.max_attempts.saturating_sub(1) as usize
    } else {
        0
    };
    let mut status = run_attempt_with_logging(
        registry,
        name,
        args,
        tokens,
        progress_reporter,
        deadline.saturating_duration_since(Instant::now()),
        prevalidated,
        exec_settlement_mode,
        0,
        None,
        retry_policy,
        kernel_max_retries,
        safety_prevalidated,
        invocation_id,
    )
    .await;

    let remaining_timeout = deadline.saturating_duration_since(Instant::now());
    status = apply_deadline_status(status, remaining_timeout, name, timeout_category, tool_timeout);

    let retries_used = status
        .error()
        .and_then(|error| error.attempts_made())
        .map(|attempts| attempts.saturating_sub(1) as usize)
        .unwrap_or(0);
    emit_tool_retry_outcome_metric(
        name,
        &status,
        retries_used,
        retry_policy.max_attempts.saturating_sub(1) as usize,
        retry_allowed,
    );
    status
}

// Received HTTP failures and policy denials remain evidence near the deadline.
// Only the outer timeout itself should replace it with a generic timeout.
fn apply_deadline_status(
    status: ToolExecutionStatus,
    remaining: Duration,
    name: &str,
    category: ToolTimeoutCategory,
    timeout: Duration,
) -> ToolExecutionStatus {
    let observed_terminal_failure = status.error().is_some_and(|error| {
        error.error_type == ToolErrorType::PolicyViolation
            || error
                .debug_context
                .as_ref()
                .is_some_and(|context| context.metadata.iter().any(|(key, _)| key == "http_status"))
    });
    if remaining < Duration::from_secs(1)
        && !observed_terminal_failure
        && matches!(status, ToolExecutionStatus::Failure { .. } | ToolExecutionStatus::Timeout { .. })
    {
        create_timeout_error(name, category, Some(timeout))
    } else {
        status
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)] // internal pipeline function, all params needed
async fn run_attempt_with_logging(
    registry: &ToolRegistry,
    name: &str,
    args: &Value,
    tokens: &CancellationTokens,
    progress_reporter: &ProgressReporter,
    timeout: Duration,
    prevalidated: bool,
    exec_settlement_mode: ExecSettlementMode,
    attempt: usize,
    retry_delay: Option<Duration>,
    retry_policy: &RetryPolicy,
    kernel_max_retries: usize,
    safety_prevalidated: bool,
    invocation_id: Option<&str>,
) -> ToolExecutionStatus {
    let attempt_start = Instant::now();
    let status = run_single_tool_attempt(
        registry,
        name,
        args,
        tokens,
        progress_reporter,
        timeout,
        prevalidated,
        exec_settlement_mode,
        retry_policy,
        kernel_max_retries,
        safety_prevalidated,
        invocation_id,
    )
    .await;

    debug!(
        target: "vtcode.tool.exec",
        tool = name,
        attempt = attempt + 1,
        status = status_label(&status),
        elapsed_ms = attempt_start.elapsed().as_millis(),
        retry_delay_ms = retry_delay.map(|d| d.as_millis()),
        category = status.error().map(|error| error.category.user_label()),
        retryable = status.error().map(|error| error.retryable),
        "tool attempt finished"
    );
    status
}

#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)] // internal pipeline function, all params needed
async fn run_single_tool_attempt(
    registry: &ToolRegistry,
    name: &str,
    args: &Value,
    tokens: &CancellationTokens,
    progress_reporter: &ProgressReporter,
    tool_timeout: Duration,
    prevalidated: bool,
    exec_settlement_mode: ExecSettlementMode,
    retry_policy: &RetryPolicy,
    kernel_max_retries: usize,
    safety_prevalidated: bool,
    invocation_id: Option<&str>,
) -> ToolExecutionStatus {
    let start_time = Instant::now();
    let warning_fraction = registry.timeout_policy().warning_fraction();
    let mut warning_guard =
        TimeoutWarningGuard::new(name, start_time, tool_timeout, warning_fraction, Some(progress_reporter.clone()));

    progress_reporter.set_message(format!("Preparing {name}...")).await;
    progress_reporter.set_progress(5).await;

    if let Err(_e) = tokens.state.check_cancellation() {
        progress_reporter.set_message(format!("{name} cancelled")).await;
        progress_reporter.set_progress(100).await;
        warning_guard.cancel().await;
        return ToolExecutionStatus::Cancelled;
    }

    progress_reporter.set_message(format!("Setting up {name} execution...")).await;
    progress_reporter.set_progress(20).await;

    let _progress_update_guard = {
        use crate::agent::runloop::unified::progress::spawn_elapsed_time_updater;
        let handle = spawn_elapsed_time_updater(progress_reporter.clone(), name.to_string(), 500);
        vtcode_commons::TaskGuard::with_label(handle, "tool-progress-update")
    };

    let status = 'execution: {
        if let Err(_e) = tokens.state.check_cancellation() {
            progress_reporter.set_message(format!("{name} cancelled")).await;
            progress_reporter.set_progress(100).await;
            warning_guard.cancel().await;
            break 'execution ToolExecutionStatus::Cancelled;
        }

        progress_reporter.set_message(format!("Executing {name}...")).await;

        let exec_future = async {
            progress_reporter.set_progress(40).await;

            let mut policy = ExecutionPolicySnapshot::default()
                .with_max_retries(kernel_max_retries)
                .with_prevalidated(prevalidated)
                .with_exec_settlement_mode(exec_settlement_mode)
                .with_safety_prevalidated(safety_prevalidated)
                .with_invocation_id(invocation_id.map(str::to_owned));
            policy.retry_base_delay = retry_policy.initial_delay;
            policy.retry_max_delay = retry_policy.max_delay;
            policy.retry_multiplier = retry_policy.multiplier;
            policy.retry_jitter = retry_policy.jitter;

            let request = ToolExecutionRequest::new(name.to_string(), args.clone()).with_policy(policy);
            let outcome = registry
                .execute_public_tool_request_with_deadline(request, start_time + tool_timeout)
                .await;
            let attempts = outcome.attempts.max(1);
            let total_duration_ms = outcome.total_duration.as_millis().min(u128::from(u64::MAX)) as u64;
            let last_error_category = outcome.last_error_category;
            let result: Result<Value, Error> = if let Some(mut output) = outcome.output {
                if let Some(object) = output.as_object_mut() {
                    object.insert(
                        TOOL_EXECUTION_METADATA_FIELD.to_string(),
                        serde_json::json!({
                            "attempts": attempts,
                            "total_duration_ms": total_duration_ms,
                            "last_error_category": last_error_category,
                        }),
                    );
                }
                Ok(output)
            } else if let Some(error) = outcome.error {
                Ok(error
                    .with_attempt(attempts)
                    .with_debug_metadata("total_duration_ms", total_duration_ms.to_string())
                    .to_json_value())
            } else {
                Err(anyhow::anyhow!("tool execution failed without output or error"))
            };

            progress_reporter.set_message(format!("Processing {name} results...")).await;
            progress_reporter.set_progress(90).await;
            result
        };

        if tokens.state.is_cancel_requested() || tokens.state.is_exit_requested() {
            return ToolExecutionStatus::Cancelled;
        }

        enum ExecutionControl {
            Completed(Result<Value, Error>),
            TimedOut,
            Cancelled,
        }

        let exec_future = tokio::time::timeout(tool_timeout, exec_future);
        tokio::pin!(exec_future);
        let keepalive_started_at = tokio::time::Instant::now();
        let mut next_keepalive_at = keepalive_started_at + WAIT_KEEPALIVE_INITIAL;
        let wait_subject = format!("Tool '{name}'");

        let control = loop {
            let cancel_notifier = tokens.notify.notified();
            tokio::pin!(cancel_notifier);
            let keepalive_sleep = tokio::time::sleep_until(next_keepalive_at);
            tokio::pin!(keepalive_sleep);

            let control = tokio::select! {
                biased;
                _ = &mut cancel_notifier => {
                    if tokens.state.check_cancellation().is_ok() {
                        // A wake without a stop (an unanswered quit request,
                        // a fresh submission) keeps polling this same call.
                        // Rebuilding the future would run the tool twice.
                        continue;
                    }
                    ExecutionControl::Cancelled
                }
                result = &mut exec_future => {
                    match result {
                        Ok(val) => ExecutionControl::Completed(val),
                        Err(_) => ExecutionControl::TimedOut,
                    }
                }
                _ = &mut keepalive_sleep => {
                    let elapsed = keepalive_started_at.elapsed();
                    progress_reporter
                        .set_message(wait_keepalive_message(&wait_subject, elapsed))
                        .await;
                    next_keepalive_at += WAIT_KEEPALIVE_INTERVAL;
                    tokio::task::yield_now().await;
                    continue;
                }
            };
            break control;
        };

        match control {
            ExecutionControl::Cancelled => {
                terminate_active_exec_sessions(registry, name, "cancelled", &tokens.state).await;
                progress_reporter.set_message(format!("{name} cancelled")).await;
                progress_reporter.set_progress(100).await;
                break 'execution ToolExecutionStatus::Cancelled;
            }
            ExecutionControl::Completed(result) => {
                break 'execution match result {
                    Ok(output) => {
                        progress_reporter.set_message(format!("{name} completed")).await;
                        progress_reporter.set_progress(100).await;
                        process_llm_tool_output(output)
                    }
                    Err(error) => {
                        progress_reporter.set_message(format!("{name} failed")).await;
                        ToolExecutionStatus::Failure {
                            error: ToolExecutionError::from_anyhow(
                                name,
                                &error,
                                0,
                                false,
                                false,
                                Some("unified_runloop"),
                            )
                            .with_tool_call_context(name, args),
                        }
                    }
                };
            }
            ExecutionControl::TimedOut => {
                terminate_active_exec_sessions(registry, name, "timed out", &tokens.state).await;
                progress_reporter.set_message(format!("{name} timed out")).await;
                let timeout_category = registry.timeout_category_for_args(name, args).await;
                break 'execution create_timeout_error(name, timeout_category, Some(tool_timeout));
            }
        }
    };

    warning_guard.cancel().await;
    status
}

/// Terminate the exec sessions a stopped tool leaves behind. Dropping the
/// tool future only abandons the wait: the child process belongs to the
/// session manager and keeps running until the queued force-cancel event is
/// consumed between turns, so the teardown happens here, where the stop is
/// observed. A cooperative stop tears down foreground sessions; a forced
/// stop ("stop means stop") tears down background sessions too.
async fn terminate_active_exec_sessions(registry: &ToolRegistry, tool_name: &str, reason: &str, state: &CtrlCState) {
    let outcome = if state.is_force_kill() {
        registry.force_cancel_all_sessions_and_observe_cleanup().await
    } else {
        registry.force_cancel_foreground_sessions_and_observe_cleanup().await
    };
    if outcome.2 > 0 {
        debug!(
            target: "vtcode.tool.exec",
            tool = tool_name,
            cancel_reason = reason,
            failed = outcome.2,
            "failed to terminate every exec session after tool interruption"
        );
    }
}

fn is_retry_safe_tool(registry: &ToolRegistry, name: &str, args: &Value) -> bool {
    registry.is_retry_safe_call(name, args)
}

#[cfg(test)]
fn retry_delay_for_status(
    status: &ToolExecutionStatus,
    attempt: usize,
    retry_allowed: bool,
    retry_policy: &RetryPolicy,
) -> Option<Duration> {
    if !retry_allowed {
        return None;
    }

    match status {
        ToolExecutionStatus::Timeout { error } | ToolExecutionStatus::Failure { error } => {
            retry_policy.decision_for_tool_execution_error(error, attempt as u32).delay
        }
        _ => None,
    }
}

fn status_label(status: &ToolExecutionStatus) -> &'static str {
    match status {
        ToolExecutionStatus::Success { command_success, .. } if *command_success => "success",
        ToolExecutionStatus::Success { .. } => "failure",
        ToolExecutionStatus::Failure { .. } => "failure",
        ToolExecutionStatus::Timeout { .. } => "timeout",
        ToolExecutionStatus::Cancelled => "cancelled",
    }
}

fn emit_tool_retry_outcome_metric(
    tool_name: &str,
    status: &ToolExecutionStatus,
    retries_used: usize,
    max_tool_retries: usize,
    retry_allowed: bool,
) {
    let success = matches!(status, ToolExecutionStatus::Success { command_success: true, .. });
    if retries_used == 0 && success {
        return;
    }

    let attempts_made = retries_used.saturating_add(1);
    let exhausted_retry_budget = !success && retry_allowed && retries_used >= max_tool_retries && max_tool_retries > 0;
    tracing::info!(
        target: "vtcode.tool.metrics",
        metric = "tool_retry_outcome",
        tool = tool_name,
        attempts_made,
        retries_used,
        max_tool_retries,
        retry_allowed,
        success,
        exhausted_retry_budget,
        final_status = status_label(status),
        "tool metric"
    );
}

#[cfg(test)]
mod tests {
    use anyhow::anyhow;
    use serde_json::json;
    use tempfile::TempDir;
    use tokio::sync::Notify;
    use vtcode_core::tools::{SafetyContext, ToolInvocationId};

    use super::*;
    use crate::agent::runloop::unified::state::CtrlCState;

    #[test]
    fn near_deadline_http_failure_retains_status_guidance_and_retry_after() {
        let error = ToolExecutionError::from_tool_output(&serde_json::json!({
            "error":"HTTP request failed with status: 429", "http_status":429,
            "retry_after_ms":6000, "next_action":"Disclose the external limitation."
        }))
        .unwrap();
        let status = apply_deadline_status(
            ToolExecutionStatus::Failure { error },
            Duration::from_millis(10),
            "web_fetch",
            ToolTimeoutCategory::Default,
            Duration::from_secs(30),
        );
        assert!(matches!(status, ToolExecutionStatus::Failure { .. }));
        let wire = status.error().unwrap().to_json_value();
        assert_eq!(wire["error"]["http_status"], 429);
        assert_eq!(wire["error"]["retry_after_ms"], 6000);
        assert_eq!(wire["error"]["recovery_suggestions"][0], "Disclose the external limitation.");
        let denied = apply_deadline_status(
            ToolExecutionStatus::Failure {
                error: ToolExecutionError::policy_violation("web_fetch", "denied by policy"),
            },
            Duration::ZERO,
            "web_fetch",
            ToolTimeoutCategory::Default,
            Duration::from_secs(30),
        );
        assert!(matches!(denied, ToolExecutionStatus::Failure { .. }));
        assert_eq!(denied.error().unwrap().error_type, ToolErrorType::PolicyViolation);
        assert!(!denied.error().unwrap().retryable);
        let ordinary = ToolExecutionStatus::Failure {
            error: ToolExecutionError::new("read_file", ToolErrorType::NetworkError, "connection reset"),
        };
        assert!(matches!(
            apply_deadline_status(
                ordinary,
                Duration::ZERO,
                "read_file",
                ToolTimeoutCategory::Default,
                Duration::from_secs(30)
            ),
            ToolExecutionStatus::Timeout { .. }
        ));
    }

    #[test]
    fn first_retry_backoff_is_non_zero_and_meaningful() {
        let delay = RetryPolicy::from_retries(2, RETRY_BACKOFF_BASE, MAX_RETRY_BACKOFF, 2.0).delay_for_attempt(0);
        assert!(delay >= RETRY_BACKOFF_BASE);
        assert!(delay <= MAX_RETRY_BACKOFF);
    }

    #[test]
    fn retry_delay_honors_retry_safety_gate() {
        let timeout_status =
            create_timeout_error("read_file", ToolTimeoutCategory::Default, Some(Duration::from_secs(1)));
        let policy = RetryPolicy::from_retries(2, RETRY_BACKOFF_BASE, MAX_RETRY_BACKOFF, 2.0);

        assert!(retry_delay_for_status(&timeout_status, 0, true, &policy).is_some());
        assert!(retry_delay_for_status(&timeout_status, 0, false, &policy).is_none());
    }

    #[test]
    fn retry_delay_skips_policy_and_validation_failures() {
        let denied = ToolExecutionStatus::Failure {
            error: ToolExecutionError::from_anyhow(
                "tool",
                &anyhow!("tool denied by policy"),
                0,
                false,
                false,
                Some("test"),
            ),
        };
        let invalid = ToolExecutionStatus::Failure {
            error: ToolExecutionError::from_anyhow(
                "tool",
                &anyhow!("invalid arguments: missing field"),
                0,
                false,
                false,
                Some("test"),
            ),
        };
        let policy = RetryPolicy::from_retries(2, RETRY_BACKOFF_BASE, MAX_RETRY_BACKOFF, 2.0);

        assert!(retry_delay_for_status(&denied, 0, true, &policy).is_none());
        assert!(retry_delay_for_status(&invalid, 0, true, &policy).is_none());
    }

    #[test]
    fn retry_delay_allows_network_and_rate_limit_failures() {
        let network = ToolExecutionStatus::Failure {
            error: ToolExecutionError::from_anyhow(
                "tool",
                &anyhow!("network connection reset"),
                0,
                false,
                false,
                Some("test"),
            ),
        };
        let rate_limit = ToolExecutionStatus::Failure {
            error: ToolExecutionError::from_anyhow(
                "tool",
                &anyhow!("429 Too Many Requests"),
                0,
                false,
                false,
                Some("test"),
            ),
        };
        let policy = RetryPolicy::from_retries(2, RETRY_BACKOFF_BASE, MAX_RETRY_BACKOFF, 2.0);

        assert!(retry_delay_for_status(&network, 0, true, &policy).is_some());
        assert!(retry_delay_for_status(&rate_limit, 0, true, &policy).is_some());
    }

    #[test]
    fn non_zero_command_is_failure_in_retry_metrics() {
        let status = ToolExecutionStatus::Success {
            output: json!({"exit_code": 1}),
            stdout: None,
            modified_files: Vec::new(),
            command_success: false,
        };

        assert_eq!(status_label(&status), "failure");
    }

    #[tokio::test]
    async fn retry_safety_allows_read_only_and_blocks_mutating() {
        let temp_dir = TempDir::new().expect("temp dir");
        let registry = ToolRegistry::new(temp_dir.path().to_path_buf()).await;

        assert!(is_retry_safe_tool(
            &registry,
            vtcode_core::config::constants::tools::READ_FILE,
            &json!({"path": "Cargo.toml"})
        ));
        assert!(!is_retry_safe_tool(
            &registry,
            vtcode_core::config::constants::tools::WRITE_FILE,
            &json!({"path": "scratch.txt", "content": "x"})
        ));
    }

    #[tokio::test]
    async fn prevalidated_execution_admits_safety_once() {
        let temp_dir = TempDir::new().expect("temp dir");
        // Canonicalize so the workspace root and file path share one prefix;
        // on macOS TempDir returns a /var/folders alias of /private/var/folders
        // and mixed prefixes trip the workspace containment check.
        let workspace = vtcode_commons::canonicalize(temp_dir.path()).expect("canonicalize temp dir");
        let registry = ToolRegistry::new(workspace.clone()).await;
        let read_path = workspace.join("README.md");
        tokio::fs::write(&read_path, "hello").await.expect("write file");

        let gateway = registry.safety_gateway();
        gateway.set_rate_limits(1, Some(1));
        gateway.start_turn();

        let safety_result = gateway
            .check_and_record_with_id(
                &SafetyContext::new("test-session"),
                vtcode_core::config::constants::tools::READ_FILE,
                &json!({ "path": read_path }),
                Some(ToolInvocationId::new()),
            )
            .await;
        assert!(matches!(
            safety_result.decision,
            vtcode_core::tools::SafetyDecision::Allow | vtcode_core::tools::SafetyDecision::NeedsApproval(_)
        ));

        let ctrl_c_state = Arc::new(CtrlCState::new());
        let ctrl_c_notify = Arc::new(Notify::new());
        let status = execute_tool_with_timeout_ref_prevalidated(
            &registry,
            vtcode_core::config::constants::tools::READ_FILE,
            &json!({ "path": read_path }),
            &ctrl_c_state,
            &ctrl_c_notify,
            None,
            0,
            ExecSettlementMode::Manual,
            true,
            None,
        )
        .await;

        // A double-admitting regression would record a second time inside the
        // registry and deny this execution; success pins single admission.
        assert!(matches!(status, ToolExecutionStatus::Success { .. }));
        let second = gateway
            .check_and_record_with_id(
                &SafetyContext::new("test-session"),
                vtcode_core::config::constants::tools::READ_FILE,
                &json!({ "path": read_path }),
                Some(ToolInvocationId::new()),
            )
            .await;
        assert!(second.decision.is_denied(), "exactly one recording must exist");
    }
}
