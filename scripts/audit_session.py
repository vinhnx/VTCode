#!/usr/bin/env python3
"""Census a VT Code session archive for the audit-session skill.

Parses events.jsonl plus manifest/index sidecars and prints the quantitative
sections of a session audit: scope, event/tool census, turn flow and outcome,
failure ledger (joined to invocations), duplication, context cost, and per-tool
latency. The skill's judgment steps (outcome assessment, corroboration against
git/tests/worktree) stay manual.

Event-shape knowledge encoded here (do not re-derive per audit):
- Invocation items appear on several rows (item.started, item.updated,
  item.completed); dedupe by id. Streaming providers leave the started row
  without arguments and send partial JSON text before the parsed object, so
  the latest parsed object wins.
- tool_output is chunked (many item.updated + one item.completed per call);
  completion state comes only from item.completed rows, joined to the
  invocation via output.call_id == invocation.id.
- The authoritative failure signal is status "failed" on a completed output;
  never grep output text for exit_code/error.
- Background runs double-report: one logical failure appears as both an
  exec_command row and a write_stdin wait row with byte-identical output.
  Byte-identical {exec_command, write_stdin} groups are flagged so they are
  counted once; same-error repeats (e.g. two cap trips) are not merged.
- Per-tool outcome rates join every completed output to its invocation by
  call_id, so a 33% failure rate on one small tool is not hidden inside a
  benign session-wide average (raw rows; the logical total merges waits).
- Invocations with no arguments on any row are harness-redacted retries, not
  empty calls; their outputs carry the real error.

Usage: python3 scripts/audit_session.py <session_dir>
Exit status 2 on usage/IO errors, 0 otherwise.
"""

from __future__ import annotations

import json
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

TOP_REPEATS = 10

LATENCY_MESSAGE = re.compile(r"^(.+?) completed in ~?([\d,]+)ms$")
SED_READ = re.compile(r"\bsed\s+-n\s+['\"][^'\"]*p['\"]\s+(\S+)")
CAT_READ = re.compile(r"\bcat\s+(?!-)(?!<<)([^\s|;&]+)")
HEAD_TAIL_READ = re.compile(r"\b(?:head|tail)\s+(?:-(?:n|c)\s+\S+\s+|-[A-Za-z0-9]+\s+)?([^\s|;&][^\s|;&]*)")


def load_json(path: Path):
    """Load a JSON sidecar; None when missing or invalid (warns on invalid)."""
    try:
        return json.loads(path.read_text())
    except FileNotFoundError:
        return None
    except json.JSONDecodeError as exc:
        print(f"warning: {path.name} is not valid JSON: {exc}")
        return None


def normalize_command(cmd: str) -> str:
    return re.sub(r"\s+", " ", cmd).strip()


def _as_dict(value) -> dict:
    """Guard nested payloads: valid JSON with an unexpected shape degrades."""
    return value if isinstance(value, dict) else {}


def clean_path(raw: str, path_like: bool = False) -> str | None:
    """Normalize a regex-captured file path; None when it is not a path."""
    cleaned = raw.rstrip(";")
    if not cleaned or cleaned[0] in "-&|<>" or cleaned.isdigit():
        return None
    if path_like and "/" not in cleaned and "." not in cleaned:
        return None
    return cleaned


def file_reads_in(command: str) -> list[str]:
    """File paths read by sed -n/cat/head/tail segments of one command."""
    paths = []
    for match in SED_READ.finditer(command):
        if (path := clean_path(match.group(1))) is not None:
            paths.append(path)
    for match in CAT_READ.finditer(command):
        if (path := clean_path(match.group(1))) is not None:
            paths.append(path)
    for match in HEAD_TAIL_READ.finditer(command):
        if (path := clean_path(match.group(1), path_like=True)) is not None:
            paths.append(path)
    return paths


def exec_command_text(arguments) -> str:
    """Normalized shell text of an exec_command call; empty when unknown."""
    args = _as_dict(arguments)
    command = args.get("command") or args.get("cmd")
    return normalize_command(command) if isinstance(command, str) else ""


def invocation_summary(arguments) -> str:
    """One-line summary of invocation args; flags harness-redacted retries."""
    if arguments is None:
        return "(harness-redacted retry)"
    if not isinstance(arguments, dict):
        return json.dumps(arguments)[:200]
    command = arguments.get("command") or arguments.get("cmd")
    if isinstance(command, str):
        return command[:200]
    return json.dumps(arguments)[:200]


