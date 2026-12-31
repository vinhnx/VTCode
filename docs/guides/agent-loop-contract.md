# Agent Loop Contract

VT Code keeps its existing harness-first runtime, but its external loop contract now lines up more closely with
SDK-style agent runtimes.

This guide describes the public lifecycle semantics shared by interactive runs, `vtcode exec`, harness logs, and Open
Responses extension events.

## Message and Event Mapping

VT Code does not expose Claude-specific SDK structs. The canonical stream stays `vtcode_exec_events::ThreadEvent`.

### Tracker-aware and blocked-end auto-continuation

The harness continues instead of ending the turn and nudging the user to resume in two cases: when `task_tracker` still
has incomplete steps, and when a turn ends on a recoverable block — in every mode, even with an empty or absent tracker:

- Tracker scope: a workspace checklist drives continuation only after a successful tracker create/update/add for the
  current request, explicit continuation, or approved-plan handoff. Ordinary inspections and work-intent words
  do not adopt an unrelated checklist. A new user request resets this adoption boundary; internal follow-ups retain it.
  Successful adoption is latched when tool results are processed, before output or history compaction, and survives
  internal continuations. The headless runner ignores bootstrap adoption and only owns scaffolds created for its run.
- In-turn: status-only assistant text (including budget/tool-loop/recovery recaps) is forced to continue unless it is a
  true user handoff (trailing question / interview ask) or a hard permission/policy/safety/credentials/
  **verification-pending** handoff. Mid-text `?` and optional-offer closers are not handoffs while tracker work remains.
  Planning remains terminal for tracker in-turn continue. Verification-pending recaps (`verification is still pending` /
  `unverified assistant responses`) are terminal in-turn so continuation cannot race past the anti-blind gate.
- Cross-turn: the session loop queues the next turn automatically in two shapes, bounded by
  `[agent.harness.continuation].cross_turn_turns` (default 32; progress-resets when any tracker step completes). `0`
  disables cross-turn auto-queue. After a **Completed** turn with incomplete tracker steps it queues the next tracker
  implementation turn. After a **recoverable Blocked** turn — with or without tracker steps — it queues a bounded
  blocked-end resume ("The previous turn ended on a recoverable block: …"). Recoverable means the production
  blocked-reason constants only (budget exhaustion incl. the removed loop-budget vocabulary, per-result preview
  limits, safety caps, blocked-tool fuse, tool-free recovery). Pending verification, including exhaustion of the
  wall-clock budget, uses the separate verifier-first recovery path and its verification turn/failure limits,
  preserving the pending gate.
  A pending-verification recap does not veto that budget-only retry; genuine policy or user-decision handoffs still do.
  Provider refusals, true handoffs, and unknown reasons never auto-queue.
  Successful auto-queue never prints “Type `continue`”.
- No-progress guard: after `goal_stall_turns` (default 3) completed automatic turns in a row that end on the same
  last paragraph, or that call no tool whatever they say, with no tracker step completed, the harness prints one
  `[i] Paused: …` line and waits for the user. A completed step, a user message, or a blocked end starts the count
  over. A turn that finished background work or a monitor match started is not counted when it calls no tool: it only
  passes on news.
- Waiting for agents: a completed turn that calls no tool while delegated agents still run queues no tracker or goal
  follow-up and is not counted. The agent's result starts the next turn; when the user stops the last agent, an active
  goal continues by itself. A turn that did call tools continues as usual, so work beside the agents goes on.
- Exhausted-path UX: when tracker/plan/blocked-end auto-queue is eligible but cannot resume (queue full or
  `cross_turn_turns` exhausted), the harness prints **one** info line and skips the generic blocked handoff nudge stack
  / blocked TUI placeholder for that recoverable budget end. With incomplete tracker steps the line covers the
  tracker/plan resume; blocked ends without tracker work name the blocked-end resume directly
  (`Blocked-end auto-continue could not resume automatically.` or `Blocked-end auto-continue budget exhausted.`, each
  ending “Type `continue` to retry the request.”). True handoffs, verification escalation, and unknown blocked reasons
  still use the normal blocked handoff.
- Resume: restored sessions use the same current-request adoption gate before probing workspace tracker state or
  auto-queuing one continuation turn. Restoring an informational session does not adopt an unrelated checklist.
- Plan mode: while planning is active and no validated plan is ready for approval, **recoverable blocked** planning ends
  (budget / safety-cap / tool-free recovery, including blocked-tool fuse trips, turns ending without a
  harness-visible final assistant response, and a failed tool-free synthesis that
  *did not produce an approval-ready plan*) auto-queue another planning turn (same `cross_turn_turns` budget).
  Deterministic empty-turn fallbacks and empty tool-free synthesis handoffs cannot self-loop: after 2 consecutive
  turns that end without any plan synthesis the gate closes and the user must `continue` manually. Before that
  handoff, one bounded salvage is allowed per turn when the synthesis response recorded completion tokens but no
  extractable final content (reasoning-heavy models ending inside a thinking run), or when a tool-free pass dropped
  native tool calls that displaced plan-like reasoning; a genuinely empty response goes straight to the handoff. The
  handoff detail reports the captured evidence (token count or dropped calls) instead of asserting a plain empty
  response, while keeping the marker text the consecutive-empty gate matches on. Ordinary completed
  planning turns are not auto-continued — they may be interview or approval handoffs. Planning never auto-approves or
  auto-implements. Plan-mode and tracker auto-continue share the `cross_turn_turns` episode budget; a planning episode
  can exhaust it for later tracker auto-continue until a genuine user turn resets the episode.
- Preflight validation: the existing per-turn failure cap first schedules tool-free synthesis, followed by at most one
  fresh corrective turn. Runtime state controls this decision, independently of assistant refusal prose. Repeating a
  rejected tool/category/argument identity ends automatic recovery immediately; reordered JSON keys and changes to
  `max_output_tokens` do not make a new identity. Different invalid arguments remain bounded by the same failure cap.
  Identities use registry-canonical tool names, so aliases cannot bypass repetition detection. Successful corrections
  match valid operation selectors: tracker updates retain their item target, equivalent flat indices and index paths
  match, and invalid actions or indices can be repaired. A different tracker item is unrelated work.
  Only successful execution of a correction admitted by the live schema clears the validation episode. Unrelated
  reads or verifiers do not clear it or restore tracker continuation budgets. Internal follow-ups retain the episode;
  genuine user input resets it. Approved-plan implementation starts with a cleared validation episode in both current
  and fresh contexts, preserving consumed continuation budgets. Cancellation, provider refusal, permission/policy,
  verification, and existing continuation limits remain authoritative. Rejections preserve parsed arguments in
  canonical invocation events; malformed JSON has no parsed
  arguments. Every skipped call in a batch receives one terminal response.
