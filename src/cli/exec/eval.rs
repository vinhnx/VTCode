//! Eval suite runner for `vtcode exec eval`.
//!
//! The orchestration core lives in `vtcode_eval::run_suite`, which depends
//! only on the [`vtcode_eval::EvalExecutor`] trait. This file wires the
//! production executor ([`AgentRunnerExecutor`]) to that trait, applies the
//! trust/automation guardrails, and handles I/O.

use crate::startup::require_full_auto_workspace_trust;
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vtcode_core::cli::args::EvalOutputFormat;
use vtcode_core::cli::input_hardening::validate_agent_safe_text;
use vtcode_core::config::VTCodeConfig;
use vtcode_core::config::models::ModelId;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::agent::runner::{AgentRunner, RunnerSettings};
use vtcode_core::core::agent::task::{ContextItem, Task, TaskOutcome};
use vtcode_core::core::agent::types::AgentType;
use vtcode_core::core::threads::ThreadBootstrap;
use vtcode_core::exec::events::ThreadEvent;
use vtcode_eval::{
    EvalRunOptions, EvalRunResult, EvalSuite, EvalTask, HarnessTraceSummary, RunOutcome, analyze_jsonl,
    environment::EnvironmentProbe, run_suite_with_options,
};

use super::ExecCommandKind;
use super::run::task_spec;

/// Handle the `vtcode exec eval` / `vtcode eval` command.
pub(crate) async fn handle_eval_command(
    config: &CoreAgentConfig,
    vt_cfg: &VTCodeConfig,
    suite_path: &Path,
    output_path: Option<&Path>,
    format: EvalOutputFormat,
) -> Result<()> {
    let suite_json = tokio::fs::read_to_string(suite_path)
        .await
        .with_context(|| format!("read eval suite from {}", suite_path.display()))?;
    let suite: EvalSuite = serde_json::from_str(&suite_json)
        .with_context(|| format!("parse eval suite JSON from {}", suite_path.display()))?;

    suite.validate()?;
    // The production executor credits passes from the agent's claimed
    // outcome plus probes, so every task needs positive evidence (a verify
    // command or an expected tool) before any attempt runs.
    suite.validate_verification_signals()?;

    eprintln!("Running eval suite: {} ({} tasks, {} attempts each)", suite.name, suite.tasks.len(), suite.attempts);

    // H1: require full-auto workspace trust
    require_full_auto_workspace_trust(config.workspace.as_path(), "eval runs", "eval").await?;

    // H2: require full-auto enabled
    if !vt_cfg.automation.full_auto.enabled {
        bail!("Automation is disabled in configuration. Enable [automation.full_auto] to run eval.");
    }

    let allowed_tools = vt_cfg.automation.full_auto.allowed_tools.clone();
    let executor = AgentRunnerExecutor::new(config, vt_cfg, &allowed_tools);

    let report = run_suite_with_options(&executor, &suite, EvalRunOptions::default()).await?;

    let rendered = match format {
        EvalOutputFormat::Markdown => report.to_markdown(),
        EvalOutputFormat::Json => {
            json_report_envelope(&config.provider, &config.model, suite_path, &suite_json, &report)?
        }
    };
    if let Some(path) = output_path {
        tokio::fs::write(path, &rendered)
            .await
            .with_context(|| format!("write report to {}", path.display()))?;
        eprintln!("\nReport written to {}", path.display());
    } else {
        println!("{rendered}");
    }
    Ok(())
}

/// Reproducible-run envelope for JSON reports: everything a published
/// benchmark result needs to be re-verified later (harness version, model
/// route, exact suite contents, and the aggregated metrics).
#[derive(serde::Serialize)]
struct EvalRunEnvelope<'a> {
    schema_version: u32,
    harness: &'a str,
    harness_version: &'a str,
    provider: &'a str,
    model: &'a str,
    suite_path: String,
    suite_sha256: String,
    report: &'a vtcode_eval::EvalReport,
}

const EVAL_RUN_ENVELOPE_SCHEMA_VERSION: u32 = 1;

