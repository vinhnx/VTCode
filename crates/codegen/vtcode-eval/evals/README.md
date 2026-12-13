# VT Code eval suites

Eval suites are JSON files describing autonomous tasks that an agent runs in an isolated git worktree, verified by
environment probes, and scored with pass@k / pass^k metrics. VT Code ships two kinds of suites here:

- **Regression suites** target VT Code's own behavior (e.g. `preview-budget-blocked-replan.json`) and run against the
  vtcode repository.
- **Baseline capability suites** are repository-agnostic (e.g. `smoke-workspace-basics.json`) and run against any
  workspace, which makes results comparable across projects and models.
- **Skill-trigger suites** (`skill-trigger-basics.json`) pin when a skill must load (`expected_tools`), must not
  load on plain tasks (`forbidden_tools` negative control), and must stay within turn/tool budgets. Grow them
  from real mis-triggers found in sessions: add one task per observed miss.

## Running

```sh
# Prerequisites: full-auto enabled ([automation.full_auto]) and workspace trust.
vtcode eval --suite crates/codegen/vtcode-eval/evals/smoke-workspace-basics.json

# Reproducible, publishable result (JSON envelope with metrics + run metadata)
vtcode eval --suite my-suite.json --format json --output report.json
```

`vtcode exec eval` is the long form of the same command. Reports render as markdown by default.

## Suite format

```json
{
  "id": "suite-id",
  "name": "Human suite name",
  "attempts": 3,
  "tasks": [
    {
      "id": "task-id",
      "name": "Human task name",
      "category": "capability",
      "prompt": "Instruction given to the agent.",
      "timeout_secs": 300,
      "verify_commands": ["grep -q expected output.txt"],
      "expected_tools": ["load_skill"],
      "max_turns": 8
    }
  ]
}
```

- `category` is `capability` or `regression`; metrics are aggregated per category as well as overall.
- `verify_commands` run in the worktree after the agent claims success. All commands must succeed for the attempt to
  pass — a pass is never credited from the agent's own claims alone. The CLI rejects tasks with neither a verify
  command nor an expected tool (budgets and forbidden tools are constraints, not evidence), plus empty suites
  and duplicate task ids.
- Optional process/efficiency expectations are graded from the attempt trace and cost (fail-closed without
  evidence): `expected_tools` (must have a successful invocation, e.g. `load_skill` for skill-trigger tasks),
  `forbidden_tools` (must not appear — negative controls), `max_turns`, `max_tool_calls`, `max_tokens`,
  `max_cost_usd`. Tool names must be canonical trace vocabulary (`read_file`, `exec_command`, `load_skill`, …);
  validation rejects padded, wrong-case, or unknown names. Skill-trigger suites need `load_skill` (and
  `search_tools`, the discovery path under the default profile) in `[automation.full_auto].allowed_tools` and
  the named skill (`rust-skills`) available in the workspace. The eval executor pre-approves declared expected
  tools that are allowlisted (some, like `load_skill`, are Prompt-policy by design and a quiet runner cannot
  approve them interactively).

## Baseline results

Measured on `meta` / `muse-ember-1.1` (2026-12-13): `smoke-workspace-basics` 12/12 (pass@3 and pass^3 1.000)
and `skill-trigger-basics` 9/9 after harness fixes (initial run 3/9: skill tools were unregistered on the
bare-runner eval path, then policy-denied, then reasoning-blocked — all fixed). See
[Measured results](../../../../docs/guides/eval.md#measured-results) in the eval guide for per-task numbers,
costs, and caveats.

## Publishing reproducible results

`--format json` emits an envelope that bundles the metrics with everything needed to re-verify the run later:

- harness name and version
- provider and model route used for the run
- suite path and the SHA-256 of the exact suite file

When publishing benchmark numbers ("verified on these models with these scores"), attach the JSON envelope and the suite
file; the digest pins the task definitions to the reported metrics. Per-attempt traces (tool/error counts, latency,
token usage — no transcript content) are written to `.vtcode/eval/traces/` for auditability.