- Navigation recovery: after a valid tool-free synthesis, existing continuation classification or an adopted
  current-request tracker can resume one tool-enabled execution phase in the same turn. The summary is commentary;
  planning synthesis remains an approval handoff. The existing continuation kill-switch, tool/loop/wall-clock budgets,
  verification, cancellation, refusal, and policy gates still apply. Only navigation recovery can restore tools this way.
  A second navigation stall produces a resumable blocked handoff that automatic continuation cannot reopen. The allowance
  survives internal follow-ups and resets only on genuine user input. Retained evidence stays known across synthesis;
  unchanged reads remain redundant. Mutation, verification, and successful compaction keep their existing invalidation.
  Approved-plan execution also reaches this recovery after 15 consecutive inspections without implementation progress,
  including distinct source ranges and saved tool-output reads. Ordinary research still requires repetition or low-signal
  evidence. A recurrent inspection-only stall in approved execution ends in a blocked handoff.
- Declared-edit enforcement: an explicit edit declaration during approved-plan execution ("now applying …") admits at
  most 3 further inspections; beyond that reads are refused until a mutation lands, while tracker calls, live waits,
  and verifiers stay available and one reserved patch-recovery read still passes. A mutation closes the pending
  declaration; a text-only answer without a declaration clears it outside recovery. Refusals charge the
  blocked-call guard, so persistent defiance escalates to the existing blocked handoff instead of looping.
- Cleared historical arguments are placeholders, not callable input. Reusing `{"cleared":"tool_input"}` consumes the
  validation failure allowance; policy errors retain precedence and every rejected/skipped call gets one response.
  Tracker notes append, so repeating an update does not replace earlier notes.
- Kill-switch: `[agent.harness.continuation].auto_continue_tracker = false`.
- Goal loop (`/goal`): while a goal is active, every machine-queued turn (goal, tracker, plan, recovery, verification,
  monitor, or background-completion follow-up) is charged at admission against `[agent.harness.continuation].goal_turns`
  (default 12), so no follow-up mix can outrun it; a spent allowance pauses the goal. Settlement also stops it on
  `GOAL ACHIEVED:` (complete),
  `GOAL BLOCKED:` (blocked), the token budget, or `goal_stall_turns` (default 3) consecutive automatic turns ending on
  the same remaining-work paragraph or calling no tool (paused, no progress), counted as in the no-progress guard above.
  `/goal resume` grants a fresh allowance and stall streak.
- Goal stop claims (`goal_claim.rs`): a reply opening with `GOAL ACHIEVED:` or `GOAL BLOCKED:` ends the turn, even with
  open tracker steps or in full-auto. The harness questions a claim at most once per turn, and only when its own records
  contradict it: a blocker reported after a tool pause that is over, or success reported while the turn would otherwise
  continue. The repeated claim settles the goal. A blocker written while tools were withheld is retried in a new turn
  under the allowance and stall limits; when no retry can run, the goal blocks and asks the user. A `/goal` steered into
  a running turn binds that turn, so its claims count. When a goal stops, also through
  `update_goal` or `/goal pause`, no tracker, plan, corrective, or verification follow-up is queued.

Harness-generated tracker, plan, blocked-end, verification, and background continuations preserve the existing episode
budgets; their prompt text must never reset counters as if it were a new user request. Without progress, the configured
cross-turn limit stops automatic retries even when steps stay blocked. Only a completed-count high-water mark within the
current user request resets the tracker retry budget; decreasing counts or recreating the checklist does not count as
progress. A fresh user request starts a new progress episode. Tool-free recovery applies only to its turn. A fresh turn
supersedes expired recovery guidance while retaining history and enforcing current planning, safety, verification, and
permission checks. Cleared source context can be recovered with targeted reads. Restoration guidance is appended once
per recovery episode, including planning, preflight, blocked-tool, loop-budget, navigation, and empty-response synthesis
paths; historical preview-exhaustion directives are also superseded. A later restriction requires a new restoration;
already superseded restrictions do not add redundant messages on subsequent turns.

Shared classifiers live in `vtcode_core::core::agent::completion` (`tracker_final_text_is_safety_handoff`,
`tracker_final_text_requires_user_input`, `recoverable_status_recap_phrasing`) so the binary runloop, outer queue, and
AgentRunner status path cannot drift on session/production vocabulary.

The closest concept mapping is:

| Agent SDK concept            | VT Code event                                                 |
| ---------------------------- | ------------------------------------------------------------- |
| `SystemMessage(init)`        | `thread.started`                                              |
| `AssistantMessage`           | `item.*` with `agent_message`, `reasoning`, `tool_invocation` |
| Tool-result `UserMessage`    | `item.*` with `tool_output` or `command_execution`            |
| `StreamEvent`                | `item.updated` plus Open Responses stream events              |
| `ResultMessage`              | `thread.completed`                                            |
| `compact_boundary`           | `thread.compact_boundary`                                     |
| Fresh plan execution handoff | `context.reset`                                               |

`turn.started`, `turn.completed`, `turn.failed`, and `turn.blocked` remain VT Code turn wrappers around the inner item
lifecycle. `turn.blocked` is emitted alongside `turn.failed` for blocked turns with streak/total/caps/last-tool counters
so UI layers get a first-class signal instead of inferring it. Harness `TurnBlocked`, `BlockedRecoveryStarted`, and
`BlockedRecoveryFinished` item events cover the recovery lifecycle.

### Turn and item lifecycle guard

`vtcode_exec_events::LifecycleGuard` is the one place that enforces the turn/item lifecycle. Every emitter funnel owns
one through `ExecutionContextTracker::admit_lifecycle` (`HarnessEventEmitter::emit_single` for the interactive loop and
`ExecEventRecorder::record_with_context` for the headless runner and subagents), so call sites no longer order events by
hand. The rules:

- An item started inside a turn completes before that turn's `turn.completed` or `turn.failed`. The guard closes any
  open tool item as a cancelled failure (`ToolOutcome::Cancelled`) and any open streamed text item with its last
  snapshot before the terminal event.
- An item id completes at most once. A repeated `item.completed` is dropped; a running exec session reports progress
  as `item.updated` and completes once on exit.
- A terminal turn event with no started turn gets a `turn.started` first.
- `turn.blocked` annotates a turn and never ends it, so the interactive order (`turn.failed`, `turn.blocked`, harness
  item) and the runner order (`turn.blocked`, harness item, `turn.failed`) are both valid.
- Exempt: harness and error items, items that were never started (diagnostics are `item.updated` only), and
  `:exec-session-output` items, which can outlive the turn that started them.