fn json_report_envelope(
    provider: &str,
    model: &str,
    suite_path: &Path,
    suite_json: &str,
    report: &vtcode_eval::EvalReport,
) -> Result<String> {
    let digest = Sha256::digest(suite_json.as_bytes());
    let envelope = EvalRunEnvelope {
        schema_version: EVAL_RUN_ENVELOPE_SCHEMA_VERSION,
        harness: "vtcode",
        harness_version: env!("CARGO_PKG_VERSION"),
        provider,
        model,
        suite_path: suite_path.display().to_string(),
        suite_sha256: digest.iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
        report,
    };
    serde_json::to_string_pretty(&envelope).context("serialize eval run envelope")
}

/// Production executor: runs each task through the agent runner and applies
/// environment probes to verify the claimed outcome.
struct AgentRunnerExecutor {
    config: CoreAgentConfig,
    vt_cfg: VTCodeConfig,
    allowed_tools: Vec<String>,
    workspace_root: PathBuf,
}

impl AgentRunnerExecutor {
    fn new(config: &CoreAgentConfig, vt_cfg: &VTCodeConfig, allowed_tools: &[String]) -> Self {
        Self {
            config: config.clone(),
            vt_cfg: vt_cfg.clone(),
            allowed_tools: allowed_tools.to_vec(),
            workspace_root: config.workspace.clone(),
        }
    }
}

#[async_trait::async_trait]
impl vtcode_eval::EvalExecutor for AgentRunnerExecutor {
    async fn execute_task(&self, eval_task: &EvalTask) -> Result<EvalRunResult> {
        Ok(run_eval_task(
            &self.config,
            &self.vt_cfg,
            eval_task,
            &self.allowed_tools,
            &self.config.workspace,
            &self.workspace_root,
            1,
        )
        .await)
    }

    async fn execute_task_attempt(&self, eval_task: &EvalTask, attempt: u32) -> Result<EvalRunResult> {
        let workspace_root = self.workspace_root.clone();
        let worktree_name = format!("eval-{}-{}-{}", uuid::Uuid::new_v4().simple(), eval_task.id, attempt);
        let worktree_path = tokio::task::spawn_blocking(move || {
            vtcode_core::git::WorktreeManager::new(workspace_root).create_from_current(&worktree_name)
        })
        .await
        .context("eval worktree creation task failed")??;
        let mut config = self.config.clone();
        config.workspace = worktree_path.clone();
        let mut result = run_eval_task(
            &config,
            &self.vt_cfg,
            eval_task,
            &self.allowed_tools,
            &worktree_path,
            &self.workspace_root,
            attempt,
        )
        .await;
        result.attempt = attempt;
        let cleanup_name = worktree_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        let root = self.workspace_root.clone();
        match tokio::task::spawn_blocking(move || {
            vtcode_core::git::WorktreeManager::new(root).remove_disposable(&cleanup_name)
        })
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                result.outcome = RunOutcome::Error;
                append_failure_reason(&mut result.error_message, format!("eval worktree cleanup failed: {error:#}"));
            }
            Err(error) => {
                result.outcome = RunOutcome::Error;
                append_failure_reason(&mut result.error_message, format!("eval worktree cleanup task failed: {error}"));
            }
        }
        Ok(result)
    }
}

