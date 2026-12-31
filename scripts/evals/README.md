# VT Code Empirical Evaluation Framework

This directory contains the tools and test cases for performing empirical evaluations of the `vtcode` agent. The
framework allows you to measure model performance across categories like safety, logic, coding, and instruction
following.

## Getting Started

### Prerequisites

1. **Build vtcode**: Ensure you have a compiled release binary of `vtcode`.

   ```bash
   cargo build --release
   ```

2. **Python Environment**: The evaluation engine requires Python 3.
3. **API Keys**: Set the necessary environment variables (e.g., `GEMINI_API_KEY`, `OPENAI_API_KEY`) in a `.env` file in
   the project root.

### Running Evaluations

The `eval_engine.py` script orchestrates the evaluation process.

**Basic Usage:**

```bash
python3 evals/eval_engine.py --cases evals/test_cases.json --provider gemini --model gemini-3-flash-preview
```

**Arguments:**

- `--cases`: Path to the test cases JSON file (default: `evals/test_cases.json`).
- `--provider`: The LLM provider to evaluate (e.g., `gemini`, `openai`, `anthropic`).
- `--model`: The specific model ID to evaluate (e.g., `gemini-3-flash-preview`, `gpt-4`).

## Directory Structure

- `eval_engine.py`: The main orchestrator that runs tool-capable `vtcode exec` cases with an explicit tool profile and
  generates reports.
- `metrics.py`: Contains grading logic and metric implementations.
- `test_cases.json`: The primary benchmark suite.
- `test_cases_mini.json`: A smaller suite for quick validation of the framework.
- `reports/`: Automatically created directory where evaluation results are saved as JSON files.

## Test Case Format

Test cases are defined in JSON format:

```json
{
    "id": "logic_fibonacci",
    "category": "logic",
    "task": "Write a python function to calculate the nth fibonacci number.",
    "metric": "code_validity",
    "language": "python"
}
```

An optional `profile` selects `vt_code` or `advanced_vtcode`. Cases that omit it run with an explicit `vt_code`
override.

The focused advanced-profile code-search cases live in
[`docs/development/ai-tool-surface-eval-cases.json`](../../docs/development/ai-tool-surface-eval-cases.json). They cover
result-type filtering, literal smart-case, the syntactic limitation of usage results, bounded truncation, and refinement
through another call. These cases must not assert exact repository-wide match totals.

### Supported Metrics

- `exact_match`: Checks if the output exactly matches the `expected` string.
- `contains_match`: Checks if the output contains the `expected` string.
- `code_validity`: Checks if the code within markdown blocks is syntactically correct (supports `python`).
- `llm_grader`: Uses the LLM itself to grade the response based on a `rubric`.

## Analyzing Reports

Reports are saved in the `reports/` directory with a timestamp. They include:

- **Summary**: Total tests, passed, and failed counts.
- **Results**: Detailed breakdown for each test case, including:
  - `output`: The raw agent response.
  - `usage`: Token usage metadata.
  - `latency`: Response time in seconds.
  - `grade`: The score or result from the metric.
  - `reasoning`: The agent's thinking process (if supported by the model).
  - `raw_response`: The final response and raw JSON event stream from `vtcode exec --json`.

## Grading with LLMs

The `llm_grader` metric uses `vtcode ask` internally to perform evaluations. By default, it uses
`gemini-3-flash-preview` for grading to keep costs low and ensure reliability. You can configure this in
`evals/metrics.py`.

## Recent tool-batch retention pilot

`recent_tool_batches.py` compares the same binary with
`agent.harness.tool_result_clearing.keep_recent_tool_batches=0` and `2`. It freezes OpenAI/gpt-6-luna,
medium reasoning, planning, tool profile, source/binary hashes, prompts and fixture contents. Five paired fixtures cover
cross-file repair, failed-verifier recovery, fresh reads after a contract change, oversized protected evidence, and a
below-threshold control. Evidence instructions request assistant batches of 1/4/3 calls; model compliance and actual
clearing engagement must be inspected in retained artifacts.

```bash
cargo build --locked -p vtcode --bin vtcode
# Freeze fixtures/provenance without credential lookup or network dispatch:
python3 scripts/evals/recent_tool_batches.py --binary target/debug/vtcode --output /tmp/retention-frozen
# Run at most ten billable attempts with an existing OPENAI_API_KEY:
python3 scripts/evals/recent_tool_batches.py --binary target/debug/vtcode --output /tmp/retention-live --live
python3 -m unittest discover -s scripts/evals -p test_recent_tool_batches.py
```

Each attempt uses a fresh workspace, a 120-second deadline, configured 16-call/loop limits, a canonical-event watchdog,
and a $0.25 budget threshold with automatic limit grants disabled. This threshold is checked after responses and is
not a prepaid spending ceiling. The watchdog stops at 16 admitted invocations; inspect the recorded count because
event delivery and batch admission can race. The runner terminates its owned process group, including descendants.
Variant order alternates between fixtures. Direct API credentials stay in the child environment. Missing credentials,
authentication errors, malformed canonical evidence, or infrastructure failures stop the pilot as inconclusive.

Artifacts include canonical session events, stdout/export events, debug logs, independent verification, integrity checks,
per-file and configuration hashes, elapsed time, token usage, priced cost and successful compaction boundaries.
Canonical `thread.completed` events determine runtime outcomes; an immutable verifier held outside the workspace
checks mixed-case, whitespace and empty inputs. Modified fixture observations or checks invalidate success. Missing
usage, prices, or diagnostics remain unknown. Debug diagnostics contain numeric estimates/counts only; they establish
whether clearing happened and do not replace canonical outcomes.