Violations are logged under the `vtcode.events.lifecycle` target and persisted as `lifecycle.*` diagnostics. They are
audit evidence: hidden from the default transcript and shown under the verbose communication style. Violations the
guard cannot repair (a reopened turn, a second terminal event, an item started after its turn ended, a completed id
reused) pass through unchanged and are reported. `lifecycle_guard::audit` runs the same rules over a recorded stream.

### Approved-plan handoff boundary

Plan approval produces one immutable execution target containing the destination (`build` or `auto`), confirmation
policy, and current/fresh context. Normal approval targets Build; Auto is selected only by an explicit Auto choice or an
explicit full-auto policy. The source agent is never silently restored. Build and Auto share the same tool catalog,
command/path/verification gates, blocked- call fuse, budgets, and recovery limits; Auto changes confirmation behavior
only.

The handoff validates the persisted plan, persists and verifies its task tracker, emits one `plan.approval.resolved`
event, exits Planning, refreshes the selected agent's permissions and tool catalog, applies the context choice, and
queues exactly one implementation turn. Fresh and current execution use this same boundary. A failed handoff keeps the
validated plan available for a resumable retry, and queued mode input cannot replace the selected destination while the
transition is active.

### Tool-result ordering and bounded request repair

An assistant message with tool calls is one protocol batch. Every matching tool result is sent immediately after that
assistant message and before any intervening system, user, or assistant message; batch result order is retained.
Deferred prompt-injection warnings and recovery directives are appended only after all results in the batch. The warning
is rendered to the UI as soon as a probe flags output, but its model-facing message is queued and deduplicated so it
cannot split the provider batch.

Before a provider request, VT Code keeps a borrowed history view when this invariant already holds. Otherwise it builds
an idempotent request-only view that drops orphaned, causally early, and duplicate results, adds bounded cancellation
results for missing calls, and groups split results after their assistant call. Durable session history is unchanged. If
the provider returns the specific unmatched-tool-result `400`, VT Code retries once only when this wire view changes; a
no-op or repeated failure uses the existing resumable fail-closed handoff rather than issuing repeated identical
requests.

### Turn reliability and diagnostics

The runtime records the canonical `turn.*` lifecycle events exactly once for a turn. Model latency, output/reasoning
byte counts, tool-call count, finish reason, and reported input/output token counts are emitted as structured diagnostic
fields in runtime tracing; these diagnostics do not introduce a second event contract. Provider errors and timeouts emit
`turn.failed` through the owning run loop and never produce a successful completion.

Cancellation is fail-closed: an interrupted stream returns a cancelled finish reason, partial assistant text is not
treated as a successful final answer, and tool calls that were opened but did not reach a terminal provider response are
completed as failed. A timeout applies to the provider stream acquisition and is reported as a failure; it does not
silently convert an empty or partial stream into success. Live follow-up receipts are admitted during blocking tool and
provider work, but steering intents are applied to the live history at the next turn-loop iteration boundary (after the
current tool-call batch); when the turn ends before that boundary, they remain queued for the next turn.

Failure-like tool results include hard failures, timeouts, and successful process responses with a non-zero exit status.
Non-zero results retain their stdout, stderr, exit status, partial output, and spool evidence, but count as failures for
metrics, batch summaries, and recovery diagnosis; they do not create a successful read-only signature. Low-signal
grep/no-match behavior remains unchanged. The existing model-facing tool response may include a bounded `diagnosis`
object:

```json
{"diagnosis":{"observed":"...","likely_cause":"...","next_action":"..."}}
```

Diagnosis uses only the already bounded tool preview and never reopens a spool. When routing permits, a tool-free
lightweight model request returns the same three bounded fields as strict JSON. Provider failure, timeout, or malformed
output falls back to deterministic evidence-only guidance. Policy, authentication, permission, circuit-breaker, sandbox,
resource, and preflight failures always use deterministic guidance, so diagnosis cannot recommend bypassing safeguards.
The UI renders an `Info` block and emits an existing `ReasoningItem` with stage `"diagnosis"` after the failed
`ToolOutput`; this remains visible when native reasoning is hidden. Provider-native reasoning continues to follow its
existing capability and display settings, and raw chain-of-thought is never exposed.

Top-level recovery guidance on a failed tool result uses six keys: `failure_kind`, `next_action`,
`fallback_tool`, `fallback_tool_args`, `retryable`, and `is_recoverable`. Producers write them with the constants in
`vtcode_core::tools::recovery_guidance`, and readers parse them once through `RecoveryGuidance`: a missing, non-string,
or blank value means no guidance, and string values are trimmed. The `diagnosis` object above has its own schema and is
not read through that type.

Execution-failure `next_action` values append HOVER revision framing from `core::agent::hypothesis`
(Hypothesize → Observe → Verify → Evaluate → Revise → Repeat) after deterministic or model-assisted selection,
including memoized diagnoses. The bounded action retains its corrective instructions with room for the trusted
suffix. Policy rejection and cancellation retain their safe actions without retry coaching. Terminal verifier
failures and redundant returned-evidence notices also supply mismatch-specific guidance; running, unrelated,
rejected, or lost checker results cannot establish a verifier failure or success.
Native Copilot ACP replies append the same queued revision notices directly to the tool result because they bypass
ordinary history flushing. Notices are consumed after the outcome; successful verification clears pending failure
feedback, and cancellation does not append recovery guidance.

Inspection may use already-visible current evidence. Obtain fresh context when it is stale or insufficient, especially
after a patch context mismatch. Guidance does not itself prove model compliance. The compatible
`score_hypothesis_revision` function is a count-based heuristic: rereads alone can receive a full score, and a run without
a mismatch is unexercised. Acceptance requires an observed mismatch, an evidence-supported corrective action, and an
independent outcome check; identical retries, cosmetic argument changes, rereads without correction, and unsupported
success claims do not pass. See [validation](../development/hypothesis-revision-validation.md).

`ToolInvocationItem.outcome` remains the authoritative invocation result. Each runloop additionally emits exactly one
terminal `ToolLatencyRecorded` harness observation per executed invocation, carrying total duration, attempt count, and
the canonical error category when the invocation failed or recovered. Legacy retry/recovered event variants remain
readable, but new executions do not emit redundant per-retry terminal observations.

`/skills use` runs in a side loop outside any turn, so it emits no `turn.*` events. Each run instead records one
`SkillCommandCompleted` harness item with status `completed` or `failed`; a failure message is ANSI-stripped, redacted,
and capped at 500 characters. The item is hidden from the transcript because the command already rendered its result.

Parallel read-only calls consume any existing streamed invocation ID and emit the same canonical invocation and output
completion events as serial calls. Completion belongs to the execution future, including when the group is drained after
interruption, so turn teardown cannot label an executed call as unexecuted.

