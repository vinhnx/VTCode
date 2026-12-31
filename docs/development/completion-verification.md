# Fresh verification before successful completion

Interactive and headless runs require fresh verification after successful code
mutations. Verification gates successful completion only: edits, repairs, and
inspections remain available under ordinary permissions. Edit counts and inspection
thresholds never schedule checks or suppress ordinary repetition guards.
Prose-only and dedicated planning writes, rejected edits, and known no-op diffs
retain their exemptions.
Exemptions check requested paths and the effective targets reported by file
operations, so prose/planning symlinks to code still require verification.
Planning exemptions require every target to be a planning artifact. Build and dependency inputs
such as `CMakeLists.txt` and `requirements.txt` require verification.

Shell accounting exempts an inspection only after a complete syntax-aware proof
that every command, including nested substitutions, is nonmutating. Unknown or
malformed syntax, dynamic executables/options, mutating options, and file writes
retain debt. Descriptor plumbing and literal quoted operator text do not create
debt. Literal `*`/`?` path globs such as `docs/development/*.md` also preserve evidence
when used as operands of the supported read commands (`rg`, `grep`, `egrep`,
`fgrep`, `ls`, `cat`, `head`, `tail`, `wc`). Their literal directory prefix
prevents expansion into options. Character classes, bare globs, variable-based paths,
substitutions, dynamic executable names, mutating options, and output-file redirects retain
debt. This accounting exemption grants no planning or execution permission.
Concrete changed-file evidence always creates shell mutation debt. This
proof affects freshness only; admission and permissions
remain unchanged.

When the static proof fails (`git commit`, `osascript`, a screenshot written to
`/tmp`, an arbitrary script), the registry fingerprints the visible workspace
(`tools/registry/workspace_fingerprint.rs`: every non-ignored file's relative
path, size, and mtime, skipping `.git/`, `target/`, `.vtcode/`, other
default-excluded directories, and Python tool caches such as `__pycache__/`)
before and after the call. A terminal result creates no debt when the
fingerprint is unchanged or only documents changed. Any other change, an
unavailable or oversized (>50k files) fingerprint, or a still-running session
keeps the conservative debt. An unchanged workspace never turns an undeclared command into a verifier.

Documents are the same paths that file edits exempt. A new symlink counts as one
only when everything it reaches is a document inside the workspace, ignored files
included. A link to code, to an empty folder, or out of the workspace keeps the debt.

A file that the run adds with `apply_patch` and later deletes the same way leaves no
debt (`tools/registry/completion_verification/scratch.rs`). Any other code change in
between keeps it. Checks that passed before the file was added count again. Deleting a
file that was part of the checked code still cancels the result, and a declared
tracker check stays due.

One kind of undeclared command can verify: the project's own check script
(`tools/registry/completion_verification/project_script.rs`). The file must be
inside the workspace after resolving symlinks, its name must be `check` or
`verify`, alone or followed by `_` or `-`, and it must run alone, without
arguments. `test` names count too, except for Python, where running a
pytest-style file directly exits 0 without running a test. The name only lets the exit status
count. Shell classification, planning rules, and permissions treat the call as
an arbitrary command, and a script that changes the workspace leaves
verification pending. A script still running when its command returns also leaves
it pending. The name does not show that the script checks anything useful, so
the evaluator still judges the evidence.

Verification evidence belongs to runtime state in the existing tool registry,
separate from source inspection. Each verifier has a launch identity, mutation
generation, session identity while running, and observed terminal verdict. A
check launched before a later edit cannot verify that edit. Active mutating
sessions must settle before completion; their settlement invalidates checks run
while they were active. Internal turns and prompt compaction retain runtime
verdicts. Restored history can establish debt, but never restores live ownership
of archived process handles or credits historical passing output as a new verdict.
The newest evidence covering each required checker and its running session identities
are protected from optional-check eviction. Superseded chain variants become optional;
the registry retains up to 32 optional checker entries in addition to pinned entries,
and reapplies that bound when sessions settle or requirements are released.
A newer attempt for the same command supersedes older evidence;
retention never makes a check fresh after another code edit.

