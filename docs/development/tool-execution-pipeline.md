# Tool execution pipeline ownership

The registry keeps one execution path. These private modules divide ownership:

| Module | Responsibility |
| --- | --- |
| `execution_facade.rs` | Public entrypoints, route orchestration, preflight, execution policy, MCP/command dispatch, settlement, and history |
| `execution_attempts.rs` | Structured-request safety admission, error interpretation, retry scheduling, attempt counts, and outcome metadata |
| `execution_handlers.rs` | Registered-handler deprecation warnings, function dispatch, memory-pool retrieval, and trait-object cache selection |
| `execution_results.rs` | Completed-output preparation, structured-error classification, and mutation-target read invalidation |
| `execution_kernel.rs` | Shared argument normalization, dispatch authority, and preflight validation |
| `execution_stages.rs` | Canonical/display names, execution argument preparation, base route metadata, and awaited MCP discovery |
| `reentrancy.rs` | Task/thread recursion frames and drop cleanup |

`execute_public_tool_request` delegates directly to the request-attempt lifecycle.
The prepared-request wrapper constructs the policy snapshot and requires fresh
safety admission. Headless prepared calls pass the same absolute deadline to
registry retries and the outer timeout. An HTTP failure whose Retry-After cannot
fit the remaining budget is returned as HTTP evidence instead of being replaced
by a later generic timeout. A zero wall-clock setting disables the outer bound;
transport timeouts and retry limits still apply. Unrepresentable wall-clock
budgets return a configuration-parameter error before dispatch instead of panicking.
Preflight validation and safety admission are separate flags;
neither grants operator approval for unsandboxed shell execution.

The request lifecycle rejects approval-required shell requests before attempting
execution. Each remaining attempt checks safety unless admission was explicitly
prevalidated, then dispatches through the existing harness route. Dispatch retains
the supplied execution settlement mode.

A call over the safety gateway's one-second limit waits for a free slot and keeps
its attempts; the per-minute quota and policy denials are returned at once. Headless
runs exempt `read_file`, `list_files`, and `code_search` from that one-second limit,
because `max_parallel_tool_calls` already bounds them, unless
`VTCODE_TOOL_RATE_LIMIT_PER_SECOND` is set. Other
safety denials, structured error outputs, and dispatch errors use one retry step.
It preserves category-specific recovery guidance and retry hints. Success reports
the actual attempt count and the last recovered category; terminal failure keeps
the final error context. The facade retains handler history and timeout metadata.

Every call in a model response gets exactly one tool response. When a halting
failure, a hard loop stop, or an operator stop ends a headless batch early, the calls
that never ran are answered with that reason. The interactive runloop and the skill
sub-LLM do the same for their batches.

Argument preparation normalizes through the existing kernel, then classifies
verification commands and resolves their preview budgets before stripping
metadata for legacy handlers. Metadata-aware handlers retain borrowed arguments
when unchanged and own normalized payloads when conversion is needed. This stage
does not grant execution admission.

Name resolution runs before the canonical hot-cache lookup. Base route resolution
stays after policy constraints; it supplies registered-tool and canonical MCP
metadata, followed by awaited legacy MCP discovery in the same stage module.
Discovery retains standard routes when remote lookup returns false or fails;
unknown routes carry lookup errors back to the facade. Canonical MCP routes skip
discovery. Unknown-tool diagnostics, error/history recording, circuit-breaker
history, and PTY acquisition remain in the facade. Route metadata alone does not
establish remote availability or approval.

Registered-handler dispatch runs inside the facade's existing execution future,
after middleware and the fresh-read nonce. Its private helper executes the
selected registration or canonical cached trait object without recording history
or processing output. Function handlers retain memory-pool retrieval when enabled.
MCP and noninteractive command dispatch, outer timeouts, PTY permit lifetime,
snapshot context, middleware callbacks, and result recording remain facade-owned.

Completed-output preparation calls the existing output processor, preserves the
spool-inspection guard for object/scalar/array results, normalizes output, and
retains the code-search response shape. It returns the normalized payload and
structured-error message together. The facade then invalidates reads only for
calls already classified as mutating, before recording success or failure.
Targeted mutations invalidate overlapping file reads; pathless command mutations
invalidate all file reads. Read-only calls retain cached reads. Breaker accounting
and middleware result semantics remain in their original facade order.

The output of any other read-only command (`git status`, `ls -la`) is reused only while files stay as they were. A call
that may have written makes it outdated: a mutating call, a timed-out one, a poll of a command that can write, or an
`agent` call. The next identical command then runs again, and earlier runs no longer count toward the repeat limit.

Tracker repeat detection counts the current streak of successful identical calls.
A different successful operation (including a tracker update or verification call)
starts a new streak, so earlier polls cannot block a fresh checklist observation.
Failed calls do not reset the streak; consecutive identical polls or updates still
hit the configured repeat limit. Tracker calls continue to execute live without
cached-result replay. Other tools count identical successful calls in a rolling window that a successful file edit
(`apply_patch` or a `file_operation` write) restarts, so edit, test, edit, test is not a loop. Edits themselves never
restart the window for other edits, so alternating the same patches still reaches the limit.

For comparison, the upstream [`codex-rs/core/src/tools/handlers/plan.rs`](https://github.com/openai/codex/blob/bb64b894fd67158be0f874872e6d7bfe717e7368/codex-rs/core/src/tools/handlers/plan.rs)
parses each `update_plan` call and emits its plan event directly. VT Code retains
its bounded duplicate protection while allowing tracker calls after intervening work.

The two tracker adapters share `task_tracking::parse_task_items` and metadata updates.
Bulk replacement keeps omitted metadata only for uniquely matching descriptions;
ambiguous existing metadata requires explicit fields before any state is changed.
No-op updates return `unchanged` and artifact writes compare contents before atomic
publication. `task_tracking/persistence.rs` snapshots the sidecar, global mirror,
and embedded plan before any write, checks for intervening changes, and restores
published files in reverse order after a reported failure. Rollback preserves
detected concurrent edits and reports restoration errors alongside the original
failure. Plan-draft persistence shares this writer. Each file is atomic; rollback
applies to reported publication failures. Publication and rollback reuse the commons
private atomic writer so replacement files stay private and symlink redirects fail
closed. Unchanged planning updates still reconcile missing or stale projections;
content comparisons preserve identical artifacts and their modification times.

The standard tracker loads a local snapshot for each action instead of maintaining
a second in-memory checklist. Planning calls delegate once to the planning adapter.
Required completion verifiers are still observed from the full live tracker result
before model-facing projection.

Progressive tool descriptions use the builtin contract's 1,500-character limit,
preserving complete builtin guidance. MCP descriptions retain their separate cap.

The [reentrancy guide](tool-reentrancy.md) describes task isolation and cleanup.
Keep extraction call sites in their original order; new modules must not bypass
preflight, safety, policy, snapshot, or settlement behavior.

Run the request lifecycle tests and registry regressions with:

```sh
cargo nextest run --locked -p vtcode-core -E 'test(execution_attempts) | test(tools::registry)'
```

The deadline comparison follows the same ownership principle as OpenAI Codex's
[`codex-rs/codex-mcp/src/binding.rs`](https://github.com/openai/codex/blob/89461ea6833832b0551ce24ee32205824d5c108d/codex-rs/codex-mcp/src/binding.rs)
(Apache-2.0, copyright 2025 OpenAI): pass remaining time to lower execution layers.
This is a design comparison, not a claim that upstream has identical retry guarantees.
