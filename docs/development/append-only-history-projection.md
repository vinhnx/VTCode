# Append-Only Request History: Design Note

Status: proposed, not implemented. Owner review required before code changes.

## Problem

Claude models with preserved thinking (Sonnet 5.5, Haiku 5.5, Opus 5.5, Fable 5.1/5.2) bind every replayed thinking
block to the exact `system`, `tools`, and message prefix that produced it. Any request-side change to a message the
model already answered invalidates that block and every later one. With
`provider.anthropic.thinking_prefix_mismatch_behavior = "drop_block"` (the default) the API drops them and VT Code logs
one warning per distinct edit; with `"error"` the request fails. The prompt cache loses the same prefix either way.

Two request projections in `request_builder/history_projection.rs` still rewrite answered history:

| Projection | What changes after the model answered | Trigger |
| --- | --- | --- |
| Execution handoff dedup | Older `Execution handoff is active.` copies are removed; all copies are removed once execution ends or planning resumes | A second approved-plan handoff; leaving execution mode |
| Verifier-wait compaction (`compact_verifier_waits`) | Once three or more same-session harness wait batches exist, middle batches are removed and the latest result gains `harness_waits_omitted` / `prior_harness_wait_output` | Every additional wait batch |

Already fixed: tracker list dedup, expired recovery restrictions (`clear_at` on turn-scoped routes), and the tool-free
recovery directive (persisted with `clear_at`). Still request-only: the planning-recovery retained context (latest
request, evidence, draft) appended before the recovery directive.

## Proposal: a sealed-prefix watermark

Add one invariant instead of per-projection special cases: the request builder records `sealed_len`, the number of
canonical history messages included in the last request the provider answered. Request projections may rewrite or
drop only messages at index `>= sealed_len`; everything before it replays exactly as last sent.

- Stored on the turn/session context next to `working_history`, advanced after a successful response is appended, reset
  on compaction (a compaction boundary starts a new prefix) and on provider/model switch (blocks are dropped as
  `model_binding_mismatch` anyway).
- Enforced in one place: `project_runtime_history` receives `sealed_len` and applies its rewrites to
  `messages[sealed_len..]` only. A `debug_assert` compares the sealed prefix before and after projection.
- Applied on every route. Routes without preserved thinking lose nothing they rely on, and the prompt cache gains the
  same stability.

### Execution handoff

- Keep every sent handoff copy in place. A new handoff appends; the newest copy already states that earlier
  tool-disabled messages no longer apply, so the latest instruction wins without deletion.
- When execution ends or planning resumes, append one short system notice
  ("Execution handoff ended; follow the current mode's instructions") instead of removing the copies.
- Unsent copies (index `>= sealed_len`) keep today's dedup, so a burst of handoffs before one request still collapses.

### Verifier waits

- Compact only batches that are all unsealed. Waits accumulated between two model requests still collapse into one
  result; batches the model has seen stay verbatim.
- Token cost: a long verification that spans many model requests keeps one wait result per request instead of one
  summarized result. Each kept result is already bounded (`VERIFIER_WAIT_OUTPUT_BYTES` caps the merged tail at 16 KiB,
  and `output_truncated` batches are never compacted). Local tool-result clearing and compaction still bound total
  growth.

### Planning-recovery retained context

Persist the retained request/evidence/draft messages once, immediately before the persisted recovery directive, on
turn-scoped routes (same rule as the directive). They are assistant-role commentary today, and three readers of
canonical history would misread them if persisted as-is:

- `promote_latest_commentary_to_final` (`turn_loop/responses.rs`) promotes the latest commentary message to the
  final answer when the anti-runaway cap ends a turn, so a retained draft could become the user-visible answer.
- `close_research` re-scans assistant messages through `retain_draft` and `retain_evidence`
  (`planning_workflow/recovery_state.rs`), so persisted retained messages would be ingested again.
- The retained draft embeds a `<proposed_plan>` block inside an ordinary assistant message.
- Transcript restore (`desktop_server/restore.rs`, CLI resume) replays persisted commentary, so users would see
  "Retained planning draft..." entries after a restart.

Current prefix break: on turn-scoped routes the directive is persisted but the retained messages are request-only and
appended before it. On the next request they reappear after the persisted directive and the answer that followed it,
so the recovery answer's thinking block loses its prefix. The evidence message is also rebuilt whenever evidence
changes, so a persisted form needs append-only updates (a new message per change, never an edit).

Prerequisite: a typed marker for harness-retained context that these readers skip, with a regression test for each
reader. `MessageMetadata::harness_notice` (source `synthetic`, `is_synthetic()`) already exists but no history reader
checks it yet. Persisting before every reader honors the marker is unsafe.

## Behavior changes

- Models see older handoff copies plus an end notice instead of a single current copy. The copies are identical text,
  so this is a token cost, not a semantic change.
- Verifier-wait histories grow by at most one bounded result per model request during long verifications.
- No change to canonical history semantics, session archives, or `ThreadEvent`.

## Test plan

- `project_runtime_history`: for every projection, project `history[..n]`, append messages, project again, and assert
  the first `sealed_len` messages are byte-identical (`tracker_dedup_never_rewrites_a_result_already_sent` pattern).
- Handoff: two handoffs across turns keep both copies; leaving execution appends exactly one end notice.
- Verifier waits: five waits with a model request after the second keep batches 1-2 verbatim and compact 3-5.
- `sealed_len` resets on compaction and provider switch; a debug assertion fires if a projection edits the sealed
  prefix.
- Live check: a multi-turn Sonnet 5.5 session with recovery, handoff, and long verification logs no
  `prefix_binding_mismatch` entries in `input_transformations`.

## Open questions

1. Should the handoff end notice be turn-scoped (`clear_at`) on routes that support it? Recommended: no; handoff
   state spans turns.
2. Is the extra verifier-wait context acceptable, or should sealed wait results be cleared by the existing local
   tool-result clearing instead? Recommended: rely on clearing; it already trades thinking for context deliberately.