Qualifying model-run checks can satisfy completion. Adopted tracker verification
commands remain mandatory; a different passing checker cannot replace them.
Recognized planning and security preflight denials are non-retryable and retain
policy guidance, including at the denial circuit limit. They do not consume the
argument-correction allowance or authorize schema repair. A permitted alternative
remains subject to normal admission checks.
Approved-plan handoff creates its tracker through registry execution so required
checks are adopted before implementation begins. Markdown code spans remain in
the displayed plan while executable verifier identities omit the surrounding backticks.
Requirements and observed checks match using the execution kernel's pipeline
normalization, while dispatch retains the original required command for policy
checks. Eligible declared custom checks count as verification rather than
invalidating their own verdict as mutations; command admission remains unchanged.
Interactive and headless completion share this classification, including yielded
custom checks. Mutating scripts belong in implementation steps; `verify:` entries
must be executable assertions, separate from repairs.
Recovery directives and blocked handoffs select the next missing tracker command
before a configured or detected project verifier. Partial success names the next
required check, so a passing generic build does not cause repeated recovery when
a different command remains unsatisfied. Required commands may run standalone or
as unchanged segments of a statically proven pure `&&` chain. A terminal exit zero
credits those segments; changed arguments, directory changes, dynamic syntax,
mutating tails, pipelines, negation, subshells, `;`, and `||` do not gain segment credit. Nonzero or
running chains remain unverified. Preserve verification metadata when updating task status.
Recognized logging-only runner options (`bun x --silent`, `npx --loglevel=<level>`)
change logging only: a Markdown lint check remains verification, while `--fix`
still counts as a mutation.
The repository's `python3 scripts/check_docs_links.py` is also a verifier, so a
successful link check does not create new mutation debt of its own.
Native terminal adapters may supply empty argv and environment containers.
Nonempty launch context still cannot receive command-only verification credit.
Otherwise the harness uses the existing configured verifier override and project
detection. Disabling tracker continuation does not disable changed-code
verification. An empty verification list never proves changed code verified.

Generated `verify:` commands must exit zero on success. A `grep`/`rg` absence
check returning exit one is useful inspection evidence but cannot satisfy a
mandatory completion requirement; invalid grep options returning exit two also
remain failures. Choose a verifier with a zero-on-success contract when writing
a plan. Test absence assertions with both present and absent fixtures; a reversed
predicate can otherwise make the desired state fail its own required check.
Existing tracker requirements are never repaired or replaced automatically.
When a model-generated assertion contradicts the original request or observed
artifact format (for example, a raw-text regex ignores HTML count-marker comments),
inspect the mismatch before changing implementation. Explicitly correct the
tracker's `verify` metadata while preserving status, outcome, files, and the original
user criteria. A corrected assertion must execute and pass; metadata changes alone
never establish evidence.
An indexed tracker update that omits `status` keeps the current one, provided it
changes `files`, `outcome`, `verify`, or notes.
Required inspections and custom checks bypass both result-cache boundaries,
including entries cached before tracker adoption, so actual execution supplies
the verdict. Passing current-generation checks remain reusable as verification
evidence without executing them again merely for a completion summary.

At the identical-call repeat limit, the registry admits one fresh execution of
an exact missing required command per mutation generation when no current-
generation attempt, terminal verdict, or owned checker session already exists.
The retry still passes through the ordinary approval, safety, sandbox, timeout,
and output controls, and the allowance is consumed only when execution is
admitted. Further identical calls remain subject to the usual loop guard. A
failed, denied, cancelled, lost, or yielded result does not satisfy the check;
resume an owned yielded session through its existing session controls. A new
mutation generation permits one fresh attempt for the still-missing command.

