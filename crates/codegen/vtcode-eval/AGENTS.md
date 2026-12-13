# vtcode-eval

[Root AGENTS.md](../../../AGENTS.md) | Agent evaluation framework: pass@k / pass^k metrics, capability/regression
evals, environment-based outcome verification.

## Rules

- The manifest lists Clippy checks explicitly (API-style and panic-safety); it does not inherit workspace lints.
- `run_suite_with_options` depends only on `EvalExecutor`: no file I/O, config, or trust checks.
- `EvalSuite` lives once in `suite.rs`; do not duplicate it in `task.rs`.
- `Capability` and `Regression` are the only valid category split keys.

## Gotchas

- Serde accepts `attempts: 0`; the scheduler and CLI reject it before running.
- Probes are separate from grading: executors decide whether to apply them.
- `trace_analyzer` keeps aggregates only: never command arguments, file contents, or tool output.
- `EvalSuite::validate` is structural only; the CLI adds `validate_verification_signals`
  (positive evidence per task). Grading fails closed per quantity: successful
  invocations, recognized activity, `saw_usage`, and priced cost are separate evidence.

Details: [maintainer notes](../../../docs/development/maintainer-notes/vtcode-eval.md) — read before changing a
subsystem.