/// Run a single eval task attempt through the agent runner + probes.
async fn run_eval_task(
    config: &CoreAgentConfig,
    vt_cfg: &VTCodeConfig,
    eval_task: &EvalTask,
    allowed_tools: &[String],
    workspace: &Path,
    trace_root: &Path,
    attempt: u32,
) -> EvalRunResult {
    let start = Instant::now();
    let session_id = format!("eval-{}-attempt-{attempt}", eval_task.id);

    if let Err(e) = validate_agent_safe_text("eval_task.prompt", &eval_task.prompt) {
        return eval_error(&eval_task.id, start, attempt, format!("Prompt validation failed: {e}"));
    }

    // Evals grade the model via probes + process expectations. Repository
    // auto-verification (e.g. a whole-workspace `cargo check` detected from
    // project markers) must not run inside disposable attempt worktrees:
    // measured at 123s of a 300s task budget, its outcome tracks build-cache
    // warmth, not model behavior.
    let mut vt_cfg = vt_cfg.clone();
    vt_cfg.agent.harness.verification.auto_execute = false;

    let model_id = match ModelId::from_config(
        &config.model,
        &config.provider,
        &vt_cfg.provider_overrides,
        &vt_cfg.custom_providers,
    ) {
        Ok(id) => id,
        Err(e) => return eval_error(&eval_task.id, start, attempt, format!("Model not recognized: {e}")),
    };

    let runner_result = AgentRunner::new_with_bootstrap(
        AgentType::Single,
        model_id,
        config.api_key.clone(),
        workspace.to_path_buf(),
        session_id.clone(),
        RunnerSettings {
            reasoning_effort: Some(config.reasoning_effort),
            verbosity: None,
        },
        None,
        ThreadBootstrap::new(None),
        Some(vt_cfg),
    )
    .await;

    let mut runner = match runner_result {
        Ok(r) => r,
        Err(e) => return eval_error(&eval_task.id, start, attempt, format!("Runner creation failed: {e}")),
    };

    runner.enable_full_auto(allowed_tools).await;
    // Pre-approve declared expected tools that are also allowlisted. Some
    // tools (e.g. load_skill, risk-scored out of the auto-approval path by
    // design) stay Prompt-policy, which a quiet eval runner can never
    // approve interactively. The suite author declaring the expectation
    // plus the user's allowlist membership is the approval; anything not
    // in allowed_tools is never pre-approved, and a configured Deny still
    // wins at the authorize gate (approval is not a policy override).
    // Tokens are minted against the task budget so long attempts cannot
    // exhaust a magic small count mid-run.
    {
        let registry = runner.tool_registry();
        let tokens = eval_task.max_tool_calls.unwrap_or(64).clamp(16, 512);
        for tool in &eval_task.expected_tools {
            let allowlisted = allowed_tools
                .iter()
                .any(|allowed| allowed.trim() == "*" || allowed.trim() == tool.as_str());
            if allowlisted {
                for _ in 0..tokens {
                    registry.mark_tool_preapproved(tool).await;
                }
            }
        }
    }
    runner.set_quiet(true);
    // Outcome grading is external (probes + process expectations); waive the
    // completion-verification freshness gate so repository auto-verifiers
    // never run inside attempt worktrees (see vt_cfg override above).
    runner.disable_completion_verification();

    // Capture events as they are recorded so a timed-out or errored attempt
    // still yields its partial trace. The timeout below drops the execution
    // future, and with it the events that otherwise exist only on the Ok
    // result payload; the sink stream is independent of that future.
    const MAX_CAPTURED_EVENTS: usize = 100_000;
    let captured_events = Arc::new(Mutex::new(Vec::<ThreadEvent>::new()));
    let capture_truncated = Arc::new(AtomicBool::new(false));
    {
        let captured_events = Arc::clone(&captured_events);
        let capture_truncated = Arc::clone(&capture_truncated);
        runner.set_event_handler(move |event| {
            match captured_events.lock() {
                Ok(mut buffer) => {
                    if buffer.len() < MAX_CAPTURED_EVENTS {
                        buffer.push(event.clone());
                    } else {
                        capture_truncated.store(true, Ordering::SeqCst);
                    }
                }
                // Poisoned lock: drop the event but never silently — the
                // persisted summary must not pretend the trace is complete.
                Err(_) => capture_truncated.store(true, Ordering::SeqCst),
            }
        });
    }

    let ts = task_spec(
        &ExecCommandKind::Eval {
            suite_path: PathBuf::new(),
            output_path: None,
            format: EvalOutputFormat::Markdown,
        },
        false,
    );
    let task = Task {
        id: eval_task.id.clone(),
        title: eval_task.name.clone(),
        description: eval_task.prompt.clone(),
        instructions: Some(ts.instructions.to_string()),
    };

    // Zero internal retries: eval attempts are already independent samples
    // (pass@k/pass^k), and a whole-task retry inside one attempt doubles
    // its time budget on transient errors — a prime timeout amplifier at
    // 25-40s per turn. One attempt must be one execution.
    let exec_result = if let Some(timeout_secs) = eval_task.timeout_secs {
        match tokio::time::timeout(
            Duration::from_secs(timeout_secs),
            runner.execute_task_with_retry(&task, &[] as &[ContextItem], 0),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(vtcode_core::error::VtCodeError::execution(
                vtcode_core::error::ErrorCode::Timeout,
                format!("evaluation task exceeded timeout of {timeout_secs}s"),
            )),
        }
    } else {
        runner.execute_task_with_retry(&task, &[] as &[ContextItem], 0).await
    };
    let duration_secs = start.elapsed().as_secs_f64();
    // Take (not clone) the capture buffer: on the success path the result
    // payload wins and this buffer is discarded, so cloning it was waste.
    let captured_events = {
        let mut guard = captured_events.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::take(&mut *guard)
    };
    let trace_capture_note = capture_truncated
        .load(Ordering::SeqCst)
        .then_some("trace capture incomplete (event cap reached or lock poisoned)");
    let result_events: &[ThreadEvent] = exec_result
        .as_ref()
        .ok()
        .map(|result| result.thread_events.as_slice())
        .unwrap_or(&[]);
    // Prefer the result payload (it passes through lifecycle completion on
    // `take_events`); fall back to the sink capture for timeout/error runs
    // whose payload never materialized.
    let trace_events = trace_events_or_captured(result_events, &captured_events);
    // The capture note only belongs on runs whose persisted trace actually
    // came from the sink; a complete result payload needs no caveat.
    let capture_was_used = result_events.is_empty() && !captured_events.is_empty();
    // No events (errored run): record no trace summary at all. Persisting
    // an empty slice would fabricate an all-zero summary that grading
    // must never mistake for evidence.
    let (transcript_path, trace_summary) = if trace_events.is_empty() {
        (None, None)
    } else {
        match persist_eval_trace(trace_root, &eval_task.id, attempt, trace_events).await {
            Ok((path, summary)) => (Some(path), Some(summary)),
            Err(error) => {
                tracing::warn!(task_id = %eval_task.id, attempt, error = %error, "failed to persist eval trace");
                (None, None)
            }
        }
    };
    let cost_usd = exec_result
        .as_ref()
        .ok()
        .and_then(|result| result.total_cost_usd)
        .filter(|cost| cost.is_finite() && *cost >= 0.0);

    // Execution failures carry their message into the report; discarding
    // it left the common production failure paths with no failure reason.
    let (exec_outcome, mut exec_error_message) = match &exec_result {
        Ok(result) if matches!(result.outcome, TaskOutcome::Success | TaskOutcome::StoppedNoAction) => {
            (RunOutcome::Pass, None)
        }
        Ok(result) => (RunOutcome::Fail, Some(format!("agent finished without success: {:?}", result.outcome))),
        Err(error) => (RunOutcome::Error, Some(error.to_string())),
    };
    if capture_was_used && let Some(note) = trace_capture_note {
        tracing::warn!(task_id = %eval_task.id, attempt, "{note}");
        append_failure_reason(&mut exec_error_message, note.to_string());
    }

    if exec_outcome == RunOutcome::Pass {
        let probes = build_probes(eval_task);
        if !probes.is_empty() && !probes.iter().all(|p| p.check(workspace)) {
            return EvalRunResult {
                task_id: eval_task.id.clone(),
                outcome: RunOutcome::Fail,
                transcript_path,
                cost_usd,
                duration_secs,
                attempt,
                error_message: Some(match (capture_was_used, trace_capture_note) {
                    (true, Some(note)) => {
                        format!("Environment probes failed after agent claimed success; {note}")
                    }
                    _ => "Environment probes failed after agent claimed success".to_string(),
                }),
                trace_summary,
            };
        }
    }

    EvalRunResult {
        task_id: eval_task.id.clone(),
        outcome: exec_outcome,
        transcript_path,
        cost_usd,
        duration_secs,
        attempt,
        error_message: exec_error_message,
        trace_summary,
    }
}

