# DeepSWE Comparison: 0.195.3 and the Headless-Limits Branch

On 12 [DeepSWE](https://github.com/datacurve-ai/deep-swe) tasks run on 2026-12-30 and 2026-12-31, the branch that
loosens VT Code's headless limits solved 11 and VT Code 0.195.3 solved 10. The branch cost 46% less and sent 66% fewer
uncached input tokens. A difference of one task, with one run each, is too small to show that the branch solves more.

![The same 12 DeepSWE tasks: 0.191.1 solved 0, 0.195.3 solved 10, the branch, labeled "Unreleased build", solved 11](assets/deepswe-comparison.svg)

The chart also shows 0.191.1, which [Leaderboard Lite](#leaderboard-lite) ran on its own machines.

| | 0.195.3 | Branch |
| --- | --- | --- |
| Tasks solved | 10 of 12 | 11 of 12 |
| Cost at normal prices | $2.12 | $1.14 |
| Uncached input tokens | 10.83 million | 3.63 million |
| Model turns | 845 | 629 |
| Read commands | 1,129 | 503 |

"Solved" means that DeepSWE's hidden tests passed on the committed patch. It does not depend on what VT Code reported.

## Limits of this comparison

- **Small sample.** 12 tasks, one run per task and build. Another run could change which tasks are solved.
- **One model.** DeepSeek-V4.1-Flash at low reasoning effort, through DeepSeek's API. No other model was tested.
- **Not a leaderboard score.** The tasks ran on one Mac in Docker, not on a leaderboard's machines.
- **Not the current code.** The branch builds do not contain the fixes made after the run; see
  [Fixed after the run](#fixed-after-the-run). No task was run again with them.
- **Two branch builds.** The first two tasks, numba and FastAPI, used a build without the fix that shows the model why
  its final check failed. The other ten used a build with it.
- **Many changes at once.** The builds differ by a whole branch, so no gain can be tied to one change.

## Results by task

Cost uses normal prices. "Reported" is the outcome that VT Code gave for its own run.

| Task | 0.195.3 | Reported | Turns | Cost | Branch | Reported | Turns | Cost |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `numba-stencil-boundary-modes` | solved | failed | 80 | $0.212 | solved | success | 57 | $0.086 |
| `fastapi-implicit-head-options` | solved | success | 49 | $0.130 | solved | success | 62 | $0.099 |
| `psd-tools-blend-range-api` | solved | success | 35 | $0.073 | solved | success | 54 | $0.071 |
| `vitest-duration-sharding` | solved | loop detected | 89 | $0.265 | solved | success | 69 | $0.108 |
| `eicrud-keyset-pagination-cursor` | solved | success | 98 | $0.250 | solved | success | 56 | $0.093 |
| `task-task-graph-export` | solved | success | 95 | $0.217 | solved | error | 42 | $0.098 |
| `wasmi-trap-coredumps` | **not solved** | turn limit | 100 | $0.298 | solved | success | 68 | $0.219 |
| `mobly-grouped-test-barriers` | solved | success | 57 | $0.160 | solved | success | 24 | $0.046 |
| `mnamer-daemon-watch-lifecycle` | solved | success | 39 | $0.085 | solved | success | 29 | $0.069 |
| `cliffy-config-file-parsing` | **not solved** | turn limit | 100 | $0.232 | solved | failed | 83 | $0.133 |
| `igel-persist-feature-schema` | solved | success | 68 | $0.156 | **not solved** | success | 57 | $0.074 |
| `ytt-jsonpath-query-api` | solved | success | 35 | $0.046 | solved | success | 28 | $0.040 |

### Tasks that only one build solved

- **wasmi and cliffy, branch only.** 0.195.3 reached its 100-turn limit on both and left no patch. The branch needed 68
  and 83 turns, below the old limit, so the higher limit alone does not explain the difference.
- **igel, 0.195.3 only.** The branch passed 6 of 24 target tests and still reported success. Its final check ran the
  whole test suite from the repository root, where two tests fail even on the untouched project. VT Code told the model
  to fix the failure, and the model redirected the results folder, which broke 18 hidden tests. With only that redirect
  removed, the same patch passes all 24.

### Reported outcomes that did not match the score

- vitest, 0.195.3: the loop guard stopped the run after the model had committed its work.
- task-graph-export, branch: the evaluator's reply was cut off twice, which ended the run with an error.
- cliffy, branch: the project's own `deno test` failed.
- numba: its full test suite needs more than Docker's 8 GB and ran out of memory with both builds. Do not compare the
  duration or the reported outcome of this task.

### Side effects

- The branch keeps more of the conversation. Its largest prompt was 367,816 tokens, on wasmi; the largest from 0.195.3
  was 89,275. It still cost less, because most of a repeated prompt is billed at the cache price.
- Some patches also changed test configuration that the task did not ask for, such as `conftest.py` or `pytest.ini`:
  numba and mnamer with both builds, and FastAPI with the branch.

## What the branch changes

- The default headless turn limit is 500 instead of 100.
- Old tool results are cleared at a share of the model's context window, not at a fixed 40,000 tokens.
- A repeated read gets an answer that says so. Before, it ended the run.
- A spent read budget pauses reading until the next edit. Before, it also blocked edits and commands.
- A model request that fails for a temporary reason is sent again. Before, the whole task started over.
- A tool call that was cut off in the middle of a value is not run.

## Fixed after the run

These fixes came out of the comparison and are not in the builds that were measured:

- When the evaluator's reply is cut off or unreadable, the run ends as not approved. Before, it ended with an error.
- When the final check fails, VT Code runs it again on the code from before the task and tells the model which failures
  are old. The check still has to pass. See
  [Failures from before the task](../development/completion-verification.md#failures-from-before-the-task).

## Method

- **Sample.** The 12 task names with the lowest SHA-256 among 29 candidates, fixed before the first run. The candidates
  are Leaderboard Lite's 50 DeepSWE tasks without the 21 whose names are longer than 32 characters; a script that matched
  shortened names missed those by mistake. Results played no part in the choice. The DeepSWE commit is
  `0b9fabbb63b9104d678fe965e1632f2dd9eaa2ea`.
- **Setup.** Harbor 0.32 in Docker, with the VT Code settings that
  [Leaderboard Lite](https://harness-hub-harness-leaderboard.hf.space/lite) uses. Only the endpoint and the model name
  differ.
- **Cost.** Each response's token counts at DeepSeek's normal prices per million tokens: $0.15 for uncached input, $0.003
  for cached input and $0.60 for output. Some runs fell in hours when DeepSeek charges double, so $3.54 was paid in
  total.
- **Trials not counted.** Docker shut down during one cliffy trial with 0.195.3. That trial was run again from scratch,
  and its $0.04 is part of the total paid. A first numba trial stopped on a configuration error before any model call.
- **Binaries.** SHA-256 of 0.195.3: `ab8d44c30a7af5958c460a9976ec9948c9d5295bdd3dacf72cc8c9e9fd65cf4c`. Of the branch
  build used for the last ten tasks: `b62ef9ddfd72f902aa4c14e063683988410129d821e0e521dcce567e40fd6909`.

To run it yourself, see
[DeepSWE comparison through Harbor](../../scripts/evals/README.md#deepswe-comparison-through-harbor).

## Leaderboard Lite

On 2026-12-31, [Leaderboard Lite](https://harness-hub-harness-leaderboard.hf.space/lite) listed VT Code 0.191.1 with 2 of
50 DeepSWE tasks solved on this model and effort. None of those two is among the 12 tasks above. According to the board's
public trial files, 8 of the 12 runs reached the 100-turn limit and 4 were stopped by the loop guard, all without a patch.

![Leaderboard Lite pass rates of VT Code 0.191.1 on Terminal-Bench 2.1 and DeepSWE v1.1 with three models](assets/leaderboard-lite.svg)

| Model | Terminal-Bench 2.1 | DeepSWE v1.1 | Cost per task |
| --- | --- | --- | --- |
| GLM-5.3-Flash (low) | 50/87 | 3/50 | $0.100 |
| DeepSeek-V4.1-Flash (low) | 60/87 | 2/50 | $0.120 |
| Inkling 2 Mini (max) | 40/87 | 0/50 | $0.141 |

VT Code 0.191.1 ranked last of 16 harnesses. No newer build has been run on Terminal-Bench.

Most of the distance from 0 to 10 of 12 was therefore there before this branch. Two fixes released before 0.195.3 fit
those failures: successful edits no longer count toward the loop guard's limit of six edits (since 0.194.1), and a reply
that keeps streaming is no longer cut off after 180 seconds (since 0.195.1). This is not proof: 0.191.1 was not run here,
and the board uses other machines.