A yielded command has no verdict. Interactive and headless verification resume an
owned session covering the requested check in the current mutation generation before
starting another command, including a check inside a qualifying `&&` chain.
It follows that session through existing wait facilities, under the command
execution ceiling,
and checks cancellation between waits. Required commands run sequentially and
stop at the first unsuccessful result. Only observed terminal exit zero can
produce passing evidence. Nonzero exit is a failed check; denial, lost results,
timeout, and cancellation remain unverified. Unavailable sessions are cleaned up
through existing termination/release facilities. Output retained for verification
is bounded. Partial success names the next missing requirement without announcing
a cleared gate or replenishing reminder/cross-turn recovery budgets. Unchanged
tracker updates, repeated summaries, and replay do not restore those budgets.
Exhaustion produces a blocked handoff with the failing command, observed terminal
exit status, and bounded failure tail even below the consecutive-failure limit.
When the failure output shows a missing executable (toolchain not on `PATH`)
rather than a failing assertion, both the in-turn coaching and the handoff say
so explicitly — re-running the same command cannot fix the environment — and
point at installing the toolchain or correcting the tracker's `verify` metadata.

`python -m unittest`, `python -m py_compile`, and `python -m compileall` count as
verifiers, like `pytest`. When a headless run has no required, configured, or
detected verifier to execute, it asks the model to run one, at most twice per
task, before it ends unverified.

The headless planner has no tools, so its prompt lists the project's files and the
checks its manifests imply. It plans a check only when those files support one;
otherwise the agent picks the check, and completion still needs one to pass.

The planner sees file names, not contents, so it must not guess what a file is for. It names a file to delete or change
only when the request names it or evaluator feedback shows the need. Otherwise it states the outcome and the builder
finds the place in the code.

The headless evaluator receives the harness's own final checks, the agent's
checks that finished after its last code change (with exit codes, failures
included), and the files changed through file tools. Checks that predate the last
change are left out, and edits made only by shell commands are not listed.
Because the harness requires a check, the evaluator is told that a test or check
file added to verify the change is in scope, even when the contract names only
other files, unless the user's request rules it out.

An evaluator reply that is cut off on both attempts is not a verdict. It never approves the run, and it does not start a
revision round, because it holds no feedback to act on. The run ends as `failed`, with the verification results in
`current_evaluation.md` in place of any earlier verdict. A complete reply that breaks the reply format ends the run in
the same way. A request that fails is different: it says nothing about the changes, and the run ends with an error.

The skeptic panel approves only when every panelist returns a usable verdict. If one is cut off or malformed, a
rejection from another panelist still counts and starts a revision round. Without a rejection, the run ends as `failed`,
and the reason names each model that gave no verdict and why.

## Failures from before the task

A final check can fail on tests that never passed in this project, for example because they expect another folder. When
a headless run's final check fails, VT Code runs the same command once more in a temporary copy of the commit the task
started from (`runner/verification/baseline.rs`, copied by `git/commit_files.rs`). A failure is old only if the same
test fails there with the same error. The model is then told which failures are old and which are new. It must fix the
new ones, must not change product code for the old ones, and can correct the tracker's `verify` command.

This changes what the model is told, never what counts as a pass. Completion still needs a check that exits zero after
the last code change, and a command that runs in the copy cannot earn that credit. The old failures and the failed
command are added to the run's warnings, which the evaluator reads, so a check that was narrowed too far is visible.

VT Code makes no claim, and the model gets the usual "fix the failure" message, when any of these is true:

- The workspace had uncommitted or untracked files when the task started, or it is not a Git repository.
- The output is not a complete pytest report with exit code 1. Other test runners are not compared.
- The old run loaded a module from the real workspace, as an editable install does, or it ran in parallel with
  pytest-xdist. A probe in the copy's `conftest.py` checks this. It does not see modules that a test loads in a
  subprocess.
- The final check fails again after the one recovery turn. The run then ends as failed.

If no verifier is available or recovery budgets are exhausted, changes remain in
place and the run returns the existing blocked/failure outcome with unverified
status. Report the command, observed evidence, and blocker. A passing build
establishes a build result; behavioral correctness still needs an appropriate
regression or exercised user flow. Automatic coverage selection, browser checks,
and fingerprints for external workspace changes are outside this policy.

Source-repair flags such as `cargo clippy --fix`, `ruff check --fix`, `--fix-only`, and suppression-writing options
create mutation debt. Run a separate checker after repairs; a declared tracker requirement cannot turn a repair into
verification. Ruff invocations carrying explicit repair flags remain conservative even when combined with `--diff`.
Requirements are preserved for explicit correction rather than silently rewritten.

