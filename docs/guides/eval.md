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
| `smoke-workspace-basics` (post-fix rerun) | 1.000 | 1.000 | 12/12 | $0.0755 |
| `skill-trigger-basics` | 0.333 | 0.333 | 3/9 | $0.0570 |

Smoke per task: `create-exact-file` 3/3, `nested-structure` 2/3 (one attempt hit the 300s task timeout, in both
the initial run and the rerun), `exact-json-file` 3/3, `git-commit` 3/3. Mean effort was about 71.6k tokens and
6.2 turns per attempt. One earlier caveat is now fixed: the first smoke run scored `git-commit` 0/3 with a
probe that could never pass (`git log --exit-code` exits 1 even on a match under `--oneline`); traces showed the
agent committing correctly each time. The probe now uses `git rev-parse --verify -q HEAD^{/pattern}`, pinned by
`git_message_search_probe_exits_zero_iff_commit_exists`.

Skill suite per task (initial run): `plain-task-no-skill` (negative control) 3/3; `explicit-skill-load` and
`skill-load-within-budget` 0/3 on process grading only — outcome files were correct (probes passed) but no
attempt successfully called `load_skill`. Deep dive found three stacked harness bugs, none of them model
capability: (1) bare `AgentRunner` construction (the eval path) never registered the skill tools — only unified
runloop hydration did, so direct runners got the skills catalog with no `load_skill` to call; registration now
happens in the core constructor, with hydration replacing it via duplicate-replaces semantics. (2) `load_skill`
is deliberately Prompt-policy and scored out of auto-approval (skill activation can register executable tools),
which a quiet runner always denies; the eval executor now pre-approves declared expected tools that are also in
the full-auto allowlist. (3) a configured `persistent` reasoning effort failed strict resolution on non-simple
turns after skill activation; session-configured effort now resolves leniently (omit unsupported) at turn
derivation. The eval executor also stopped retrying whole tasks inside an attempt (retries had been doubling
the timeout budget; attempts are already independent samples).

Post-fix reruns (same model/config, allowlist extended with `search_tools` and the skill tools): skill suite
**9/9** (pass@3 and pass^3 1.000, $0.0725), `nested-structure` alone **3/3 at the original 300s timeout**
(130.7s total for three attempts; per-turn latency of 25–40s at ~80k context plus verification-heavy attempts
explains the earlier timeouts), and finally the full smoke suite **12/12** (pass@3, pass^3, and pass-all-k all
1.000, $0.0755, no unpriced runs). Two further attempt-timeout causes surfaced from captured partial traces
(timed-out attempts now persist their sink-captured trace): varied compound re-verifications evaded the
identical-call loop detector (now canonicalized per target), and repository auto-verification ran inside
attempt worktrees — a detected whole-workspace `cargo check --locked` consumed 123s of a 300s budget after the
model had already finished, its outcome tracking build-cache warmth rather than model behavior. The eval
executor now waives completion verification (`disable_completion_verification`, plus `auto_execute = false`),
grading outcomes purely via probes and process expectations. The initial-run zeros above are retained as the
before picture.

### Agent-loop comparison

Run on 2026-12-26 with `meta` / `muse-ember-1.1` at `max` effort. The [agent-loop eval](../../scripts/evals/README.md#agent-loop-eval)
gives `vtcode exec` 20 small tasks in throwaway repositories, three attempts each, and grades the result with hidden
checks. Every build starts from commit `81a5027c7d83`; only VT Code changed between them.

| Build | Passed | Passed and reported `success` | Wrong `success` | Mean time | Mean tool calls | Cost |
| ----- | ------ | ----------------------------- | --------------- | --------- | --------------- | ---- |
| Baseline | 28/60 | 5/60 | 0 | 49 s | 8.2 | $0.60 (+1 unpriced) |
| v1 | 33/60 | 3/60 | 3 | 74 s | 13.4 | $1.04 |
| v2 | 57/60 | 4/60 | 0 | 83 s | 15.5 | $1.20 |
| v9 | 57/60 | 55/60 | 2 | 81 s | 14.7 | $1.29 |
| v10 | 59/60 | 57/60 | 0 | 80 s | 14.8 | $1.27 |

"Passed" means the hidden check succeeds and no unrelated file changed. "Wrong `success`" counts runs that reported
`success` but failed the check. v3 to v8 ran only on selected cases, so they have no comparable total.

What changed:

- **v1:** headless turns that reason no longer send a 2,000-token output limit.
- **v2:** progress and compaction summaries stay in `.vtcode/` instead of adding files to the project.
- **v3 to v9:** finished work is recognized: more commands count as checks, the evaluator sees the agent's own checks,
  loop limits ignore real progress, and a run ends on its final answer.
- **v10:** the planner no longer guesses what a file is for from its name, and command output is not reused after files
  may have changed.

The three v10 attempts that did not both pass and report `success`:

- `canonical-skills`: failed. Policy refused `mkdir`, `cp`, and `ln`, and the agent reached the 30-turn limit.
- `resume-plan`: passed the check, but reached the turn limit before finishing.
- `lost-approval`: passed the check, but VT Code did not accept `python3 test_overlays.py` as verification.

Caveats:

- The fixes were developed against these same 20 tasks. The totals show improvement on them, not general coding ability,
  and there is no held-out set.
- Three attempts per task on one model is a small sample. The difference between v9 and v10 is within noise.
- Runs after the fixes cost about twice as much and take longer, because the agent now finishes the work.
- The `table-alignment` check first rejected correct answers that used the other Unicode form of a name. It was corrected
  during this work and all builds were regraded with it, which changed one v2 and two v9 attempts from fail to pass.

## Related

- [docs/development/preview-budget-blocked-replan.md](../development/preview-budget-blocked-replan.md) — an example of a
  suite-derived regression doc.
- `vtcode benchmark` — the separate SWE-bench-style runner for single tasks with JSON reports.