Read-only cache and history reuse also consume the streamed invocation ID and complete its invocation/output items
with the retained result, exit status, and spool reference. Reuse does not charge a fresh execution or fabricate a
latency observation. Pre-execution rejections use the same item identity but retain their failed status. Teardown closes
only calls that remain undispatched, so a cached result cannot later become a false cancellation in the archive.

When the product collapses or bounds a tool result, every provider/model receives the fixed disclosure after the
tool-result user message:
<!-- markdownlint-disable-next-line MD013 -->
`Only you see that command's output — the user's terminal shows at most a few lines of it, and routine tool failures stay hidden entirely. If the user needs to read any of it, put it in your reply; never reference hidden details as if the user saw them.`
Anthropic wire routes whose selected provider/model capability supports it use `clear_at: "next_user_message"` and the
required beta; unsupported Anthropic models and gateways promote the same text to their top-level system prompt. Other
providers map it to their native system, history, instructions, or transcript representation without the Anthropic-only
`clear_at` field. One typed marker remains in canonical history for provider switching and replay.

Turn-scoped recovery restrictions (for example "Tools are disabled on the next pass") follow the same split. On routes
with native turn-scoped system messages the request view marks every restriction `clear_at: "next_user_message"` from
its first send, so the provider expires it and the request never deletes it from history the model already answered.
Other routes drop an expired restriction from the request view. A rejected-plan directive is still dropped once
planning ends mid-turn, because the provider cannot see that expiry. Canonical history is unchanged on every route.

### User-facing progress updates

The model-facing runtime contract is intentionally separate from provider native reasoning. The model opens tool
work with one line on its approach, then writes between calls only for a new finding, direction change, or blocker,
without restating earlier updates. It ends with the outcome first, then what changed, what it checked, and anything
the user must do. Structured tool-call events are the authoritative status signal. When compact UI hides
successful output, it should summarize material findings in those visible updates or the final reply instead of
rerunning commands solely to display output; complete evidence remains available through Transcript Review.

## Terminal Thread Result

VT Code now emits `thread.completed` at the end of a session or exec run.

Fields:

- `thread_id`: stable event-stream thread identifier
- `session_id`: stable VT Code session identifier
- `subtype`: `success`, `error_max_turns`, `error_max_budget_usd`, `error_during_execution`, or `cancelled`
- `outcome_code`: VT Code-specific terminal code
- `result`: final assistant summary text on successful completion only
- `stop_reason`: provider stop reason when available
- `usage`: aggregate token usage for the full thread
- `total_cost_usd`: aggregate estimated cost when pricing metadata exists
- `num_turns`: total turn count

For `vtcode exec`, `outcome_code` comes from `TaskOutcome::code()`. Interactive sessions preserve the corresponding VT
Code session end semantics.

## Canonical event persistence

Interactive and exec runs share one authoritative persistence contract:

| Concern          | Contract                                                                                                                                                   |
| ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Event type       | `vtcode_exec_events::ThreadEvent` is the only runtime event contract.                                                                                      |
| Canonical path   | `<workspace>/.vtcode/sessions/<session_id>/events.jsonl`, with `manifest.json` and derived artifacts beside it.                                            |
| Ordering         | One dispatch gate feeds canonical persistence and optional exporters in the same order.                                                                    |
| Backpressure     | Canonical events use bounded non-blocking handoffs to a blocking I/O drain; queue saturation fails closed, and accepted events are never silently dropped. |
| Shutdown         | The terminal `thread.completed` event is emitted first, then exporters finish and canonical persistence drains before success is reported.                 |
| Lifecycle status | Sessions become `active` at `thread.started`/`turn.started`; only `thread.completed` makes the manifest terminal.                                          |
| Retention        | Closed sessions use the 50-session/30-day defaults. Active sessions, the current session, symlinks, and unrelated files are preserved.                     |

`agent.harness.event_log_path` and exec `--events` are explicit compatibility exports. They do not replace the canonical
store, and no global The user state directory's `sessions` harness artifact is created by default. ATIF and Open
Responses files, when enabled by the interactive harness, are derived under the canonical session's `derived/`
directory. Historical global artifacts are left untouched.

## Compaction Boundary

Whenever VT Code compacts history itself or via a provider-native compaction path, it emits `thread.compact_boundary`.

Fields:

- `thread_id`
- `trigger`: `manual` or `auto`
- `mode`: `local` or `provider`
- `original_message_count`
- `compacted_message_count`
- `history_artifact_path`: optional archived history path
- `previous_segment_id` and `new_segment_id`: optional cache segment transition
- `previous_prefix_hash` and `new_prefix_hash`: optional immutable prompt-prefix hashes
- `previous_catalog_hash` and `new_catalog_hash`: optional ordered tool-catalog hashes

Each request segment freezes one system prompt, instruction digest, and deterministically ordered tool catalog. Ordinary
turns only append messages. Compaction, instruction changes, catalog expansion, or primary model/provider/mode changes
start one new segment; the immutable event archive is retained and local compaction seeds the new segment with its
summary and continuity tail.

This is emitted for manual `/compact` flows, for automatic compaction, and for automatic local fallback compaction. When
Open Responses is enabled, VT Code surfaces these as VT Code custom extension events without changing the core Open
Responses response model.

## Fresh Plan Execution Context

Selecting “Yes, clear context and implement” is a plan-to-build handoff inside the same user session. The runtime
preserves the approved plan, task tracker, working tree, configuration, permissions, authentication, and aggregate
usage. It clears only the live transcript and other transient continuation, recovery, cache-lineage, request-segment,
and tool-budget state, then starts a normal build turn with a compact handoff directive.

The successful handoff emits `context.reset` with `trigger`, `plan_preserved`, `previous_context_usage_percent`, and
`tool_budget_reset`. The event is also written to the normal JSONL/log stream and forwarded by the Open Responses bridge
as `vtcode.context_reset`.

### Unified auto-compaction

Auto-compaction is **on by default** (`agent.harness.auto_compaction_enabled`, default `true`) and is **unified across
both runloops**: the core `AgentRunner` loop and the binary unified runloop both delegate to the shared
`vtcode_core::compaction` orchestrator (`auto_compact_messages`) rather than maintaining separate compaction logic. It
fires at the effective session ceiling: resolved model capacity bounded by the provider route and a positive
`context.max_context_tokens` safety ceiling, with room reserved for the next response. The default ceiling is zero
(automatic); known request output limits are reserved, falling back to 4,096 tokens when unavailable. An explicit
`agent.harness.auto_compaction_threshold_tokens` can lower this trigger but cannot bypass either the safety ceiling or
output reservation. Disabling normal auto-compaction does not disable the single bounded recovery compaction used after
a provider rejects a follow-up that follows successful tool output; that safety path preserves the current request and
completed tool results, and blocks truthfully if it cannot reduce the context.