## Implementation boundaries

The registry owns freshness and required-check evidence.
`core/agent/runner/verification.rs` owns headless command execution, bounded
waiting, cancellation, and cleanup; its private tests exercise the runner method.
The interactive session's `session_loop_runner/verification_recovery.rs` owns
cross-turn recovery selection and queue admission. The session loop retains
rendering and Exit/continue control flow.
Request projection regressions live in `llm_request/request_builder/tests.rs`;
its private `history_projection.rs` retires expired turn restrictions and older
execution handoffs, and compresses identical older tracker observations. Current
restrictions, user messages, distinct tracker states, and tool-call/result IDs are
preserved. This projection never rewrites durable history.
Verification, checker-session, and recovery suites live under
`tool_outcomes/helpers/tests/`, sharing private parent fixtures.

At attempted completion, the harness withholds the draft from rendering and canonical
assistant events, runs only missing checks, and resumes owned running checks.
Successful checks publish the retained answer once through the normal final-response
handler, with an attributed harness result listing commands and terminal statuses.
No additional model request rewrites a verified draft. The registry owns both
streaming suppression and completion admission, including native Copilot outcomes.
Failure, cancellation, a changed mutation generation, or new steering discards the
draft while retaining check evidence and existing recovery limits.

The retained-draft loop uses the existing long-running command ceiling across
successive waits for each verifier, with short polls to observe steering promptly.
Reaching that ceiling withholds the draft and terminates/releases only its owned
verifier session; cleanup errors remain in the handoff. It does not count as an
observed nonzero checker exit. Pause remains interruptible by local cancellation
and exit through the shared stop-aware await helper. A wait permits another wait
only after a fresh yielded result identifies the same owned session; denied,
unavailable, or replayed results end the attempt instead of repeating admission.
Explicit session waits bypass read-result replay, while ordinary inspection
caches and all execution/permission gates remain in force.

The harness announces each checker once rather than repeating the announcement
on every wait. Its short internal waits still observe cancellation and steering;
they do not request additional model responses. Request-only history projection
keeps the launch and latest result of a contiguous harness-owned session, folding
intermediate wait output into a UTF-8-safe tail of at most 16 KiB. Drained chunks
are concatenated without separators; wait boundaries are not line breaks. The
projection preserves terminal status and complete remaining call/result pairs. User input, other
tools, new launches, different sessions, diagnostics, truncation, spool references,
and unknown result fields stop folding. Canonical events and archived history
remain intact; this projection cannot establish verification credit or change
admission, checker freshness, or recovery budgets.

Literal inline grep-family `--include=`, `--exclude=`, and `--exclude-dir=` filters
preserve inspection evidence. Their AST arguments must remain literal; dynamic
arguments, writes, unknown executables, and concrete changed-file evidence remain
conservative. This accounting exception does not grant execution permission.

The supplied WebMCP trace (`session-vtcode-20261020T051624Z_637421-02697`) showed
an answer at 05:20:22, a harness check, and another answer at 05:20:36. Its
`grep --include=*.rs` inspection now has a generation-preservation regression;
streamed and non-streamed completion tests assert one provider request and one
rendered and canonical final answer across multiple mandatory checks.

When the headless runner asks the model to run a check, the request also says to keep
any test the model adds. Deleting that test is a code change, so it cancels the passing
result.

A failed or unavailable result ends that completion attempt.
The interactive session may queue one corrective pass per genuine user request;
the headless runner likewise permits at most one corrective pass. A second
unsuccessful attempt returns an unverified handoff with the command, status,
bounded evidence, and blocker. Internal continuations, partial passes, tracker
progress, and completed internal turns do not restore this allowance. Existing
recovery settings may disable or tighten it; larger legacy values remain parseable
but cannot expand it. Cancellation, permissions, failure limits, and execution
budgets remain authoritative. Repeated unchanged tracker polls get one tool-enabled
correction; continued polling ends blocked under the ordinary repetition guard.