/// Trace source for one attempt: the completed result's events win; the
/// sink capture covers runs whose result never materialized (timeout/error).
fn trace_events_or_captured<'a>(result_events: &'a [ThreadEvent], captured: &'a [ThreadEvent]) -> &'a [ThreadEvent] {
    if result_events.is_empty() {
        captured
    } else {
        result_events
    }
}

/// Append a failure reason without discarding the diagnostic already there.
fn append_failure_reason(slot: &mut Option<String>, reason: String) {
    *slot = Some(match slot.take() {
        Some(existing) => format!("{existing}; {reason}"),
        None => reason,
    });
}

/// M1: DRY helper for error EvalRunResult construction.
fn eval_error(task_id: &str, start: Instant, attempt: u32, message: String) -> EvalRunResult {
    EvalRunResult {
        task_id: task_id.into(),
        outcome: RunOutcome::Error,
        transcript_path: None,
        cost_usd: None,
        duration_secs: start.elapsed().as_secs_f64(),
        attempt,
        error_message: Some(message),
        trace_summary: None,
    }
}

async fn persist_eval_trace(
    trace_root: &Path,
    task_id: &str,
    attempt: u32,
    events: &[ThreadEvent],
) -> Result<(String, HarnessTraceSummary)> {
    let trusted_root = vtcode_commons::canonicalize(trace_root)
        .with_context(|| format!("resolve eval trace root {}", trace_root.display()))?;

    let task_component = task_id
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>();
    let task_component = if task_component.is_empty() {
        "task"
    } else {
        &task_component
    };
    // An empty event slice would persist as an all-zero summary that looks
    // like trace evidence to process grading. Refuse it: no events means
    // no trace, and the caller records trace_summary=None (fail-closed).
    anyhow::ensure!(!events.is_empty(), "no trace events to persist for task '{task_id}'");
    let file_name = format!("{task_component}-attempt-{attempt}-{}.jsonl", uuid::Uuid::new_v4().simple());
    let mut jsonl = String::new();
    for event in events {
        let line = serde_json::to_string(event).context("serialize eval trace event")?;
        jsonl.push_str(&line);
        jsonl.push('\n');
    }
    let relative_path = Path::new(".vtcode").join("eval").join("traces").join(&file_name);
    let write_root = trusted_root.clone();
    let write_path = relative_path.clone();
    let contents = jsonl.as_bytes().to_vec();
    tokio::task::spawn_blocking(move || {
        vtcode_commons::fs::bound_file::write_file_beneath(&write_root, &write_path, &contents)
    })
    .await
    .context("eval trace write task panicked")?
    .with_context(|| format!("write eval trace {}", trusted_root.join(&relative_path).display()))?;
    let path = trusted_root.join(&relative_path);
    let summary = analyze_jsonl(&jsonl).context("analyze persisted eval trace")?;
    Ok((path.to_string_lossy().into_owned(), summary))
}