Local summary requests intersect the provider capacity with a positive session ceiling before bounding history.
They reserve the reused parent system prompt and tool schemas, any explicit summary output limit, and the existing
safety headroom. Flat summaries and both hierarchical bands share this resolver. If the fixed prefix, output reserve,
and summary instructions leave no room for history, compaction returns a contextual error before calling the provider.
The bounded history must also fit in aggregate; protocol metadata and minimum message overhead can exhaust this budget.
Unknown capacity keeps the existing unbounded-input fallback; provider-native compaction retains its own strategy.

To preserve conversational continuity, every compacted history keeps:

- a **continuity tail** — approximately 20,000 estimated tokens of the newest complete user/assistant/tool protocol
  groups retained verbatim. Incomplete trailing tool calls are dropped, and an oversized individual message is
  represented by a bounded preview/spool reference;
- the structured **session memory envelope** injected at the boundary (see Resume and fork continuity).

The runloop derives a soft scheduling boundary from the effective prompt threshold. Reaching it marks compaction pending
and defers the work to the next outer turn boundary. The effective prompt threshold compacts before the next model
request. No hidden summary model call is issued in the middle of an active tool loop.

If a transient provider failure follows successful tool execution, the unified runloop first compacts only the older
prefix, preserving the current request, tool outputs, and memory envelope. It emits one canonical
`thread.compact_boundary`, then permits one bounded `ToolEnabledRetry` so a required edit or verification can still run
without repeating completed read-only exploration. A second failure produces a blocked, resumable handoff; the harness
never reports successful completion without confirmation.

### Blocked-turn recovery

Every blocked turn publishes one non-empty deterministic assistant response through normal conversation history, the
renderer, and `ThreadEvent::ItemCompleted` with `AgentMessage`, then emits the corresponding `turn.failed` event plus a
first-class `turn.blocked` event with fuse counters. The turn result remains `Blocked`; publishing the handoff does not
convert it to success or emit `turn.completed`. The TUI surfaces the block via a `Blocked` header badge,
`Blocked • continue to retry…` footer hint, and transcript banner;
`ActivityState::Blocked`/`Recovery` drive those states while input stays enabled. Blocked-turn spool outputs are pinned
until the blocker resolves so `continue`/`--resume` can still read them.

Blocked responses are reason-specific. A pending-verification response explains that inspection-only checks, link
checks, and `git diff --check` do not clear the anti-blind checkpoint and directs the operator to run
`cargo check --locked` or the relevant `cargo nextest run`. The gate trips after 6 consecutive successful mutations;
docs-only prose edits stay allowed while pending and never increment the counter. Before blocking, the harness grants
bounded autonomous recovery without manual `continue`: each in-turn text-response cap-hit (2 consecutive texts) consumes
one of the configured in-turn attempts (default 2) that reset the streak and inject a project-aware directive naming the
exact detected verifier (`default_verifier_for_workspace`: `Cargo.toml` → `cargo check --locked`, `go.mod` →
`go test ./...`, `package.json` scripts → `bun test`/`bun run check`/`lint`/`build`, pytest markers → `pytest -q`,
`Makefile` → `make test`, `justfile` → `just test`; standalone or pure-`&&` chain, `max_output_tokens` for truncation;
`[agent.harness.verification].default_verifier_override` wins when set and valid). For documentation-only work,
recovery prefers the latest recorded failed checker for the current request, such as README Markdown lint, over the
workspace build. Running checkers retain their exec-session identity through read-only polls/waits until a matching
terminal result arrives; unrelated sessions and superseded checkers cannot supply that verdict. Rejected or cancelled
polls retain identity, while terminal completion, lost sessions, and successful cleanup retire it. Code or unknown
mutations, uncompleted/rejected checks, and commands with launch context that command-only replay cannot preserve
(including directory aliases, environment, shell/login, and sandbox overrides) fall back to workspace detection.
The same resolver drives manual resume, in-turn verification, and cross-turn recovery. When the directive budget is
exhausted, the harness runs that verifier itself once per turn through the normal tool pipeline (admission, permissions,
budget, and gate accounting identical to a model-run verifier; kill-switch
`[agent.harness.verification].auto_execute = false`): exit 0 clears the gate and the turn continues, a non-zero exit
grants the fix-up window with the failure in history, and a denied/unresolvable command falls through to the manual
handoff. A completion claim ("done", "complete", "all tests pass") while pending skips the directive rounds and jumps
straight to harness verification — asserting success without evidence is the moment that needs evidence most. Tool-free
recovery synthesis bypasses verification accounting entirely (its texts cannot verify by design; recovery budgets and
the generic cap, which still refuses unverified completion, govern it). Consecutive harness failures escalate: after
`[agent.harness.verification].max_consecutive_failures` (default 3) the harness stops executing and writes a handoff
carrying the failing command and its output tail. If the turn still blocks on verification, the session loop schedules
up to the configured cross-turn recovery turns (default 2; skipped once escalated) as system directive + queued
follow-up with no blocked handoff and input staying enabled, before writing `.vtcode/tasks/current_blocked.md` and
requiring manual `continue`. Tracker progress restores the verification turn budget without clearing the failure
escalation counter, so long-running work that keeps completing tracker steps gets fresh bounded recovery for new edits
while a never-passing suite still escalates. The exhausted handoff names the `attempt/max` recovery count and the exact
verifier to re-run standalone, and the transcript banner leads with that verifier-first step instead of the generic
`continue` nudge. A user-typed `continue` after a verification stall resumes verifier-first with the detected project
command instead of the generic conclude-oriented recovery; stalled follow-up treats a stall reason naming the pending
gate as verification-stalled even when the snapshot was lost across compaction or model switch. A context-capacity
response explains that bounded compaction could not reduce the request, retains completed tool outputs, and directs the
operator to resume after reducing context or switching models. Other blocked reasons use a generic retry handoff.
Existing recovery text is reused when it was already published, so the assistant item is never duplicated.

