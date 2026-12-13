//! Executor trait boundary and pure eval orchestration.
//!
//! The [`EvalExecutor`] trait isolates the harness orchestration from the
//! concrete agent runner. This is the "interface guard rail": `run_suite`
//! depends only on the trait, so it can be unit-tested with a fake executor
//! and the production executor implementation can be swapped
//! without touching the orchestration logic.

use anyhow::Result;
use async_trait::async_trait;
use futures::{StreamExt, stream};

use crate::grade::grade_attempt;
use crate::task::{EvalTask, RunOutcome};
use crate::{
    EvalReport, EvalRunResult, EvalSuite, SuiteReport, aggregate_metrics, build_task_report, compute_metric_with_k,
};

/// Controls bounded eval scheduling and the sampling value used by metrics.
#[derive(Debug, Clone, Copy)]
pub struct EvalRunOptions {
    /// Maximum number of attempts executing concurrently.
    pub concurrency: usize,
    /// Sampling value for pass@k/pass^k. Defaults to the suite attempt count.
    pub metric_k: Option<u32>,
}

impl Default for EvalRunOptions {
    fn default() -> Self {
        Self { concurrency: 2, metric_k: None }
    }
}

/// Executes a single eval task attempt and returns the verified outcome.
///
/// Implementations own the full "execute this task" semantics — running the
/// agent and applying any environment verification (probes). Keeping this
/// behind a trait decouples the orchestration in [`run_suite`] from the
/// concrete runner, which makes the harness independently testable.
#[async_trait]
pub trait EvalExecutor: Send + Sync {
    /// Run one attempt of `task` and return the outcome.
    async fn execute_task(&self, task: &EvalTask) -> Result<EvalRunResult>;

    /// Run a numbered attempt. Existing executors remain source-compatible;
    /// production executors override this to isolate each attempt.
    async fn execute_task_attempt(&self, task: &EvalTask, attempt: u32) -> Result<EvalRunResult> {
        let mut result = self.execute_task(task).await?;
        result.attempt = attempt;
        Ok(result)
    }
}

/// Pure orchestration core: loop tasks × attempts through the executor,
/// compute per-task metrics, and assemble the report.
///
/// This function performs no file I/O, no config reads, and no trust checks —
/// those belong to the caller. It depends only on [`EvalExecutor`], which makes
/// it fully unit-testable with an in-memory fake (see `executor::tests`).
///
/// Outcome verification beyond process grading belongs to the executor
/// (trait contract). Callers whose executor credits agent claims should
/// additionally call `EvalSuite::validate_verification_signals`, as the
/// `vtcode eval` CLI does; `run_suite` alone will happily pass a do-nothing
/// attempt against a budget-only task from a claim-based executor.
pub async fn run_suite(executor: &dyn EvalExecutor, suite: &EvalSuite) -> Result<EvalReport> {
    run_suite_with_options(executor, suite, EvalRunOptions::default()).await
}

