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
`derived/atif-trajectory.json` (condensed user/agent steps).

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

## Procedure

0. Run the census script first — do not hand-roll event parsing:
   `python3 scripts/audit_session.py <session_dir>`.
   It prints scope, census, turn flow, the failure ledger joined to
   invocations (with `exec_command`+`write_stdin` double-reports merged),
   duplication, context cost, and per-tool latency. It encodes the join
   rules below; if its output looks wrong against a spot check, distrust
   the script, not the trace, and fix the script.
1. Read `manifest.json`, `goal/goal.json`, and `index/turns.json` for scope: turns, status, goal objective, per-turn
   sizes.
2. Census: count outer event types, inner item types, invocations per `tool_name`, harness event names, and diagnostic
   codes/severities.
3. Outcome: extract user prompts, `turn.failed`/`turn.blocked` messages, and the `thread.completed` result. Confirm or
   challenge the claimed outcome against the evidence.
4. Duplication: normalize `exec_command` commands (collapse whitespace) and count exact repeats; count per-file
   `sed`/`cat` re-reads and overlapping windows; check for back-to-back repeats (loops) versus spread-out reruns
   (re-verification).
5. Failures: enumerate `item.completed` outputs with `status: failed` with their commands — this is the authoritative
   failure signal.
6. Context: sum `usage.input_tokens`/`output_tokens` from `turn.completed`/`turn.failed`; note per-turn growth and the
   dominant driver (usually re-inlined file reads plus full-history continuations).
7. Corroborate decisive claims by an independent route: claimed commits against `git log`, claimed test results by
   re-running the exact command, claimed file states against the worktree.

## Pitfalls (all observed in real audits)

- Never grep output text for `exit_code`/`error` to find failures: printed source code contains those strings. Use
  `status: failed` on completed outputs.
- Background runs double-report: one logical failure appears as both an `exec_command` and a `write_stdin` wait output.
  Count unique runs, not rows.
- Invocations with missing `arguments` are harness-redacted retries (typically per-file-path cap blocks), not empty
  calls; their outputs carry the real error.
- `turn.failed` includes user cancels and the pre-block state; read the message before calling it a defect.
- `exec_command completed in ~30000ms` is the foreground yield window before a `write_stdin` wait, not a timeout.
- Spool files under `.vtcode/context/tool_outputs/` expire; an unrecoverable failure cause is a finding, not a guess.
- `thread.completed` with `subtype: success` still needs the corroboration step: verify, then trust.

## Report

Lead with the verdict (healthy/succeeded or not, landed commits, tree state). Then: outcome and flow, verification
corroboration, anomalies with counts and line references, failure ledger, context cost with driver, and follow-ups. Link
the session directory and key files.