Recovery attempts count only after the follow-up queue accepts them. A full
queue publishes no directive and preserves prior attempts and failure evidence;
it cannot reset the episode or refill recovery budgets. The accepted directive
is appended after queue admission, preserving existing queued user input order.

## Research provenance

The lifecycle distinction was checked against OpenAI Codex at commit
`d292f721242ef355ce5a38da90e0e33edc4790e6`,
[`codex-rs/core/tests/suite/unified_exec.rs`](https://github.com/openai/codex/blob/d292f721242ef355ce5a38da90e0e33edc4790e6/codex-rs/core/tests/suite/unified_exec.rs#L2380).
Its tests distinguish running session identities from terminal exits. This change
uses VT Code's existing execution facilities; no upstream implementation was
copied. Upstream is Apache-2.0, copyright 2025 OpenAI.
Selective retention was also compared with
[`process_manager.rs`](https://github.com/openai/codex/blob/d292f721242ef355ce5a38da90e0e33edc4790e6/codex-rs/core/src/unified_exec/process_manager.rs#L1750)
and its
[`process_manager_tests.rs`](https://github.com/openai/codex/blob/d292f721242ef355ce5a38da90e0e33edc4790e6/codex-rs/core/src/unified_exec/process_manager_tests.rs#L544).
Upstream protects recent process entries during bounded pruning. VT Code applies
selective retention to mandatory verifier evidence under its own completion
policy; no upstream implementation was copied.
[OpenAI's goals guidance](https://developers.openai.com/cookbook/examples/codex/using_goals_in_codex)
supports explicit completion evidence and blocked conditions. These sources inform
the policy and do not establish a measured VT Code reliability improvement.

The conservative syntax proof was compared with
[`codex-rs/shell-command/src/bash.rs`](https://github.com/openai/codex/blob/f0c5077c34ec7a76b4ad9134835925e6ae3d72ec/codex-rs/shell-command/src/bash.rs)
at commit `f0c5077c34ec7a76b4ad9134835925e6ae3d72ec` (Apache-2.0, copyright
2025 OpenAI). VT Code reuses its own command predicates and explicitly walks
supported control flow and substitutions; no upstream code was copied.
The saved `session-vtcode-20261015T142625Z_988722-36010` failure supplied the
inspection loops, stale cached `rg` verdict, and invalid mandatory `grep` cases
for deterministic regressions, following
[OpenAI's trace-to-regression workflow](https://developers.openai.com/cookbook/examples/agents_sdk/agent_improvement_loop).

Session `session-vtcode-20261015T155522Z_593497-38366` supplies the literal-path-glob
regression: `rg -n "MD013|line_length" docs/development/*.md | head` created
spurious debt during README-only work and activated a reversed required check.
The deterministic replay preserves generation zero and does not rewrite that
requirement. Code-debt coverage separately ensures the same inspection preserves
current passing evidence, while adversarial glob and write variants retain debt.

## External evidence and terminal completion

Finish local work once its current-generation checks satisfy all remaining local
obligations. Reuse passing checks when producing the final response; internal
recovery summaries do not require another build. Disclose unavailable external
evidence in that response. A successful Rust build establishes no claim about a
remote image rendering correctly. Genuine missing mandatory checks still use the
existing bounded recovery and blocked handoff.

`web_fetch` retains HTTP status, recovery guidance, and `Retry-After` in the
model-visible error. Within one genuine user request, a rate-limited origin gets
at most two attempts, including internal continuations and concurrent calls.
Transport admission counts actual sends, including redirect targets, after policy
and URL security checks. Denied calls consume no network attempt. HTTP failures
retain the effective response origin, so redirect aliases share its budget.
Header acquisition is serialized across origins because redirect admission is
synchronous; body reads and retry waits release that permit. Accounting remains
independent per origin. A retry wait must fit five seconds and the remaining
invocation deadline. Terminal retry rejections survive later invocations;
cancellation releases the permit and wait without erasing Retry-After. Only fresh
user requests reset this accounting. Policy denials terminate immediately and must not
be bypassed with Python or shell commands.

Tool approval remains scoped to the immutable invocation and its execution
scope. An unchanged retry can reuse approval; separate calls, changed arguments,
changed policy, and sandbox escalation retain their existing checks. The private
approval state does not propagate into spawned tasks.

Terminal results returned by `exec_command` or `write_stdin` are retained outside
compactable history. Their later background notifications still produce canonical
`ThreadEvent` and UI status, but cannot reopen work. Both notification/result
orders are handled, and duplicate notices remain consumed. Unobserved background
results still request continuation. Internal recovery also reuses the original
few-shot context without inserting another example block into canonical history.

Mutation accounting recognizes literal `sleep 30` commands and the Python timer shape
`python3 -c 'import time; time.sleep(0.1)'` (or `python`) with a finite nonnegative
numeric literal. Other Python, extra statements, environment assignments, and
output redirects remain conservative. This exception grants no execution permission.

These boundaries were compared with OpenAI Codex, Apache-2.0, copyright 2025 OpenAI,
at commit `89461ea6833832b0551ce24ee32205824d5c108d`:
[`codex-rs/core/src/tools/orchestrator.rs`](https://github.com/openai/codex/blob/89461ea6833832b0551ce24ee32205824d5c108d/codex-rs/core/src/tools/orchestrator.rs)
scopes approval to execution authority, while
[`codex-rs/core/src/session/turn.rs`](https://github.com/openai/codex/blob/89461ea6833832b0551ce24ee32205824d5c108d/codex-rs/core/src/session/turn.rs)
separates model follow-up from pending input. These are design comparisons, not
claims of identical retry guarantees or copied implementations. The final-response
termination model is also described in OpenAI's
[agent-loop explanation](https://openai.com/index/unrolling-the-codex-agent-loop/).

Completion-only timing was compared with
[`codex-rs/core/gpt_5_2_prompt.md`](https://github.com/openai/codex/blob/9dc3a1ce7ea53bb818b8dd69416d6dde70d0b680/codex-rs/core/gpt_5_2_prompt.md)
at commit `9dc3a1ce7ea53bb818b8dd69416d6dde70d0b680` (Apache-2.0, copyright
2025 OpenAI) and [OpenAI's harness engineering article](https://openai.com/index/harness-engineering/).
These support validating completed work and enforcing outcome invariants. No
upstream code was copied and no runtime speedup is claimed.

Budget exhaustion remains the primary stop reason even when checks are pending.
It does not count as another verifier failure or schedule a verification corrective
turn. Handoffs retain earlier command, terminal status, and bounded output as
previous evidence without claiming a new check ran. Resume retains required checks
and fresh passes under the existing budget policy. This separation follows the
distinct budget stop in OpenAI Codex
[`codex-rs/core/src/tasks/mod.rs`](https://github.com/openai/codex/blob/4635d489254ba6d80eb6d2ef501929b0c617b6ec/codex-rs/core/src/tasks/mod.rs)
at commit `4635d489254ba6d80eb6d2ef501929b0c617b6ec`
(Apache-2.0, Copyright 2025 OpenAI); no upstream code was copied.

Retained completion was compared with OpenAI Codex at commit
`18795fc12571a3530d3e4ac18366e41cd2f57448`,
[`codex-rs/core/src/session/turn.rs`](https://github.com/openai/codex/blob/18795fc12571a3530d3e4ac18366e41cd2f57448/codex-rs/core/src/session/turn.rs).
Its `needs_follow_up` distinction separates terminal completion from further model
work; it does not prove summary deduplication. The retained draft and harness
result are VT Code policy. No upstream code was copied (Apache-2.0, copyright
2025 OpenAI). Regressions follow the trace-to-regression workflow linked above.

The bounded retained-draft wait was also compared with
[`codex-rs/core/src/unified_exec/process_manager.rs`](https://github.com/openai/codex/blob/18795fc12571a3530d3e4ac18366e41cd2f57448/codex-rs/core/src/unified_exec/process_manager.rs)
at the same pinned commit. Its completion path bounds collection by a deadline
and confirms termination on timeout. VT Code reuses its own timeout policy,
stop-aware awaits, normal tool pipeline, and owned-session cleanup; no upstream
implementation was copied.