/// Execute a suite with bounded concurrency and deterministic report order.
pub async fn run_suite_with_options(
    executor: &dyn EvalExecutor,
    suite: &EvalSuite,
    options: EvalRunOptions,
) -> Result<EvalReport> {
    suite.validate()?;
    let metric_k = options.metric_k.unwrap_or(suite.attempts);
    anyhow::ensure!(metric_k >= 1 && metric_k <= suite.attempts, "evaluation metric k must be between 1 and attempts");
    let concurrency = options.concurrency.max(1);

    let jobs =
        suite.tasks.iter().enumerate().flat_map(|(task_index, task)| {
            (1..=suite.attempts).map(move |attempt| (task_index, task.clone(), attempt))
        });
    // Drain every in-flight attempt before propagating an error. A production
    // executor may own an isolated worktree or another external resource that
    // is cleaned up after its future completes; `try_collect` would drop the
    // remaining futures on the first error and strand those resources.
    let mut results: Vec<(usize, u32, EvalRunResult)> = stream::iter(jobs)
        .map(|(task_index, task, attempt)| async move {
            let result = executor.execute_task_attempt(&task, attempt).await?;
            Ok::<_, anyhow::Error>((task_index, attempt, result))
        })
        .buffer_unordered(concurrency)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    for (task_index, expected_attempt, result) in &results {
        let expected_task = suite
            .tasks
            .get(*task_index)
            .ok_or_else(|| anyhow::anyhow!("executor returned an unknown task index {task_index}"))?;
        anyhow::ensure!(
            result.task_id == expected_task.id,
            "executor returned task id '{}' for task '{}' attempt {}",
            result.task_id,
            expected_task.id,
            expected_attempt
        );
        anyhow::ensure!(
            result.attempt == *expected_attempt,
            "executor returned attempt {} for task '{}' attempt {}",
            result.attempt,
            expected_task.id,
            expected_attempt
        );
    }
    // Grade process/efficiency expectations against the recorded trace and
    // cost evidence. Only a claimed Pass can be downgraded: Fail/Error
    // attempts already count against the task, and re-grading them would
    // bury the executor's own error message.
    for (task_index, _, result) in &mut results {
        if result.outcome != RunOutcome::Pass {
            continue;
        }
        let Some(task) = suite.tasks.get(*task_index) else {
            continue;
        };
        if !task.has_process_expectations() {
            continue;
        }
        let violations = grade_attempt(task, result);
        if !violations.is_empty() {
            result.outcome = RunOutcome::Fail;
            let reason = format!("process/efficiency expectations failed: {}", violations.join("; "));
            // Preserve any diagnostic the executor already attached, but
            // bound it tighter so the appended violations stay visible
            // when the collected reason is capped for the report.
            result.error_message = Some(match result.error_message.take() {
                Some(existing) => format!("{}; {reason}", bounded_failure_reason_with_cap(&existing, 256)),
                None => reason,
            });
        }
    }
    results.sort_by_key(|(task_index, attempt, _)| (*task_index, *attempt));

    let mut all_task_reports = Vec::new();
    let mut all_cost_usd = 0.0;
    let mut known_cost_runs = 0u32;
    let mut unpriced_runs = 0u32;
    let mut duration_secs = 0.0;
    let mut trace_summary: Option<crate::trace_analyzer::HarnessTraceSummary> = None;

    for (task_index, task) in suite.tasks.iter().enumerate() {
        let run_results: Vec<EvalRunResult> = results
            .iter()
            .filter(|(index, _, _)| *index == task_index)
            .map(|(_, _, result)| result.clone())
            .collect();
        for result in &run_results {
            duration_secs += result.duration_secs;
            if let Some(cost) = crate::report::priced_cost(result.cost_usd) {
                all_cost_usd += cost;
                known_cost_runs = known_cost_runs.saturating_add(1);
            } else {
                unpriced_runs = unpriced_runs.saturating_add(1);
            }
            if let Some(summary) = &result.trace_summary {
                trace_summary.get_or_insert_with(Default::default).merge(summary);
            }
        }
        let metric = compute_metric_with_k(&task.id, &run_results, metric_k)?;
        let mut task_report = build_task_report(&task.id, &task.name, task.category, metric);
        for result in &run_results {
            if result.outcome != RunOutcome::Pass
                && let Some(reason) = result.error_message.as_deref().map(bounded_failure_reason)
                && !task_report.failure_reasons.contains(&reason)
            {
                task_report.failure_reasons.push(reason);
            }
        }
        all_task_reports.push(task_report);
    }

    let all_metrics: Vec<_> = all_task_reports.iter().map(|r| r.metric.clone()).collect();
    let cap_metrics: Vec<_> = all_task_reports
        .iter()
        .filter(|r| r.category == "Capability")
        .map(|r| r.metric.clone())
        .collect();
    let reg_metrics: Vec<_> = all_task_reports
        .iter()
        .filter(|r| r.category == "Regression")
        .map(|r| r.metric.clone())
        .collect();

    let efficiency = crate::report::CostEfficiency::from_runs(results.iter().map(|(_, _, result)| result));

    Ok(EvalReport {
        generated_at: chrono::Utc::now().to_rfc3339(),
        suites: vec![SuiteReport {
            suite_id: suite.id.clone(),
            suite_name: suite.name.clone(),
            task_reports: all_task_reports,
            aggregate: aggregate_metrics(&all_metrics),
            capability_metrics: aggregate_metrics(&cap_metrics),
            regression_metrics: aggregate_metrics(&reg_metrics),
            cost_usd: (known_cost_runs > 0).then_some(all_cost_usd),
            unpriced_runs,
            duration_secs,
            trace_summary,
            mean_cost_per_attempt: efficiency.mean_cost_per_attempt,
            cost_per_solve: efficiency.cost_per_solve,
            mean_tokens_per_attempt: efficiency.mean_tokens_per_attempt,
            mean_turns_per_attempt: efficiency.mean_turns_per_attempt,
        }],
    })
}