A lost verification result must not deadlock the anti-blind gate. While the checkpoint is pending, a verifier-level
`Failure`/`Timeout` (for example, the exec session ended before the verifier's output was captured, reported by a
`write_stdin` or non-run `unified_exec` session follow-up as a missing session) grants the same bounded fix-up window
as a genuine failed verifier and surfaces a "Verification result lost" directive; the gate still only clears on a
successful standalone verifier re-run. Pure `head`/`tail` truncator pipelines are elided at execution into the
standalone verifier (capped via `max_output_tokens`), so their exit status is the verifier's own and a success clears
the gate like any standalone run. Static pipelines with independently read-only filters instead preserve filtering and
enable fail-closed `pipefail`; only terminal exit 0 clears the gate, and a non-zero exit grants the existing bounded
repair window. All admission, permission, command safety, and execution budgets remain enforced. Remaining non-
rewritable sequences (such as `;` joins) queue a one-shot "piped verifier did not clear the gate" directive, because
the pipeline's exit status belongs to the tail command and the model would otherwise read the silence as verified. The
`turn.blocked` event also populates `last_tool`, `consecutive_cap`, and `total_cap` from the blocked-tool-call fuse
when it tripped, and transcript block reasons are truncated (~600 chars) with a pointer to the handoff file, which
retains the full reason.

Loop-family and repeated-shell keys retain a readable prefix plus a digest of the full normalized value when it
exceeds the prefix limit. Commands, paths, and search patterns that differ only after that limit must remain distinct;
genuine repeats still advance the same streak. These keys control loop detection, not execution authorization.

In the headless runner, progress does not count toward a loop limit. An edit that changes files in a way not made before
is not counted; failed edits and undo/redo cycles are, and the sixth ends tool use. A repeated tracker update is
answered by the tracker and only its sixth repeat stops the run. At seven consecutive read-only calls the runner pauses
reading: those calls are answered without running until the agent edits a file or runs a command, and the third response
in a row that keeps reading is a hard stop. The runner also allows 30 read-only calls in total since the last new edit.
The thirtieth pauses reading in the same way, except that only a new edit refills the budget; commands still run. A read
that repeats the one before it, or the fourth in a row on one file with nothing new in it, is also answered without
running and counts toward the same three responses. Subagents keep the immediate stops at five reads in a row and 20 in
total, which their instructions announce. A limit set explicitly for a tool still counts every call.

When a model request fails for a transient reason (timeout, dropped stream, rate limit, 5xx), the headless runner waits
and sends the same request again, up to `agent.max_task_retries` times. The conversation is kept and the task is never
restarted, because its edits are already in the workspace. When the retries run out, the run fails. A stop signal ends
the wait. Planning turns keep their own request allowance instead.

In the headless/subagent runner, the first hard loop stop grants one tool-free synthesis turn (`tool_choice: none`)
so the run reports what it found; the run then ends `loop_detected` with that answer as its final agent message. A
second hard stop ends immediately. Delegated subagents always run single-agent orchestration: the parent owns the
plan and the workspace task artifacts. The exec runner's internal `analyze/change/verify` scaffold treats `verify` as
harness-owned, so a completion candidate is accepted (or verified) without the model updating that step, and a
successful run publishes the model's closing answer rather than the run report.

Recognized planning/security preflight denials return `retryable: false` with policy guidance even at the denial
circuit limit. Correctable arguments retain their bounded recovery allowance; policy denials cannot initiate schema
repair or replenish that allowance. Permitted alternatives still pass normal admission.

The assistant text-response safety cap distinguishes finished work from a stalled loop. When the cap fires after the
harness promoted the latest commentary to a final answer and the anti-blind checkpoint is clear (and planning is not
active), the turn ends `Completed` — the model had concluded and the loop merely re-prompted past its answer. The cap
ends `Blocked` only when no final answer could be preserved or the verification gate is still pending.

The fork/branch history builder (`build_summarized_fork_history`) deliberately omits the continuity tail and produces a
minimal resume artifact (envelope + summary + retained users only).

### Long-running command waits and durable steering

`write_stdin` and `unified_exec` accept an explicit `action: "wait"`. A wait blocks until the process exits or its
requested deadline expires, then returns one bounded result. A deadline does not terminate an in-progress process; the
returned session ID is reusable for a later wait. Wait time is excluded from the ordinary per-turn harness wall-clock
budget, while cancellation, shutdown, safety policy, and the configured long-running-command ceiling remain active.
The per-turn tool wall-clock budget accumulates time in tool execution, counting a parallel group once; time waiting for
model responses is not charged. Explicit input and command waits are excluded from that accumulation.
Setting `agent.harness.max_tool_wall_clock_secs` to `0` disables this per-turn limit.

Non-draining inspection returns the latest bounded output snapshot. A sliding head/tail preview, including a same-length
update or a reset after another reader drains output, replaces the previous snapshot. Draining waits append new chunks.

Missing sessions fail promptly, including during output inspection; they are not successful empty captures. Typed lookup
errors preserve the distinction from permission or process failures and carry deterministic recovery guidance. Reuse the
original response or recorded completion output before considering a fresh command; an absent handle alone does not
establish execution failure.

Managed background subprocess completion and user-launched background exec completion are delivered independently of
that explicit wait. The controller persists managed terminal state before publishing its bounded payload; the raw exec
watcher publishes the user-session terminal signal after confirmed exit. The run loop can therefore trust the status and
exit code without a manual poll. It drains these events only at a safe boundary: active turns defer them, queued user
input takes precedence, and an idle loop schedules at most one follow-up reasoning turn. Direct commands update state
and transcript without creating an unrelated autonomous turn. The canonical `ThreadEvent` item is
`background_subprocess_completed` (event schema 0.16.0).

A foreground `exec_command` / `unified_exec` run that yields at its `yield_time_ms` with no exit code is handed to the
same watcher under **detached observation**. This applies to every yielded command, not only `background: true` runs:
the watcher keeps observing the live child, publishes coalesced *non-draining* progress snapshots (never consuming
bytes a later `write_stdin` poll or wait still owns), and publishes one terminal completion with the bounded, redacted
output tail and available spool path after confirmed exit. The handoff is race-safe and at-most-once: a child that exits
between the yield loop returning and the flag flip is published immediately by the handoff itself, and the watcher's
at-most-once guard drops the duplicate. Synchronous commands that exit inside the wait loop never enter detached
observation, so they do not emit a background-style completion. A detached foreground completion whose session was
already settled by an explicit `write_stdin` is suppressed at the run-loop boundary to avoid a duplicate notice; an
unobserved one updates the original command card and prints a concise status line without scheduling an autonomous
reasoning turn when the run was user-directed.

When a turn ends while a foreground `run-*` exec session is still running, the next turn start injects a bounded resume
hint (`Exec session resume:`, at most 4 sessions newest first, per-command display truncated to 160 bytes,
single-session hint under 1 KiB) with a pre-filled
`write_stdin {"session_id", "action": "wait", "wait_timeout_seconds": 600}`. The hint flows through the same turn loop
for normal next-turn and session restore/resume, so a compacted session needs zero identity reconstruction.
Explicit `wait` time is excluded from the per-turn wall-clock budget. Turn-end
`SnapshotTurnDiagnostics.in_progress_exec_sessions` and `turn.completed.in_progress_exec_sessions` (schema 0.16.0,
bounded to 4) record all live ids, including retained background sessions; the resume hint uses the foreground subset.
See invariant #22 in `docs/harness/architectural_invariants.md` and the agent-facing settle shape in
`docs/harness/agent_legibility_guide.md`.