def analyze_session(session: Path) -> dict:
    """Parse a session directory into structured audit data.

    Raises FileNotFoundError when events.jsonl is absent.
    """
    events_path = session / "events.jsonl"
    if not events_path.is_file():
        raise FileNotFoundError(f"no events.jsonl under {session}")
    manifest = _as_dict(load_json(session / "manifest.json"))
    goal = load_json(session / "goal" / "goal.json")
    turns_index = _as_dict(load_json(session / "index" / "turns.json"))

    outer = Counter()
    inner = Counter()
    invocations: dict[str, dict] = {}
    tool_names = Counter()
    harness_events = Counter()
    latencies: dict[str, list[int]] = defaultdict(list)
    diag_codes = Counter()
    diag_sev = Counter()
    output_statuses: Counter[str] = Counter()
    tool_outcomes: dict[str, Counter] = defaultdict(Counter)
    failures: list[dict] = []
    turn_rows: list[dict] = []
    prompts: list[dict] = []
    malformed = 0
    total_lines = 0

    with events_path.open() as handle:
        for line_no, line in enumerate(handle, start=1):
            total_lines += 1
            try:
                obj = json.loads(line)
            except json.JSONDecodeError:
                malformed += 1
                continue
            if not isinstance(obj, dict):
                malformed += 1
                continue
            event = obj.get("event")
            if not isinstance(event, dict):
                malformed += 1
                continue
            outer_type = event.get("type", "?")
            outer[outer_type] += 1
            item = event.get("item")
            inner[item.get("type", "?") if isinstance(item, dict) else "-"] += 1
            if isinstance(item, dict):
                item_type = item.get("type")
                if item_type == "tool_invocation":
                    invocation_id = item.get("id", "?")
                    if invocation_id not in invocations:
                        tool = item.get("tool_name", "?")
                        invocations[invocation_id] = {
                            "tool": tool,
                            "args": item.get("arguments"),
                            "line": line_no,
                        }
                        tool_names[tool] += 1
                    elif isinstance(item.get("arguments"), dict):
                        invocations[invocation_id]["args"] = item["arguments"]
                elif item_type == "tool_output" and outer_type == "item.completed":
                    call_id = item.get("call_id", "?")
                    status = item.get("status", "?")
                    output_statuses[status] += 1
                    tool_outcomes[invocations.get(call_id, {}).get("tool", "?")][status] += 1
                    if status == "failed":
                        invocation = invocations.get(call_id, {})
                        failures.append(
                            {
                                "line": line_no,
                                "call_id": call_id,
                                "tool": invocation.get("tool", "?"),
                                "inv_line": invocation.get("line", "?"),
                                "output": str(item.get("output", "")),
                            }
                        )
                elif item_type == "harness":
                    harness_events[item.get("event", "?")] += 1
                    if item.get("event") == "tool_latency_recorded" and isinstance(
                        item.get("duration_ms"), (int, float)
                    ):
                        match = LATENCY_MESSAGE.match(str(item.get("message") or ""))
                        latencies[match.group(1) if match else "unknown"].append(int(item["duration_ms"]))
                elif item_type == "reasoning" and isinstance(item.get("diagnostic"), dict):
                    diag = item["diagnostic"]
                    diag_codes[diag.get("code", "?")] += 1
                    diag_sev[diag.get("severity", "?")] += 1
            if outer_type in ("turn.started", "turn.completed", "turn.failed", "turn.blocked", "thread.completed"):
                turn_rows.append({"line": line_no, "type": outer_type, "event": event})
            elif outer_type == "interjected":
                prompts.append({"line": line_no, "text": str(event.get("text", ""))})

    # Arguments are final only once every row has been read.
    for failure in failures:
        failure["args"] = invocation_summary(invocations.get(failure["call_id"], {}).get("args"))
    exec_cmds = [
        (entry["line"], exec_command_text(entry["args"]))
        for entry in invocations.values()
        if entry["tool"] == "exec_command"
    ]

    by_output: dict[str, list[int]] = defaultdict(list)
    for index, failure in enumerate(failures):
        by_output[failure["output"]].append(index)
    double_reports = []
    for group in by_output.values():
        if len(group) > 1 and {failures[i]["tool"] for i in group} == {"exec_command", "write_stdin"}:
            double_reports.append(sorted(failures[i]["line"] for i in group))

    counts = Counter(command for _, command in exec_cmds if command)
    repeats = [
        {"command": command, "count": count, "lines": [line_no for line_no, other in exec_cmds if other == command]}
        for command, count in counts.most_common()
        if count >= 2
    ][:TOP_REPEATS]
    back_to_back = [
        {"first": exec_cmds[i - 1][0], "second": exec_cmds[i][0], "command": exec_cmds[i][1]}
        for i in range(1, len(exec_cmds))
        if exec_cmds[i][1] and exec_cmds[i][1] == exec_cmds[i - 1][1]
    ]
    reads: Counter[str] = Counter()
    for _, command in exec_cmds:
        reads.update(file_reads_in(command))
    rereads = [{"path": path, "count": count} for path, count in reads.most_common() if count >= 2][:TOP_REPEATS]

    context_in = context_out = context_cached = 0
    for row in turn_rows:
        if row["type"] in ("turn.completed", "turn.failed"):
            usage = _as_dict(row["event"].get("usage"))
            context_in += usage.get("input_tokens", 0) or 0
            context_cached += usage.get("cached_input_tokens", 0) or 0
            context_out += usage.get("output_tokens", 0) or 0

    entries = turns_index.get("entries", [])
    if not isinstance(entries, list):
        entries = []
    return {
        "session_id": manifest.get("session_id", session.name),
        "status": manifest.get("status", "?"),
        "manifest_turns": manifest.get("turn_count", "?"),
        "manifest_events": manifest.get("event_count", "?"),
        "updated_at": manifest.get("updated_at", "?"),
        "goal": goal,
        "turns_index": [
            (entry.get("turn_number"), entry.get("event_count")) for entry in entries if isinstance(entry, dict)
        ],
        "total_lines": total_lines,
        "malformed": malformed,
        "outer": outer.most_common(),
        "inner": inner.most_common(),
        "invocation_count": len(invocations),
        "tools": tool_names.most_common(),
        "harness": harness_events.most_common(),
        "diag_codes": diag_codes.most_common(),
        "diag_sev": diag_sev.most_common(),
        "output_statuses": dict(output_statuses),
        "tool_outcomes": {tool: dict(counts) for tool, counts in tool_outcomes.items()},
        "failures": failures,
        "double_reports": double_reports,
        "turn_rows": turn_rows,
        "prompts": prompts,
        "repeats": repeats,
        "back_to_back": back_to_back,
        "exec_runs": len(exec_cmds),
        "exec_unique": len(counts),
        "exec_redacted": sum(1 for _, command in exec_cmds if not command),
        "rereads": rereads,
        "context_in": context_in,
        "context_cached": context_cached,
        "context_out": context_out,
        "latencies": {tool: sorted(durations) for tool, durations in latencies.items()},
    }


