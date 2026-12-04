# Append-Only Request History: Design Note

Status: implemented (sealed prefix, handoff, verifier waits, planning-recovery retained context).

## Problem

Claude models with preserved thinking (Sonnet 5.5, Haiku 5.5, Opus 5.5, Fable 5.1/5.2) bind every replayed thinking
block to the exact `system`, `tools`, and message prefix that produced it. Any request-side change to a message the
model already answered invalidates that block and every later one. With
`provider.anthropic.thinking_prefix_mismatch_behavior = "drop_block"` (the default) the API drops them and VT Code logs
one warning per distinct edit; with `"error"` the request fails. The prompt cache loses the same prefix either way.

Two request projections in `request_builder/history_projection.rs` used to rewrite answered history: execution handoff
dedup (older `Execution handoff is active.` copies removed, all removed once execution ended) and verifier-wait
compaction (middle batches removed and the latest result rewritten as more waits arrived).

Also fixed: tracker list dedup, expired recovery restrictions (`clear_at` on turn-scoped routes), the tool-free
recovery directive (persisted with `clear_at`), and the planning-recovery retained context (below), which used to be
request-only and moved behind the persisted directive on the next request.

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

Known limit: any change to a sealed canonical message (content, `phase`, or `metadata`) falls back to a full
re-projection, which can compact verifier waits that were sent across requests and, outside execution, drop sent
handoff copies. That matches the behavior before the seal. Known triggers are rare: the text-response cap promoting a
sent commentary message to the final answer, and a rejected plan draft appended to an earlier assistant message.
`phase` is part of the digest because Responses routes send it.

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

On turn-scoped routes during a tool-free pass, the retained request, evidence, and draft messages and the
`Planning recovery: research is closed.` directive are persisted once, in request order, before the persisted recovery
directive. Other routes keep them request-only. Each is appended only when its text is not already in the request, so
a changed evidence set or validation report adds a new message instead of editing the old one.

Retained messages stay assistant-role commentary, so untrusted evidence never gains system authority, and carry
synthetic metadata (`recovery_state::retained_context_message`). `is_harness_retained_context` (assistant role plus
synthetic metadata; no other path writes that combination) is honored by every reader that treats assistant messages
as model output:

- `promote_latest_commentary_to_final` and `latest_final_assistant_response` (`turn_loop/responses.rs`).
- `close_research` draft retention (`planning_workflow/recovery_state.rs`).
- `has_plan_in_history` in post-tool recovery, plan-intent detection, the memory prompt, `/copy`, and turn
  notifications.
- `push_assistant_message` and `append_to_last_assistant_message`, which would otherwise overwrite or extend the
  retained message, and normalization's consecutive-assistant merge.
- Desktop restore and CLI resume, which hide it.

`clear_stale_recovery_directives_for_execution` keeps persisted `clear_at` directives: the provider already expired
them at the execution user message, and deleting one would rewrite a sent prefix. On a route without native
turn-scoped messages (for example after a model switch), `retire_expired_controls` removes such a restriction once a
later user message exists, so it never reaches that route as a plain system instruction.

Evidence is appended as a delta: each evidence message holds only items not already in the request.

Retained messages stay in canonical history after planning ends, labeled context-only and never approval, until
compaction summarizes them.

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
