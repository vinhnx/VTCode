---
name: audit-session
description: Audit a VT Code session archive for outcome, duplication, waste, failures, and context cost. Use when the user asks to audit a session by path or id.
---

# Audit Session

Audit one VT Code session directory (default root `.vtcode/sessions/`). Report what happened, whether it succeeded, and
where tool calls, context, or time were wasted.

## Layout

A session directory contains `manifest.json` (id, turns, event count, status), `events.jsonl` (the full trace, one JSON
object per line), `goal/goal.json`, `index/turns.json` (per-turn offsets and event counts), and
`derived/atif-trajectory.jsonl` (ATIF v2.0 NDJSON; condensed user/agent steps; legacy sessions may hold `derived/atif-trajectory.json`).

## Event shape (read this before parsing)

- Each line is `{"schema_version": ..., "event": {"type": ..., "item": {...}}}`. The outer `type` is a lifecycle event
  (`item.started`, `item.updated`, `item.completed`, `turn.started`, `turn.completed`, `turn.failed`, `turn.blocked`,
  `interjected`, `thread.completed`, ...). The inner `item.type` is the payload kind (`tool_invocation`, `tool_output`,
  `agent_message`, `harness`, `file_change`, `reasoning`).
- `tool_output` is chunked: many `item.updated` rows plus one final `item.completed` per call. Deduplicate by
  `item.call_id` and read completion state only from `item.completed` rows.
- Tool identity lives on the invocation: `item.tool_name` plus `item.arguments` (`exec_command` uses `command`/`cmd`).
  Correlate outputs back via `call_id`.
- `harness` items with `event: tool_latency_recorded` carry `duration_ms` per call. `reasoning` items with a
  `diagnostic` object carry `severity`/`code`/`agent_details`.
- `file_change` items list `changes[].path`. User prompts arrive as `interjected` text and `turn.started` goals. The
  final verdict is `thread.completed` (`subtype`, `result`).

## Acceptance criteria

Base the audit on the census script — `python3 scripts/audit_session.py <session_dir>` — rather than
hand-rolled parsing: it encodes the join rules above (dedupe by `call_id`, merged `exec_command`+`write_stdin`
double-reports) and prints scope, census, turn flow, failure ledger, duplication, context cost, and per-tool
latency. If its output disagrees with a spot check against the trace, fix the script, not the reading.

The report covers, with counts:

- Scope and census: turns, status, goal objective, per-turn sizes (`manifest.json`, `goal/goal.json`,
  `index/turns.json`); event/item types, invocations per `tool_name`, harness events, diagnostic codes.
- Outcome: user prompts, `turn.failed`/`turn.blocked` messages, and the `thread.completed` result, with the
  claimed outcome confirmed or challenged against evidence.
- Failure ledger: `item.completed` outputs with `status: failed` and their commands (the authoritative signal).
- Duplication: exact `exec_command` repeats (whitespace-normalized), per-file re-reads and overlapping windows,
  distinguishing back-to-back loops from spread-out re-verification.
- Context cost: summed `usage` tokens, per-turn growth, and the dominant driver.
- Corroboration: decisive claims (commits, test results, file states) checked by an independent route such as
  `git log`, re-running the exact command, or the worktree.

## Pitfalls (all observed in real audits)

- Never grep output text for `exit_code`/`error` to find failures: printed source code contains those strings. Use
  `status: failed` on completed outputs.
- Background runs double-report: one logical failure appears as both an `exec_command` and a `write_stdin` wait output.
  Count unique runs, not rows.
- Streaming providers leave `arguments` off the `item.started` row; read them from the later rows of the same `id`.
  Only invocations with no `arguments` on any row are harness-redacted retries (typically per-file-path cap blocks), not
  empty calls; their outputs carry the real error.
- Subagents archive to sibling `<session>-agent-*` directories. Audit those too: a child that died on a provider error
  shows up in the parent only as a `failed` delegated-agent status.
- `turn.failed` includes user cancels and the pre-block state; read the message before calling it a defect.
- `exec_command completed in ~30000ms` is the foreground yield window before a `write_stdin` wait, not a timeout.
- Spool files under `.vtcode/context/tool_outputs/` expire; an unrecoverable failure cause is a finding, not a guess.
- `thread.completed` with `subtype: success` still needs the corroboration step: verify, then trust.

## Report

Lead with the verdict (healthy/succeeded or not, landed commits, tree state). Then: outcome and flow, verification
corroboration, anomalies with counts and line references, failure ledger, context cost with driver, and follow-ups. Link
the session directory and key files.
