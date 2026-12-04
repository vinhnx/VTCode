# Append-Only Request History: Design Note

Status: sealed prefix, handoff, and verifier-wait changes implemented. Planning-recovery retained context is still
request-only (see below).

## Problem

Claude models with preserved thinking (Sonnet 5.5, Haiku 5.5, Opus 5.5, Fable 5.1/5.2) bind every replayed thinking
block to the exact `system`, `tools`, and message prefix that produced it. Any request-side change to a message the
model already answered invalidates that block and every later one. With
`provider.anthropic.thinking_prefix_mismatch_behavior = "drop_block"` (the default) the API drops them and VT Code logs
one warning per distinct edit; with `"error"` the request fails. The prompt cache loses the same prefix either way.

Two request projections in `request_builder/history_projection.rs` used to rewrite answered history: execution handoff
dedup (older `Execution handoff is active.` copies removed, all removed once execution ended) and verifier-wait
compaction (middle batches removed and the latest result rewritten as more waits arrived).

Also fixed earlier: tracker list dedup, expired recovery restrictions (`clear_at` on turn-scoped routes), and the
tool-free recovery directive (persisted with `clear_at`). Still request-only: the planning-recovery retained context
(latest request, evidence, draft) appended before the recovery directive.

## Design: a sealed request prefix

A raw index watermark is not enough: the model saw the *projected* form of the sealed messages (compacted waits,
collapsed handoffs), so sealed messages must replay as projected, not as raw history.

`SealedRequestPrefix` (`src/agent/runloop/unified/state/sealed_prefix.rs`, held in `SessionStats`) stores the projected
history last sent and a SHA-256 digest of the canonical (pre-projection) messages it came from. Each request:

1. Digests the canonical history. If the stored canonical length is a prefix and its digest matches, the stored
   projection is reused verbatim and only the appended tail is projected (`project_unsealed_tail`).
2. Otherwise (compaction, rewind, history repair, a route change that rescopes restrictions) the whole history is
   projected again. No compaction or model-switch hook is needed; the digest detects every prefix change.
3. Runs `retire_expired_controls` over the whole view for expiries the provider cannot apply, then seals the result.

The seal advances when the request is built, not when it is answered: a failed request seals a prefix the model never
saw, which only skips some compaction. Memory cost is one extra copy of the projected history per session.

Exceptions that still edit the sealed view: on routes without native turn-scoped system messages, restrictions sent
before the latest user message are removed (those routes do not preserve thinking), and the rejected-plan directive is
removed once planning ends on every route. A stale tool-free instruction during execution costs more than the thinking
it invalidates.

### Execution handoff

- Sent handoff copies stay in place. A new handoff appends; the newest copy already states that earlier
  tool-disabled messages no longer apply, so the latest instruction wins without deletion.
- When execution ends or planning resumes, the request builder persists one `EXECUTION_HANDOFF_ENDED_NOTICE` in
  canonical history (`needs_execution_handoff_end_notice`) instead of removing the copies.
- Unsent copies keep the old dedup, so a burst of handoffs before one request still collapses.

### Verifier waits

- Only unsent batches are compacted: a run starts fresh in the tail. Waits accumulated between two model requests
  still collapse into one result; batches the model has seen stay verbatim.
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

- Models see older handoff copies plus an end notice instead of a single current copy. The newest copy and the notice
  state which instruction applies, so this is a token cost, not a semantic change.
- Verifier-wait histories grow by at most one bounded result per model request during long verifications.
- Canonical history gains one system end notice per finished handoff; it is not turn-scoped, so session restore shows
  it like other harness system messages. No `ThreadEvent` change.

## Tests

- `state::sealed_prefix::tests`: reuse is byte-identical, a changed or shorter prefix projects in full, and `finish`
  output is what gets sealed.
- `history_projection::tests::every_projection_keeps_each_sent_request_as_a_prefix_of_the_next`: tracker lists,
  handoffs, a growing verifier run, and an expiring restriction across twelve requests; each request starts with the
  previous one. It fails when reuse is disabled.
- Handoff copies across requests, the end notice (exactly once per handoff, never expired as a restriction), sealed
  verifier waits, and compaction reset each have a focused test.
- Live check still pending: a multi-turn Sonnet 5.5 session with recovery, handoff, and long verification should log no
  `prefix_binding_mismatch` entries in `input_transformations`.

## Decisions

1. Handoff end notice scope: not turn-scoped, because handoff state spans turns.
2. Extra verifier-wait context: bounded by local tool-result clearing and compaction, which already trade thinking
   for context deliberately.