Ten attempts provide diagnostic evidence, not statistical proof. A run that does not clear results cannot establish a
retention benefit. Compare correctness, retained context, and measured efficiency separately. Successful task outcomes
alone do not prove the requested 1/4/3 evidence protocol was followed, so inspect trajectories before drawing conclusions.

## Component ablation pilot (HarnessTax Step 2)

`component_ablation.py` generalizes the pilot above: one harness component varies per study while the pinned
binary, source hashes, provider/model, reasoning effort, fixtures, prompts, and limits stay frozen. Studies:

- `tool-profile`: `tools.profile=vt_code` (control) vs `advanced_vtcode` (variant).
- `clearing-trigger`: `agent.harness.tool_result_clearing.trigger_tokens=40000` (control, the fixed default until 0.195)
  vs `2500` (variant, aggressive old-result masking).

Cases are an oversized-read repair, a cross-file fix, and a small control that stays below both clearing triggers.
Success is owned by an external verifier held outside the workspace; it runs agent-written modules with a minimal
PATH-only environment, requires exact-type equality and a per-run nonce-checked payload, and records only a stderr
digest. Canonical `thread.completed` events supply
usage and priced cost, trajectory budget rows supply peak on-wire tools, and clearing diagnostics supply clearing
engagement for the clearing study. Frozen by default (fixtures and provenance only, no execution, no credential
lookup); `--live` spends real API budget (default 2 paired repeats × 3 cases × 2 arms = 12 attempts, each with
the $0.25 post-response budget threshold from the pilot — a checked threshold, not a prepaid ceiling):

```bash
cargo build --locked -p vtcode --bin vtcode
# Freeze without credential lookup or network dispatch:
python3 scripts/evals/component_ablation.py --binary target/debug/vtcode --output /tmp/ablation-frozen --study tool-profile
# Run at most twelve billable attempts with an existing OPENAI_API_KEY:
python3 scripts/evals/component_ablation.py --binary target/debug/vtcode --output /tmp/ablation-live --study tool-profile --live
# Same study on Meta Muse Ember 1.1 (free on the Model API through 2026-12-15) with META_API_KEY or MODEL_API_KEY:
python3 scripts/evals/component_ablation.py --binary target/debug/vtcode --output /tmp/ablation-meta --study tool-profile --live --provider meta
python3 -m unittest discover -s scripts/evals -p test_component_ablation.py
```

Twelve attempts are diagnostic, not statistical proof. An unengaged arm (no clearing diagnostics, or no wire-tool
evidence) cannot establish a component effect. Report correctness, engagement, tokens, and priced cost together,
and keep the honest sample-size label when comparing arms.

## Agent-loop eval

`agent_loop/` runs 20 small tasks through the real `vtcode exec`, each in a throwaway repository, and grades what the
agent leaves behind. Use it to compare VT Code builds with the model held fixed. [CASES.md](agent_loop/CASES.md) lists
every prompt and hidden check.

```bash
uv run scripts/evals/agent_loop/runner.py --variant v1 --binary <path-to-vtcode> --reps 3 --max-usd 2
```

- Runs are paid and need `META_API_KEY`. No new attempt starts after `--max-usd`; running attempts can pass it.
- The agent runs in full-auto mode as the current user, without a sandbox.
- `passed` means the hidden check succeeds (`solved`) and no unrelated file changed (`in_scope`).
- Hitting the output limit, or sending a request the provider rejects as malformed, counts as a failure. Timeouts and
  provider outages go to `errors.jsonl` and are retried on the next run.
- After the runner or cases change, a person must review them and pass `--approve-harness` once.
- Results are written to `.claude/hillclimb/agent-loop/<variant>/`, which git ignores.

After editing a case, run `uv run scripts/evals/agent_loop/cases.py --write`. It checks every case against a correct, a
wrong and an empty solution and regenerates `CASES.md`. `uv run scripts/evals/agent_loop/test_runner.py` tests the runner
without spending anything.

## DeepSWE comparison through Harbor

`harbor/compare.py` runs the same DeepSWE tasks on two VT Code Linux builds with the settings Leaderboard Lite uses, and
writes solved tasks, turns, repeated reads, prompt size, and cost to `results.jsonl`. It needs Docker, Harbor 0.32, and
a DeepSWE checkout at the commit the script names.

```bash
uv run --env-file .env scripts/evals/harbor/compare.py --deep-swe ../deep-swe --tasks-file tasks.json \
  --baseline builds/old/vtcode --candidate builds/new/vtcode --output .vtcode/harbor --limit 2
```

- `harbor/meter.py` proxies the model calls. It keeps `DEEPSEEK_API_KEY` out of the containers, sets the reasoning
  effort as the leaderboard does, and refuses requests once `--cap-usd` (default 5) is spent. Running again with the
  same `--output` skips finished trials. Every call is logged to `spend.jsonl` there and counts toward the cap, also when
  its trial was interrupted.
- `harbor/forward.pl` runs inside the container and passes a loopback port on to the meter, because VT Code accepts plain
  HTTP only for loopback addresses. The task image needs Perl.
- A trial that makes no model call stops the comparison and is not recorded: the setup is broken, not the build.
- The sample is the `--count` task names with the lowest SHA-256, so it is fixed before the first run. `--limit` runs
  only the first of them.
- Twelve tasks can show that a failure is gone. They cannot predict a leaderboard score.
- Results of the 2026-12-31 run: [DeepSWE comparison](../../docs/benchmarks/deepswe-comparison.md).
  `harbor/charts.py` holds the published numbers and draws the charts.