/// Cap on failure reasons copied into reports. Reports are the publishable
/// surface (the JSON envelope is meant to be shared), so executor-supplied
/// text is flattened to one bounded line (control characters become
/// spaces) instead of passed through verbatim.
const MAX_FAILURE_REASON_CHARS: usize = 512;

fn bounded_failure_reason(reason: &str) -> String {
    bounded_failure_reason_with_cap(reason, MAX_FAILURE_REASON_CHARS)
}

fn bounded_failure_reason_with_cap(reason: &str, cap: usize) -> String {
    let mut bounded = String::new();
    for (index, character) in reason.chars().enumerate() {
        if index == cap {
            bounded.push('…');
            break;
        }
        bounded.push(if character.is_control() { ' ' } else { character });
    }
    bounded
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::{EvalCategory, EvalRunResult, EvalTask, RunOutcome};
    use crate::trace_analyzer::HarnessTraceSummary;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::time::{Duration, sleep};

    /// In-memory fake executor for isolating `run_suite`.
    struct FakeExecutor {
        outcomes: Vec<RunOutcome>,
        calls: AtomicUsize,
    }

    #[async_trait]
    impl EvalExecutor for FakeExecutor {
        async fn execute_task(&self, _task: &EvalTask) -> Result<EvalRunResult> {
            let i = self.calls.fetch_add(1, Ordering::SeqCst);
            let outcome = self.outcomes[i % self.outcomes.len()];
            Ok(EvalRunResult {
                task_id: _task.id.clone(),
                outcome,
                error_message: None,
                duration_secs: 0.0,
                attempt: (i + 1) as u32,
                cost_usd: None,
                transcript_path: None,
                trace_summary: None,
            })
        }
    }

    fn suite(attempts: u32) -> EvalSuite {
        EvalSuite {
            id: "s1".into(),
            name: "demo".into(),
            tasks: vec![
                EvalTask {
                    id: "t1".into(),
                    name: "t1".into(),
                    category: EvalCategory::Capability,
                    prompt: "p".into(),
                    verify_commands: vec!["true".into()],
                    timeout_secs: None,
                    expected_tools: vec![],
                    forbidden_tools: vec![],
                    max_turns: None,
                    max_tool_calls: None,
                    max_tokens: None,
                    max_cost_usd: None,
                },
                EvalTask {
                    id: "t2".into(),
                    name: "t2".into(),
                    category: EvalCategory::Regression,
                    prompt: "p".into(),
                    verify_commands: vec!["true".into()],
                    timeout_secs: None,
                    expected_tools: vec![],
                    forbidden_tools: vec![],
                    max_turns: None,
                    max_tool_calls: None,
                    max_tokens: None,
                    max_cost_usd: None,
                },
            ],
            attempts,
        }
    }

    #[tokio::test]
    async fn run_suite_aggregates_capability_and_regression() {
        // t1 gets [Pass, Fail]; t2 gets [Pass, Pass]
        let exec = FakeExecutor {
            outcomes: vec![RunOutcome::Pass, RunOutcome::Fail, RunOutcome::Pass, RunOutcome::Pass],
            calls: AtomicUsize::new(0),
        };
        let report = run_suite(&exec, &suite(2)).await.unwrap();
        let s = &report.suites[0];
        // With k=attempts, t1's two-sample pass@2 is 1.0 and t2 is 1.0.
        assert_eq!(s.aggregate.passed_runs, 3);
        assert_eq!(s.aggregate.total_runs, 4);
        assert!((s.capability_metrics.pass_at_k - 1.0).abs() < 1e-9);
        assert!((s.regression_metrics.pass_at_k - 1.0).abs() < 1e-9);
        assert!(s.capability_metrics.pass_all_k < 1.0);
        assert_eq!(s.regression_metrics.pass_all_k, 1.0);
    }

    struct BoundedExecutor {
        active: AtomicUsize,
        max_active: AtomicUsize,
    }

    #[async_trait]
    impl EvalExecutor for BoundedExecutor {
        async fn execute_task(&self, task: &EvalTask) -> Result<EvalRunResult> {
            self.execute_task_attempt(task, 1).await
        }

        async fn execute_task_attempt(&self, task: &EvalTask, attempt: u32) -> Result<EvalRunResult> {
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(active, Ordering::SeqCst);
            sleep(Duration::from_millis(5)).await;
            self.active.fetch_sub(1, Ordering::SeqCst);
            Ok(EvalRunResult {
                task_id: task.id.clone(),
                outcome: RunOutcome::Pass,
                error_message: None,
                duration_secs: 0.005,
                attempt,
                cost_usd: Some(0.0),
                transcript_path: None,
                trace_summary: None,
            })
        }
    }

    #[tokio::test]
    async fn run_suite_bounds_attempts_and_keeps_report_order() {
        let executor = Arc::new(BoundedExecutor {
            active: AtomicUsize::new(0),
            max_active: AtomicUsize::new(0),
        });
        let report =
            run_suite_with_options(executor.as_ref(), &suite(4), EvalRunOptions { concurrency: 2, metric_k: Some(2) })
                .await
                .expect("bounded suite should complete");

        assert!(executor.max_active.load(Ordering::SeqCst) <= 2);
        let task_reports = &report.suites[0].task_reports;
        assert_eq!(
            task_reports
                .iter()
                .map(|report| report.metric.task_id.as_str())
                .collect::<Vec<_>>(),
            ["t1", "t2"]
        );
        assert_eq!(report.suites[0].unpriced_runs, 0);
        assert_eq!(report.suites[0].cost_usd, Some(0.0));
    }

    struct IdentityViolatingExecutor;

    #[async_trait]
    impl EvalExecutor for IdentityViolatingExecutor {
        async fn execute_task(&self, task: &EvalTask) -> Result<EvalRunResult> {
            Ok(EvalRunResult {
                task_id: task.id.clone(),
                outcome: RunOutcome::Pass,
                error_message: None,
                duration_secs: 0.0,
                attempt: 1,
                cost_usd: None,
                transcript_path: None,
                trace_summary: None,
            })
        }

        async fn execute_task_attempt(&self, task: &EvalTask, _attempt: u32) -> Result<EvalRunResult> {
            let mut result = self.execute_task(task).await?;
            result.task_id = "wrong-task".into();
            result.attempt = 99;
            Ok(result)
        }
    }

    #[tokio::test]
    async fn run_suite_rejects_executor_identity_mismatch() {
        let error = run_suite(&IdentityViolatingExecutor, &suite(1))
            .await
            .expect_err("executor identity mismatch must fail the suite");
        assert!(error.to_string().contains("executor returned task id"));
    }

    struct TracingExecutor {
        trace: Option<crate::trace_analyzer::HarnessTraceSummary>,
        /// Per-task traces for the downgrade test: t1 misses its expected
        /// tool, t2 uses its forbidden tool.
        per_task: bool,
    }

    #[async_trait]
    impl EvalExecutor for TracingExecutor {
        async fn execute_task(&self, task: &EvalTask) -> Result<EvalRunResult> {
            self.execute_task_attempt(task, 1).await
        }

        async fn execute_task_attempt(&self, task: &EvalTask, attempt: u32) -> Result<EvalRunResult> {
            let trace = if self.per_task {
                match task.id.as_str() {
                    "t1" => Some(trace_with_tools(&["read_file"])),
                    _ => Some(trace_with_tools(&["read_file", "load_skill"])),
                }
            } else {
                self.trace.clone()
            };
            Ok(EvalRunResult {
                task_id: task.id.clone(),
                outcome: RunOutcome::Pass,
                error_message: None,
                duration_secs: 0.0,
                attempt,
                cost_usd: Some(0.01),
                transcript_path: None,
                trace_summary: trace,
            })
        }
    }

    fn trace_with_tools(tools: &[&str]) -> HarnessTraceSummary {
        use std::collections::BTreeMap;
        let counts: BTreeMap<String, u64> = tools.iter().map(|tool| (tool.to_string(), 1)).collect();
        HarnessTraceSummary {
            turns: 2,
            tool_calls: tools.len() as u64,
            tool_counts: counts.clone(),
            successful_tool_counts: counts,
            saw_usage: true,
            ..HarnessTraceSummary::default()
        }
    }

    #[test]
    fn failure_reasons_are_bounded_single_lines() {
        let long = format!("first line\nsecond {}\n", "x".repeat(600));
        let bounded = bounded_failure_reason(&long);
        assert!(!bounded.contains('\n'));
        assert!(bounded.chars().count() <= MAX_FAILURE_REASON_CHARS + 1, "{}", bounded.chars().count());
        assert!(bounded.ends_with('…'));
        assert_eq!(bounded_failure_reason("short reason"), "short reason");
    }

    #[tokio::test]
    async fn run_suite_downgrades_pass_that_misses_process_expectations() {
        let mut suite = suite(1);
        suite.tasks[0].expected_tools = vec!["load_skill".into()];
        suite.tasks[0].max_turns = Some(10);
        suite.tasks[1].forbidden_tools = vec!["load_skill".into()];

        // t1 never loads the skill; t2 loads it against the negative
        // control. Both executor-claimed passes must become fails.
        let executor = TracingExecutor { trace: None, per_task: true };
        let report = run_suite(&executor, &suite).await.expect("suite runs");
        let s = &report.suites[0];
        assert_eq!(s.aggregate.passed_runs, 0, "both claimed passes must be downgraded");
        assert_eq!(s.aggregate.total_runs, 2);
        // Downgrade reasons must reach the report, or a graded fail looks
        // like a nondeterministic flake.
        assert!(
            s.task_reports[0]
                .failure_reasons
                .iter()
                .any(|r| r.contains("expected tool 'load_skill'")),
            "{:?}",
            s.task_reports[0].failure_reasons
        );
        assert!(
            s.task_reports[1]
                .failure_reasons
                .iter()
                .any(|r| r.contains("forbidden tool 'load_skill' was used")),
            "{:?}",
            s.task_reports[1].failure_reasons
        );
        assert!(
            report
                .to_markdown()
                .contains("- Failure t1: process/efficiency expectations failed:")
        );
    }

    #[tokio::test]
    async fn run_suite_keeps_pass_that_meets_process_expectations() {
        let mut suite = suite(1);
        suite.tasks[0].expected_tools = vec!["load_skill".into()];
        suite.tasks[0].max_turns = Some(10);
        suite.tasks[1].forbidden_tools = vec!["web_fetch".into()];

        let executor = TracingExecutor {
            trace: Some(trace_with_tools(&["load_skill"])),
            per_task: false,
        };
        let report = run_suite(&executor, &suite).await.expect("suite runs");
        assert_eq!(report.suites[0].aggregate.passed_runs, 2);
    }

    #[tokio::test]
    async fn run_suite_fails_closed_when_expectations_lack_trace_evidence() {
        let mut suite = suite(1);
        suite.tasks[0].expected_tools = vec!["load_skill".into()];
        let executor = TracingExecutor { trace: None, per_task: false };
        let report = run_suite(&executor, &suite).await.expect("suite runs");
        let s = &report.suites[0];
        assert_eq!(s.aggregate.passed_runs, 1, "only the expectation-free task passes");
    }
}