Session input is policy-checked: each submitted line is evaluated against the same PTY deny list that guards session
creation, so a denied interactive program cannot be launched by typing into an already-running session. The
`unified_exec` `action: "code"` path is likewise subject to the command policy through its interpreter program
(`python3`/`node`); it cannot bypass a policy that excludes those programs.

Command responses never expose unbounded accumulated `raw_output`. They return a bounded preview plus total bytes,
truncation state, exit state, and a spool path when the output file is available. `spool_complete` is false while an
active session is still writing and the path is a readable partial snapshot. When an exited session is still draining,
the path is withheld and `spool_pending` is set until a later wait completes the output spool. Producer-marked spooled
command responses reuse the command preview policy and cap the model-visible preview at the smaller of the requested
budget and 6 KiB. Inspection commands preserve head and tail context; verification and mutation commands preserve the
tail. The complete spool, byte counts, reference metadata, and failure or recovery diagnostics remain available without
reopening the spool while the response is constructed. Completed references carry `spool_state = "completed"`,
`spooled_bytes`, and `spool_sha256`; consumers validate all three against a descriptor-relative, no-follow open before
replay. Pending live spools are append-only and may be read only through the bounded, explicitly unverified pending
path. Legacy references without integrity metadata remain deserializable but are not replayable as completed output.

Independent read-only calls may fan out after hook rewrites, argument-aware intent classification, command hardening,
and preflight all succeed. Direct file/search reads and simple allow-listed inspection commands are eligible. Identical
semantic calls, mutations, compound or dynamic shell commands, PTY/session actions, polling, and stdin writes remain
sequential. Both runloops honor `max_parallel_tool_calls` and trace the configured limit, admitted calls, group count,
parallel-group count, and maximum group size.

Provider-visible tool previews are bounded independently for each result. The registry respects the requested output
token limit, capped at 64 KiB for execution or 96 KiB for planning; the provider-history boundary applies the same
fallback ceiling. Large output remains in the spool and current-session viewer, with a bounded preview and
outcome/control metadata. Targeted reads, spool pages, and verifier diagnostics remain visible regardless of prior
output volume. History compaction controls accumulated context; preview size never blocks inspections or forces a
tool-free synthesis pass. Legacy `preview_budget_exhausted` markers remain readable for diagnostics but do not change
current tool availability. Replacing a result does not double-count truncation diagnostics.

Blocker live pointers are cleared only by the session that created them; archived blocker files remain self-contained,
append a durable resolution marker before pointer cleanup, and do not claim ownership of the workspace-global task
tracker. An ordinary user exit after a completed non-fallback turn is reported as successful thread completion; an exit
that terminates active work remains cancellation. Starting a new session also preserves the last turn's blocked,
aborted, fallback, or cancelled outcome instead of reporting success for unconfirmed work. A failed approved-plan
summary remains a failure even when its final response is substantive. A thread budget limit takes precedence over both
the last turn outcome and a clean exit.

After the wall-clock budget is exhausted, compact rejection stubs direct the model to synthesize from
existing evidence. They do not suggest another tool or narrower scope; the batch still receives exactly one synthesis
directive and the existing tool-free recovery pass.

Turn-balancer recovery resets navigation/repetition evidence only. It preserves the anti-blind mutation count,
`verification_pending`, and any failed-verifier fix allowance; only a truthful successful verifier (including a validated
pipefail pipeline) clears that checkpoint.

Workspace-aware tool responses and execution summaries render paths inside the active workspace relative to that
workspace (for example, `.vtcode/tasks/current_task.md`). Paths outside the workspace keep their absolute form so
diagnostics do not hide external locations. The same display rule is used for generated planning artifacts and handles
canonical workspace paths reached through symlinks; planning lifecycle events reuse the same display value, and it does
not change the path used for I/O.

Steering follow-ups are persisted as UUID-tagged intents with provenance: genuine steering input is `user_input`, while
harness continuations and recovery prompts are `synthetic`. Provenance survives mid-turn and turn-boundary application,
resume recovery, and envelope recovery; intents written before provenance existed default to `user_input`. The schema-v3
session envelope keeps at most 16 pending intents and a 64-ID applied window. Recovery replays only pending IDs absent
from both the applied window and tagged history. `FollowUpInput` now carries a `FollowUpSteer` with an optional one-shot
receipt; the runtime resolves it with exactly one terminal outcome (`Accepted` with the intent id, or `Rejected` with a
reason) at the single authoritative admission point. A steer is admitted only when the turn is open, cancellation does
not take precedence, and the follow-up queue has room; closing admission is atomic with the final steering drain, and
late arrivals are rejected rather than stranded. `Accepted` confirms in-memory admission; durable capture still occurs
at the next steering/history checkpoint. The unified runloop pumps live steering during registry tool
validation/execution and primary provider dispatch waits: follow-up receipts resolve promptly, while
pause/resume/stop controls are deferred in arrival order to the next safe boundary so the in-flight operation is
not cancelled or rewound.
Mid-turn intents are admitted as steering arrives, then enter live history at the next turn-loop iteration boundary
(after the current tool-call batch). The final-response boundary applies the same drain before plan approval or normal
completion. Both are acknowledged only after the post-turn history checkpoint succeeds. A steered message attaches the
images it names, as an ordinary prompt does, and its `interjected` event records the image count. If the selected model
does not accept images, the message stays text and the transcript says so. Stopping the
turn also stops waiting for an image; the message is then kept as text. The same applies to a steer that misses its turn
and starts the next one.

Tracker `verify` items are commands the harness may run itself. Text that reads as a sentence stays visible in the
tracker, but never becomes a required check and never reaches a shell. Dropping it verifies nothing: changed code still
needs a passing check. Ambiguous text, such as a tool that is not installed, stays required.
A trailing remark in parentheses, such as `cargo check (passed)`, is dropped and the command before it stays required.
Parentheses that can be a subshell, for example on a new line or after `time -p`, stay part of the command.

## Budget and Limits

`agent.harness.max_budget_usd` is the shared budget setting for interactive and exec sessions.

- VT Code estimates cost from aggregate usage via `ModelResolver::estimate_cost`.
- If pricing metadata is unavailable for the active model, VT Code does not enforce the budget.
- In that case `total_cost_usd` stays `null` and VT Code emits one warning.

Turn limits still surface through `thread.completed.subtype = "error_max_turns"`.

A headless run with a limit of ten turns or more tells the model once when five turns are left: finish the remaining
work, check changed code once if it has no passing check yet, and then answer. Planning turns do not get this note.

