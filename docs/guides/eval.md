# Eval framework guide

VT Code ships a first-class evaluation framework ([`vtcode-eval`](../../crates/codegen/vtcode-eval)) that measures how
reliably an agent completes tasks: each task runs autonomously in an isolated git worktree, the claimed outcome is
verified with environment probes (the agent's own report never counts as success), and results aggregate into pass@k /
pass^k metrics split by capability and regression categories.

This is the "verifiable harness" wedge: because suites are plain JSON and reports carry run metadata, VT Code can
publish reproducible benchmark numbers for any model route — including local models — something closed competitors
structurally cannot match.

## One-command usage

```sh
# Prerequisites: [automation.full_auto] enabled and workspace trust granted.
vtcode eval --suite my-suite.json                     # markdown report to stdout
vtcode eval --suite my-suite.json --format json --output report.json
vtcode exec eval --suite my-suite.json                # long form, identical behavior
```

## What `--format json` emits

A reproducible-run envelope (`schema_version` 1):

| Field                         | Purpose                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| ----------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `harness` / `harness_version` | Which VT Code produced the numbers.                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `provider` / `model`          | The model route under test.                                                                                                                                                                                                                                                                                                                                                                                                                                |
| `suite_path` / `suite_sha256` | Pins the exact task definitions to the metrics.                                                                                                                                                                                                                                                                                                                                                                                                            |
| `report`                      | Per-task and aggregate pass@k / pass^k, cost, duration, trace summaries. Cost-efficiency fields (`cost_per_solve`, `mean_cost_per_attempt`, `mean_tokens_per_attempt`, `mean_turns_per_attempt`) appear once attempts are priced; they are `null` when any attempt has unknown pricing (unknown cost is not free) or nothing passed. The markdown report adds an `Efficiency: cost/solve $X · $Y per attempt · Z tokens · W turns` line on the same terms. |

Publishing "verified on these models with these scores" means attaching this envelope plus the suite file; the SHA-256
digest ties the numbers to the tasks. Per-attempt traces (turn/tool/error counts, latency, token usage — no transcript
content) land in `.vtcode/eval/traces/` for auditing.

## Authoring suites

Suites are JSON: tasks with a `prompt`, `category` (`capability` / `regression`), optional `timeout_secs`, and
`verify_commands`. Each verify command runs as **raw argv in the worktree** (no shell): write them as space-separated
tokens without quotes, pipes, or `&&`; every command must exit zero for the attempt to pass.

Two suite families live in `crates/codegen/vtcode-eval/evals/` (see its README):

- regression suites that pin VT Code's own documented behaviors, and
- `smoke-workspace-basics.json`, a repository-agnostic capability baseline.

For repo-specific credibility, author a suite against your own repository's hot paths and run it per model — the
harness, not the model vendor, owns the numbers.

### Process and efficiency expectations

Outcome probes alone cannot tell *how* an attempt passed. Tasks may also declare expectations graded
deterministically from the recorded trace and cost:

- `expected_tools` — tools that must have a successful invocation in the trace (tool-selection and
  skill-trigger checks, e.g. `load_skill`).
- `forbidden_tools` — tools that must not appear (negative controls: a plain task that loads a skill fails).
- `max_turns`, `max_tool_calls`, `max_tokens`, `max_cost_usd` — budgets that catch thrashing and runaway spend.

Grading fails closed per quantity, because missing evidence is not evidence of compliance — the same rule as
`cost_per_solve`. An expected tool needs a successful invocation on record (a failed call does not count);
turn, tool-call, and forbidden-tool checks need recognized trace activity; token budgets need a usage record;
cost budgets need a priced cost. A claimed pass that violates an expectation is downgraded to fail, and the
reasons appear in the report (`failure_reasons` in JSON, `Failure <task>:` lines in markdown). Tool names use
the canonical trace vocabulary; suite validation rejects names outside it (padded, wrong-case, or unknown
names could never match as intended). The shipped `skill-trigger-basics.json` suite pins explicit load, a
no-skill negative control, and a budgeted load; grow it from real mis-triggers observed in sessions.

Suite validation rejects empty suites, duplicate task ids, blank names or prompts, zero timeouts or count
budgets, and expected/forbidden conflicts. The `vtcode eval` CLI additionally requires every task to carry
positive evidence — a verify command or an expected tool — because budgets and forbidden tools are only
constraints: an agent that did nothing would satisfy them. The agent's own report must never be the only thing
that can pass a task.

## Measured results

First live runs on 2026-12-13 with `meta` / `muse-ember-1.1` (VT Code 0.190.0, debug build, repo full-auto
config). Reproduce with the commands above and `--format json` to get the envelope these numbers came from.

| Suite | pass@3 | pass^3 | Passed | Known cost |
| ----- | ------ | ------ | ------ | ---------- |
| `smoke-workspace-basics` | 1.000 | 0.824 | 11/12 | $0.0579 (+1 unpriced) |
| `skill-trigger-basics` | 0.333 | 0.333 | 3/9 | $0.0570 |

Smoke per task: `create-exact-file` 3/3, `nested-structure` 2/3 (one attempt hit the 300s task timeout, in both
the initial run and the rerun), `exact-json-file` 3/3, `git-commit` 3/3. Mean effort was about 71.6k tokens and
6.2 turns per attempt. One earlier caveat is now fixed: the first smoke run scored `git-commit` 0/3 with a
probe that could never pass (`git log --exit-code` exits 1 even on a match under `--oneline`); traces showed the
agent committing correctly each time. The probe now uses `git rev-parse --verify -q HEAD^{/pattern}`, pinned by
`git_message_search_probe_exits_zero_iff_commit_exists`.

Skill suite per task: `plain-task-no-skill` (negative control) 3/3; `explicit-skill-load` and
`skill-load-within-budget` 0/3 on process grading only — outcome files were correct (probes passed) but no
attempt called `load_skill`. Traces show the model reading `.agents/skills/rust-skills/SKILL.md` via
`exec_command` instead. The run attempted to allow `load_skill` through a `-c automation.full_auto.allowed_tools`
override; whether the tool was actually wire-exposed is unverified, because traces do not serialize tool
schemas. Treat the explicit-load zeros as "not observed under this configuration", not as a model capability
verdict, until exposure is confirmed.

## Related

- [docs/development/preview-budget-blocked-replan.md](../development/preview-budget-blocked-replan.md) — an example of a
  suite-derived regression doc.
- `vtcode benchmark` — the separate SWE-bench-style runner for single tasks with JSON reports.