def format_report(data: dict) -> str:
    """Render structured audit data as the human-readable report."""
    lines = [
        f"session: {data['session_id']}",
        "manifest: status={status} turns={manifest_turns} events={manifest_events} updated={updated_at}".format(**data),
    ]
    goal = data["goal"]
    if goal:
        lines.append(f"goal: {(goal.get('objective') or goal) if isinstance(goal, dict) else goal}"[:500])
    else:
        lines.append("goal: (no goal/goal.json)")
    if data["turns_index"]:
        lines.append("turns index: " + ", ".join(f"t{number}:{count}ev" for number, count in data["turns_index"]))
    else:
        lines.append("turns index: (missing)")

    lines.append(f"\nevents: {data['total_lines']} lines ({data['malformed']} malformed)")
    lines.append("outer: " + ", ".join(f"{name}={count}" for name, count in data["outer"]))
    lines.append("inner: " + ", ".join(f"{name}={count}" for name, count in data["inner"]))
    lines.append(f"invocations: {data['invocation_count']} unique")
    lines.append("tools: " + ", ".join(f"{name}={count}" for name, count in data["tools"]))
    lines.append("harness: " + ", ".join(f"{name}={count}" for name, count in data["harness"]))
    if data["diag_codes"]:
        lines.append("diagnostics: " + ", ".join(f"{name}={count}" for name, count in data["diag_codes"]))
        lines.append("severity: " + ", ".join(f"{name}={count}" for name, count in data["diag_sev"]))

    lines.append("\n--- turn flow ---")
    for row in data["turn_rows"]:
        event = row["event"]
        if row["type"] == "turn.started":
            context = _as_dict(event.get("context"))
            lines.append(
                f"L{row['line']} {row['type']} origin={context.get('origin', '?')} "
                f"goal={str(context.get('goal', ''))[:160]}"
            )
        elif row["type"] in ("turn.completed", "turn.failed", "turn.blocked"):
            usage = _as_dict(event.get("usage"))
            summary = f"L{row['line']} {row['type']} in={usage.get('input_tokens', '?')} out={usage.get('output_tokens', '?')}"
            if message := event.get("message"):
                summary += f" message={normalize_command(str(message))[:600]}"
            lines.append(summary)
        else:
            verdict = (
                f"L{row['line']} {row['type']} subtype={event.get('subtype', '?')} "
                f"result={str(event.get('result', ''))[:300]}"
            )
            if stop_reason := event.get("stop_reason"):
                verdict += f" stop_reason={normalize_command(str(stop_reason))[:600]}"
            lines.append(verdict)
    lines.append("--- user prompts ---")
    for prompt in data["prompts"]:
        lines.append(f"L{prompt['line']}: {prompt['text'][:300]}")

    failures = data["failures"]
    lines.append(f"\n--- failures ({len(failures)} rows) ---")
    statuses = data["output_statuses"]
    if statuses:
        lines.append("outputs: " + ", ".join(f"{status}={count}" for status, count in sorted(statuses.items())))
    lines.append(f"double-report (exec+wait) groups, count once: {len(data['double_reports'])} {data['double_reports']}")
    logical = len(failures) - sum(len(group) - 1 for group in data["double_reports"])
    lines.append(f"logical failures (rows minus duplicates): {logical}")
    outcomes = data.get("tool_outcomes", {})
    if outcomes:
        lines.append("tool outcomes (raw completed rows; logical total above merges exec+wait double-reports):")
        for tool, counts in sorted(outcomes.items(), key=lambda item: (-item[1].get("failed", 0), item[0])):
            completed = sum(counts.values())
            failed = counts.get("failed", 0)
            rate = f"{failed / completed:.1%}" if completed else "?"
            lines.append(f"  {tool}: completed={completed} failed={failed} rate={rate}")
    for failure in failures:
        lines.append(f"L{failure['line']} tool={failure['tool']} inv=L{failure['inv_line']}")
        lines.append(f"  args: {failure['args']}")
        lines.append(f"  out: {failure['output'][:400]}")

    lines.append("\n--- duplication ---")
    if data["repeats"]:
        for repeat in data["repeats"]:
            lines.append(f"x{repeat['count']} L{','.join(map(str, repeat['lines']))}: {repeat['command'][:160]}")
    else:
        lines.append("(no repeated exec_command)")
    for pair in data["back_to_back"]:
        lines.append(f"back-to-back L{pair['first']}->L{pair['second']}: {pair['command'][:120]}")
    lines.append(
        f"exec runs: {data['exec_runs']} (unique {data['exec_unique']}, {data['exec_redacted']} harness-redacted)"
    )
    if data["rereads"]:
        lines.append("re-reads: " + ", ".join(f"{entry['path']} x{entry['count']}" for entry in data["rereads"]))
    else:
        lines.append("re-reads: (none found via sed/cat/head/tail)")

    lines.append("\n--- context cost ---")
    cached = data.get("context_cached", 0)
    hit_rate = f"{cached / data['context_in']:.1%}" if data["context_in"] else "?"
    lines.append(f"turns total: input={data['context_in']} cached={cached} hit_rate={hit_rate} output={data['context_out']}")
    for row in data["turn_rows"]:
        if row["type"] == "thread.completed":
            usage = _as_dict(row["event"].get("usage"))
            lines.append(
                f"thread verdict L{row['line']}: input={usage.get('input_tokens', '?')} "
                f"output={usage.get('output_tokens', '?')}"
            )

    lines.append("\n--- latency ---")
    latencies = data["latencies"]
    all_durations = [ms for durations in latencies.values() for ms in durations]
    if all_durations:
        lines.append(f"n={len(all_durations)} total_s={sum(all_durations) / 1000:.1f} max_ms={max(all_durations)}")
        for tool, durations in sorted(latencies.items(), key=lambda kv: -sum(kv[1])):
            lines.append(f"  {tool}: n={len(durations)} total_s={sum(durations) / 1000:.1f} max_ms={max(durations)}")
    else:
        lines.append("(no tool_latency_recorded events)")
    return "\n".join(lines) + "\n"


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print("Usage: python3 scripts/audit_session.py <session_dir>", file=sys.stderr)
        return 2
    try:
        data = analyze_session(Path(argv[1]))
    except FileNotFoundError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    print(format_report(data), end="")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