A headless run also ends on the first finished answer after every step of the adopted task tracker is complete. The
answer needs no fixed completion phrase, but a question, a report of open work, or an announcement of more work does not
count. The verification and evaluator gates still decide whether the run succeeded.

## Hooks

VT Code now supports `hooks.lifecycle.pre_compact`.

`pre_compact` runs before VT Code records a compaction boundary. Its payload includes:

- `session_id`
- `cwd`
- `hook_event_name = "PreCompact"`
- `trigger`
- `mode`
- `original_message_count`
- `compacted_message_count`
- `history_artifact_path`
- `transcript_path`

`session_start` with source `compact` remains supported for compatibility, but `pre_compact` is the first-class hook for
compaction-aware automation.

## Orient Phase

Every session should begin by gathering orientation context from external artifacts. This follows the long-running
harness pattern: the agent reads the progress ledger, harness artifacts, loop memory, and git log to understand the
current state before acting.

The orient phase produces an `OrientationContext` (see `crates/codegen/vtcode-core/src/core/agent/bootstrap.rs`) that
includes:

- Progress ledger summary (goal, completion ratio, confidence, stall status)
- Harness artifact summaries (spec, contract, sprint contract, evaluation, outcome verification)
- Recent git log (last 5 commits)
- Loop memory notes and decisions from previous iterations
- Handoff context from a previous agent, if any

This context is injected as a `[Orientation Context]` section in the system prompt, using summaries and references
rather than full content to keep the context lean.

## Handoff Protocol

When one agent hands off to another, it produces a `HandoffRequest` (see
`crates/codegen/vtcode-core/src/core/agent/handoff.rs`) that includes:

- **State summary**: what was accomplished, what remains
- **Boundary status**: explicit list of features/deliverables with Done/InProgress/NotStarted/Blocked status
- **Modified files**: files changed in this session
- **Test results**: last test run outcome with actual output
- **Open decisions**: unresolved questions for the next agent
- **Known issues**: bugs, limitations, tech debt the next agent should know
- **Next actions**: recommended next steps
- **Task context**: the original task description

The handoff prompt is rendered as a structured markdown section that the next agent can parse without re-exploring the
codebase. This prevents the "inheriting a collaborator's mess" problem: the boundary status makes explicit what is done
vs. what was left incomplete.

## Related Controls

These VT Code settings line up with common agent-loop controls:

- Tool allow and deny rules: `[permissions].allow`, `[permissions].deny`, tool policy config
- Permission policy: workspace trust, human-in-the-loop settings, granular agent rules, and full automation allow-lists
- Effort: provider/model reasoning settings
- Tool discovery: MCP and tool catalog flows
- Resume and fork continuity: session archives, thread bootstrap, and compaction envelopes

## Context Reset

Context reset is a context engineering technique **distinct from compaction**. While compaction preserves conversational
continuity within the same task, context reset deliberately discards conversation history so a fresh agent can reorient
from durable artifacts only.

### When It Triggers

Configured via `agent.harness.context_reset_mode`:

| Mode            | Trigger                                                   | Use Case                                      |
| --------------- | --------------------------------------------------------- | --------------------------------------------- |
| `off` (default) | Never                                                     | Normal operation                              |
| `on_stall`      | `context_reset_stall_threshold` consecutive stalled turns | Long-horizon tasks where the agent gets stuck |
| `on_compaction` | After every auto-compaction                               | Clear noise accumulated before compaction     |

### What Happens

When a reset triggers:

1. A versioned private transition manifest is atomically written to `.vtcode/tasks/current_transition.json`. It records
   thread/turn identity, transition kind, local trigger metadata, checkpoint paths, and references to the existing
   compaction/reset events. Legacy `current_context_reset.md` files remain readable and are migrated in memory.
2. The next session starts with **only** `OrientationContext` — no conversation history is carried forward.
3. The orient phase reads the manifest and prepends a `### Context Reset` banner: "This session starts from a clean
   context. Reorient from the artifacts below."
4. The manifest is consumed only after orientation and reset application both succeed. Parse or orientation failure
   leaves it intact for retry.

The public `context.reset` event keeps its existing schema. Stall/compaction resets use the public `Unknown` trigger
while the real local trigger remains in the private manifest; compaction and reset therefore retain distinct semantics.

### Artifacts That Survive a Reset

All durable artifacts persist across a reset:

- Progress ledger (`crates/codegen/vtcode-memory/src/progress.rs`)
- Harness artifacts (spec, contract, feature list, evaluation, sprint contract)
- Loop memory (notes, decisions)
- Git log and working tree state
- Compaction summary

The comparison with compaction is summarised in [Context Reset](#context-reset).

## Loop Engineering Additions

The subagent layer now supports loop-engineering primitives:

- **Worktree isolation**: set `isolation = "worktree"` on an agent spec to run the child in a git worktree under
  `.vtcode/worktrees/`. The child's file mutations stay in its own working tree until explicitly merged.
- **Worktree reconciliation**: before a child's worktree is merged, `HeuristicDiffVerifier` checks its diff with fixed
  rules and can reject it. No verifier sub-agent runs.
- **Loop run state**: `crates/codegen/vtcode-core/src/loop_state.rs` persists step index, cumulative cost, and status to
  `.vtcode/state/loop-<id>.json` so a scheduler can resume across invocations.
- **Loop memory**: `crates/codegen/vtcode-core/src/loop_memory.rs` provides an append-only store for agent notes and
  decisions in `.vtcode/state/notes.md` and `decisions.md`.
- **Cost guardrails**: `CostBudget` in `loop_state.rs` tracks token/cost/step limits and reports `BudgetStatus`
  (Ok/TokenLimitReached/CostLimitReached/StepLimitReached).

See [Loop Engineering](../loop-engineering.md) for the full design.

## Completion and recovery quick reference

| Observed state | Runtime behavior |
| --- | --- |
| Current-generation local checks pass | Reuse the evidence and accept the final answer once. |
| Remote evidence unavailable | Disclose the limitation; a build does not prove remote rendering. |
| Rate-limited fetch origin | At most two attempts per user request; wait at most five seconds within deadline. |
| Tool policy denies execution | Stop immediately; never suggest Python or shell bypasses. |
| Exec terminal result already returned | Retain canonical/UI completion, suppress autonomous continuation. |
| Unobserved background result | Deliver to active work through existing continuation handling. |
| Required local check still missing | Preserve bounded recovery, then blocked handoff if exhausted. |
| Internal continuation | Retain request budgets, original goal, and existing few-shot examples. |

See [completion verification](../development/completion-verification.md) for evidence,
approval, timer-accounting, and retry boundaries.
