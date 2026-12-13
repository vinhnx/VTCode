# vtcode-eval

Agent evaluation framework for VT Code — defines eval tasks, runs them through an agent executor, grades outcomes, and
reports pass@k / pass^k metrics split by capability and regression categories.

The crate is deliberately small and I/O-free at its core: `run_suite` orchestrates the loop of tasks × attempts,
computes per-task metrics, and assembles a report. Everything that touches the filesystem, config, or the concrete agent
runner is pushed behind the `EvalExecutor` trait, so the harness is fully unit-testable with an in-memory fake executor.

## Layout

| Module           | Responsibility                                                                         |
| ---------------- | -------------------------------------------------------------------------------------- |
| `task`           | Data model: `EvalTask`, `EvalCategory`, `RunOutcome`, `EvalRunResult`                  |
| `suite`          | `EvalSuite` — a named set of tasks with an `attempts` count                            |
| `metric`         | `EvalMetric` and combinatorial `pass@k`, independent `pass^k`, and `aggregate_metrics` |
| `executor`       | `EvalExecutor` trait + bounded `run_suite_with_options` orchestration                  |
| `environment`    | `EnvironmentProbe` checks: `CommandProbe`, `FileExistsProbe`, `GitCleanProbe`          |
| `grade`          | `grade_attempt` — process/efficiency expectations graded from trace + cost evidence    |
| `report`         | `EvalReport` / `SuiteReport` / `TaskReport` + `to_markdown` renderer                   |
| `trace_analyzer` | Privacy-preserving JSONL summaries for DeepSeek and VT Code harness traces             |

## Concepts

- **`EvalTask`** — a prompt plus `verify_commands` and an optional `timeout_secs`. `category` is `Capability` or
  `Regression`.
- **`RunOutcome`** — `Pass`, `Fail`, or `Error` for a single task attempt.
- **`EvalMetric`** — combinatorial `pass_at_k`, independent reliability `pass_power_k` (`(passed / attempts)^k`), and
  `pass_all_k`, averaged per task. It also carries the selected `k` and raw `passed_runs` / `total_runs`.
- **`EvalExecutor`** — the trait boundary. Implementors own "run this task" semantics (drive the agent, apply
  environment probes, grade the result). `run_suite` schedules attempts with a default concurrency of two;
  `run_suite_with_options` makes the bound and metric `k` explicit.
- **Process/efficiency expectations** — optional per-task fields graded deterministically from the recorded trace
  and cost by `grade_attempt`: `expected_tools` must have a successful invocation in the trace,
  `forbidden_tools` must not appear at all (skill trigger / negative-control checks, e.g. `load_skill`), and
  `max_turns` / `max_tool_calls` / `max_tokens` / `max_cost_usd` cap thrash and spend. Grading fails closed per
  quantity: recognized activity, a usage record (`saw_usage`), and priced cost are separate evidence. A claimed
  `Pass` that violates an expectation is downgraded to `Fail` by the runner, and the reasons land in
  `TaskReport.failure_reasons`. `EvalSuite::validate` is structural only; callers whose executor credits agent
  claims (the `vtcode eval` CLI) additionally call `validate_verification_signals` to require positive evidence
  (verify command or expected tool) per task.

`HarnessTraceSummary` provides aggregate-only trace facts: turns, bounded tool/error counts, latency, output byte
totals, repetition, and token/cache usage. Raw prompts, arguments, file contents, and output text are not retained. Use
`analyze_jsonl_file` for buffered file analysis or `analyze_jsonl_reader` when the caller already owns a stream.

## Measured results

Live baseline on `meta` / `muse-ember-1.1` (2026-12-13, VT Code 0.190.0): `smoke-workspace-basics` 11/12
(pass@3 1.000, pass^3 0.824, $0.0579 known cost + 1 unpriced attempt; one `nested-structure` attempt timed out
at 300s in both runs) and `skill-trigger-basics` 3/9 (negative control 3/3; explicit-load tasks 0/3 on process
grading with correct outcome files — the model read `SKILL.md` via shell instead of calling `load_skill`, and
wire exposure under the attempted config override is unverified). Full per-task numbers, caveats (including a
since-fixed impossible `git-commit` probe), and reproduction commands: [eval guide](../../../docs/guides/eval.md#measured-results).

## Usage

```rust
use vtcode_eval::{EvalExecutor, run_suite, EvalSuite};

// Implement EvalExecutor to drive your agent + grade outcomes, then:
let report = run_suite(&my_executor, &suite).await?;
println!("{}", report.to_markdown());

// Contract note: the executor owns outcome verification. If your executor
// credits passes from agent claims (as the vtcode eval CLI's does), call
// suite.validate_verification_signals() first so every task requires
// positive evidence; run_suite alone applies only structural validation
// plus process grading.
```

Trace analysis can be kept out of the agent hot path and run against a persisted JSONL session:

```rust
use vtcode_eval::analyze_jsonl_file;

let summary = analyze_jsonl_file("session.jsonl")?;
println!("{} tool calls, {} input tokens", summary.tool_calls, summary.token_usage.input_tokens);
```

The analyzer recognizes both DeepSeek-style records and serialized `vtcode-exec-events::ThreadEvent` shapes.
Thread-level aggregate usage is used only when per-turn usage is absent, preventing double counting.

## Notes

- `run_suite` performs no file I/O or trust checks; the caller owns configuration, while the scheduler rejects
  `attempts == 0` and invalid metric `k` values.
- Reports sum known per-attempt costs and count unknown-pricing attempts separately; unknown cost is never silently
  treated as a known zero.
- `SuiteReport` carries cost-efficiency aggregates — `cost_per_solve`, `mean_cost_per_attempt`,
  `mean_tokens_per_attempt`, `mean_turns_per_attempt`. `cost_per_solve` is `None` when any attempt is unpriced or
  nothing passed; the means cover priced/token/tracked attempts only. The markdown renderer prints them as an
  `Efficiency: cost/solve … · per attempt · tokens · turns` line.
- Environment verification (`EnvironmentProbe`) is a separate concern from outcome grading — executor implementations
  decide whether and how to apply probes before returning a `RunOutcome`.