/// Build environment probes from an eval task's verify commands.
fn build_probes(eval_task: &EvalTask) -> Vec<EnvironmentProbe> {
    eval_task
        .verify_commands
        .iter()
        .filter_map(|cmd| {
            let parts: Vec<&str> = cmd.split_whitespace().collect();
            if parts.is_empty() {
                return None;
            }
            let command = parts[0].to_string();
            let args: Vec<String> = parts[1..].iter().copied().map(str::to_string).collect();
            Some(EnvironmentProbe::command(command, args))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vtcode_eval::EvalTask;

    #[test]
    fn json_report_envelope_embeds_reproducibility_metadata() {
        let suite_json = r#"{"id":"s","name":"s","attempts":1,"tasks":[]}"#;
        let digest = Sha256::digest(suite_json.as_bytes());
        let expected_sha = digest.iter().map(|byte| format!("{byte:02x}")).collect::<String>();

        let report = vtcode_eval::EvalReport::new("2026-01-01T00:00:00Z", Vec::new());
        let envelope =
            json_report_envelope("openai", "gpt-test", Path::new("suite.json"), suite_json, &report).expect("envelope");
        let value: serde_json::Value = serde_json::from_str(&envelope).expect("valid JSON");

        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["harness"], "vtcode");
        assert_eq!(value["provider"], "openai");
        assert_eq!(value["model"], "gpt-test");
        assert_eq!(value["suite_sha256"], expected_sha);
        assert!(value["report"].is_object());
        assert!(value["model"].is_string());
        assert!(value["provider"].is_string());
    }

    #[test]
    fn build_probes_parses_command_and_args() {
        let task = EvalTask {
            id: "t".into(),
            name: "t".into(),
            category: vtcode_eval::EvalCategory::Capability,
            prompt: "p".into(),
            verify_commands: vec!["cargo test --all".into(), "".into(), "git status".into()],
            timeout_secs: None,
            expected_tools: vec![],
            forbidden_tools: vec![],
            max_turns: None,
            max_tool_calls: None,
            max_tokens: None,
            max_cost_usd: None,
        };
        let probes = build_probes(&task);
        // Empty command is filtered out; the remaining argv must be split
        // exactly into command + args (the enum makes this observable).
        assert_eq!(
            probes,
            vec![
                EnvironmentProbe::command("cargo".into(), vec!["test".into(), "--all".into()]),
                EnvironmentProbe::command("git".into(), vec!["status".into()]),
            ]
        );
    }

    #[test]
    fn build_probes_empty_when_no_commands() {
        let task = EvalTask {
            id: "t".into(),
            name: "t".into(),
            category: vtcode_eval::EvalCategory::Capability,
            prompt: "p".into(),
            verify_commands: vec![],
            timeout_secs: None,
            expected_tools: vec![],
            forbidden_tools: vec![],
            max_turns: None,
            max_tool_calls: None,
            max_tokens: None,
            max_cost_usd: None,
        };
        assert!(build_probes(&task).is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn persist_eval_trace_rejects_symlinked_trace_components() {
        use std::os::unix::fs::symlink;

        let workspace = tempfile::tempdir().expect("workspace tempdir");
        let outside = tempfile::tempdir().expect("outside tempdir");
        std::fs::create_dir_all(workspace.path().join(".vtcode")).expect("create metadata directory");
        symlink(outside.path(), workspace.path().join(".vtcode").join("eval")).expect("create eval symlink");

        // Non-empty events, so the rejection comes from the symlink guard
        // and not the empty-trace refusal.
        let events = [ThreadEvent::ThreadStarted(
            vtcode_core::exec::events::ThreadStartedEvent { thread_id: "eval-test".to_string() },
        )];
        let result = persist_eval_trace(workspace.path(), "task", 1, &events).await;
        assert!(result.is_err(), "trace persistence must reject symlinked eval directories");
        assert!(
            std::fs::read_dir(outside.path())
                .expect("read outside directory")
                .next()
                .is_none()
        );

        std::fs::remove_file(workspace.path().join(".vtcode").join("eval")).expect("remove eval symlink");
        std::fs::remove_dir(workspace.path().join(".vtcode")).expect("remove metadata directory");
        symlink(outside.path(), workspace.path().join(".vtcode")).expect("create metadata symlink");
        let result = persist_eval_trace(workspace.path(), "task", 1, &events).await;
        assert!(result.is_err(), "trace persistence must reject symlinked metadata directories");
        assert!(
            std::fs::read_dir(outside.path())
                .expect("read outside directory")
                .next()
                .is_none()
        );
    }

    #[tokio::test]
    async fn persist_eval_trace_refuses_empty_events() {
        let workspace = tempfile::tempdir().expect("workspace tempdir");
        let result = persist_eval_trace(workspace.path(), "task", 1, &[]).await;
        let error = result.expect_err("empty events must not persist as an all-zero trace summary");
        assert!(error.to_string().contains("no trace events"), "{error:#}");
    }

    #[test]
    fn trace_events_or_captured_prefers_result_then_falls_back() {
        let started = |id: &str| {
            ThreadEvent::ThreadStarted(vtcode_core::exec::events::ThreadStartedEvent { thread_id: id.to_string() })
        };
        let result = [started("result")];
        let captured = [started("captured")];
        // Completed runs keep the authoritative result payload.
        assert!(std::ptr::eq(trace_events_or_captured(&result, &captured), result.as_slice()));
        // Timeout/error runs have no payload: the sink capture is the trace.
        assert!(std::ptr::eq(trace_events_or_captured(&[], &captured), captured.as_slice()));
        assert!(trace_events_or_captured(&[], &[]).is_empty());
    }
}
