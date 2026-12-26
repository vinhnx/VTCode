#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = []
# ///
"""Run the agent-loop cases through the real `vtcode exec` and grade what it leaves behind.

Every run spends API money. Needs META_API_KEY (or the variable named by --key-env).
    uv run scripts/evals/agent_loop/runner.py --cases scroll-anchor,explain-only
    uv run scripts/evals/agent_loop/runner.py --variant v1 --binary target/debug/vtcode --reps 3
Finished (case, rep) pairs are skipped, so an interrupted run can be restarted.
The harness gate stops the run when the runner or cases differ from the approved
ones; a person re-approves with --approve-harness.
"""

import argparse
import concurrent.futures
import hashlib
import json
import os
import random
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from typing import Any

from cases import CASES, build, git, grade
from model import Case

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(HERE.parent))
from component_ablation import INFRA  # noqa: E402

FLOW = REPO / ".claude/hillclimb/agent-loop"
HARNESS = ("model.py", "cases.py", "cases_bugs.py", "cases_changes.py", "runner.py")
METRICS = [
    {"id": "passed", "label": "Passed", "kind": "binary"},
    {"id": "solved", "label": "Solved", "kind": "binary"},
    {"id": "in_scope", "label": "In scope", "kind": "binary"},
]
# The owner's vtcode.toml settings that shape the agent, plus what a headless,
# offline and reproducible run needs. Everything else is the binary's default.
SETTINGS = (
    "agent.verbosity=low",
    "tools.profile=advanced_vtcode",
    'tools.policies.apply_patch="allow"',  # the default, prompt, is a denial when nobody can answer
    "automation.full_auto.enabled=true",
    "automation.full_auto.require_profile_ack=false",
    "automation.full_auto.max_turns=30",
    'automation.full_auto.allowed_tools=["exec_command","write_stdin","apply_patch","code_search","search_tools","list_skills","load_skill"]',
    "mcp.enabled=false",
    "agent.persistent_memory.enabled=false",
)
Row = dict[str, Any]
# The provider refused a request that VT Code built. That is a defect of the system under test, so it is scored.
MALFORMED = re.compile(r"invalid request: .*must be valid JSON", re.I)
STOPPING = threading.Event()
LIVE: set[int] = set()  # process groups of running attempts


class Interrupted(Exception):
    """The operator stopped the run, so this attempt has no result."""


def kill_group(group: int) -> None:
    try:
        os.killpg(group, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass


def stop_all() -> None:
    STOPPING.set()
    for group in list(LIVE):
        kill_group(group)


def harness_sha() -> str:
    digest = hashlib.sha256()
    for name in HARNESS:
        digest.update(name.encode() + b"\0" + (HERE / name).read_bytes() + b"\0")
    return digest.hexdigest()


def read_rows(path: Path) -> list[Row]:
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()] if path.is_file() else []


def child_env(home: Path, key_env: str) -> dict[str, str]:
    """An empty home per attempt, so no attempt sees the operator's config or another attempt."""
    real_home = Path.home()
    env = {name: os.environ[name] for name in ("PATH", "LANG", "SSL_CERT_FILE", key_env) if name in os.environ}
    env |= {"HOME": str(home), "USER": "eval", "NO_COLOR": "1", "VTCODE_TRUST_WORKSPACE": "full-auto"}
    env |= {"CARGO_HOME": os.environ.get("CARGO_HOME", str(real_home / ".cargo")),
            "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(real_home / ".rustup"))}
    for name in ("VTCODE_HOME", "VTCODE_CONFIG", "VTCODE_DATA", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "TMPDIR"):
        (home / name.lower()).mkdir(parents=True)
        env[name] = str(home / name.lower())
    return env


def run_agent(command: list[str], cwd: Path, env: dict[str, str], stderr: Path, limit: float) -> tuple[int | None, float]:
    """Return (exit code, seconds). The code is None when the wall-clock limit was reached."""
    started = time.monotonic()
    with stderr.open("wb") as errors:
        process = subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                   stderr=errors, start_new_session=True)
        LIVE.add(process.pid)
        try:
            if STOPPING.is_set():
                raise Interrupted
            code: int | None = process.wait(timeout=limit)
        except subprocess.TimeoutExpired:
            code = None
        finally:
            kill_group(process.pid)  # also ends background commands the agent started
            process.wait()
            LIVE.discard(process.pid)
    if STOPPING.is_set():
        raise Interrupted
    return code, time.monotonic() - started


def read_events(path: Path) -> list[Row]:
    events = []
    for line in path.read_text(errors="replace").splitlines() if path.is_file() else []:
        try:
            row = json.loads(line)
        except json.JSONDecodeError:
            continue  # a killed writer can leave half a line
        events.append(row.get("event", row) if isinstance(row.get("event", row), dict) else row)
    return events


def final_answer(events: list[Row]) -> str:
    """The agent's last message. VT Code appends its own run summary as a message, and when a run
    does not end in success it also puts that summary in --last-message-file."""
    texts = [e["item"].get("text", "") for e in events if e.get("type") == "item.completed" and (e.get("item") or {}).get("type") == "agent_message"]
    return next((text for text in reversed(texts) if text.strip() and not text.startswith("Task: Exec Task\nDescription:")), "")


def transcript(prompt: str, events: list[Row], ending: str) -> list[Row]:
    turns: list[Row] = [{"role": "user", "content": prompt}]
    for event in events:
        item = event.get("item") or {}
        if event.get("type") in ("turn.failed", "turn.blocked", "error"):
            turns.append({"role": "system", "content": f"{event['type']}: {event.get('message', '')}"})
        if event.get("type") != "item.completed":
            continue
        if item.get("type") == "agent_message":
            turns.append({"role": "assistant", "content": item.get("text", "")})
        elif item.get("type") == "reasoning" and item.get("text"):
            turns.append({"role": "assistant", "content": "", "thinking": item["text"]})
        elif item.get("type") == "tool_invocation":
            turns.append({"role": "tool_call", "name": item.get("tool_name", "?"), "content": json.dumps(item.get("arguments"), indent=2, ensure_ascii=False)})
        elif item.get("type") == "tool_output":
            turns.append({"role": "tool_result", "content": item.get("output") or ""})
    return [*turns, {"role": "system", "content": ending}]


def models_used(root: Path) -> set[str]:
    """Models VT Code recorded for its requests. Its event stream has no provider-reported model."""
    rows = [row for path in root.glob(".vtcode/logs/trajectory*.jsonl") for row in read_events(path)]
    return {row["model"] for row in rows if isinstance(row.get("model"), str)}


def attempt(case: Case, rep: int, options: argparse.Namespace, out: Path) -> tuple[bool, Row]:
    """Run one attempt. Returns (scorable, row)."""
    row: Row = {"prompt_id": case.id, "rep": rep, "prompt": case.prompt, "tags": [case.kind]}
    with tempfile.TemporaryDirectory(prefix="relay-", ignore_cleanup_errors=True) as tmp:
        root, home, logs = Path(tmp, "work"), Path(tmp, "home"), Path(tmp, "logs")
        root.mkdir()
        logs.mkdir()
        base = build(case, root)
        # VT Code writes .vtcode into the workspace; keep it out of the agent's git view.
        (root / ".git/info/exclude").write_text(".vtcode/\n")
        command = [str(options.binary), "--provider", options.provider, "--model", options.model, "--workspace", str(root)]
        for setting in (*SETTINGS, f"agent.reasoning_effort={options.effort}", f"agent.api_key_env={options.key_env}",
                        f"agent.harness.max_budget_usd={options.case_usd}"):
            command += ["-c", setting]
        command += ["exec", "--json", "--events", str(logs / "events.jsonl"), case.prompt]
        code, seconds = run_agent(command, root, child_env(home, options.key_env), logs / "stderr.txt", options.timeout_s)

        events = read_events(logs / "events.jsonl")
        done = next((e for e in reversed(events) if e.get("type") == "thread.completed"), {})
        usage = done.get("usage") or {}
        failures = [str(e.get("message", "")) for e in events if e.get("type") in ("turn.failed", "turn.blocked", "error")]
        errors = (logs / "stderr.txt").read_text(errors="replace")
        served = models_used(root)
        tools = {e["item"]["id"] for e in events if e.get("type") == "item.completed" and e["item"].get("type") == "tool_invocation"}
        row |= {
            "model": next(iter(served)) if len(served) == 1 else sorted(served),
            "usage": {"input_tokens": usage.get("input_tokens", 0) - usage.get("cached_input_tokens", 0),
                      "output_tokens": usage.get("output_tokens", 0),
                      "cache_read_input_tokens": usage.get("cached_input_tokens", 0),
                      "cache_creation_input_tokens": usage.get("cache_creation_tokens", 0)},
            "latency_s": round(seconds, 1), "tool_calls": len(tools), "stop_reason": done.get("stop_reason"),
            "meta": {"outcome": done.get("outcome_code"), "cost_usd": done.get("total_cost_usd"), "exit": code, "failures": failures},
        }
        failure = None
        if code is None:
            failure = "timeout"
        elif done and MALFORMED.search("\n".join(failures)):
            pass
        elif not done or not usage.get("output_tokens"):
            failure = "harness_or_serving"
        elif done.get("subtype") != "success" and INFRA.search("\n".join([errors, *failures])):
            failure = "harness_or_serving"
        elif served - {options.model}:
            failure = "model_mismatch"

        patch = git(root, "diff", "--no-ext-diff", base)
        if failure:
            row |= {"status": "error", "error": failure, "detail": errors.strip()[-800:]}
            ending = f"NOT SCORED: {failure}\n\n{patch}"
        else:
            result = grade(case, root, base, final_answer(events))
            solved, in_scope = bool(result["solved"]), bool(result["in_scope"])
            row |= {
                # Also when stop_reason is max_tokens: VT Code sets that limit, so running into it is its own
                # failure. The report leaves "truncated" rows out of the score.
                "status": "ok",
                "grade": {"passed": int(solved and in_scope), "solved": int(solved), "in_scope": int(in_scope)},
                "explanation": {"solved": result["detail"] or "hidden check passed", "in_scope": ", ".join(result["stray"]) or "nothing stray"},  # ty: ignore[no-matching-overload]
            }
            ending = f"GRADE {row['grade']}\n{json.dumps(row['explanation'], indent=2, ensure_ascii=False)}\n\nFINAL DIFF\n{patch}"
        (out / "traces").mkdir(parents=True, exist_ok=True)
        suffix = f"_error{time.time_ns()}" if failure else ""
        trace = out / "traces" / f"{case.id}_rep{rep}{suffix}.json"
        trace.write_text(json.dumps(transcript(case.prompt, events, ending), indent=1, ensure_ascii=False))
        return failure is None, row


def interval(means: list[float]) -> tuple[float, float]:
    """95% bootstrap interval that resamples cases, since reps of one case are not independent."""
    source = random.Random(7)
    draws = sorted(sum(source.choices(means, k=len(means))) / len(means) for _ in range(4000))
    return draws[100], draws[3899]


def summarize(out: Path) -> None:
    rows = read_rows(out / "results.jsonl")
    errors = read_rows(out / "errors.jsonl")
    if not rows:
        print(f"no scored attempts, {len(errors)} errors")
        return
    for metric in METRICS:
        cases: dict[str, list[int]] = {}
        for row in rows:
            cases.setdefault(row["prompt_id"], []).append(row["grade"][metric["id"]])
        means = [sum(grades) / len(grades) for grades in cases.values()]
        low, high = interval(means)
        print(f"{metric['label']:9} {sum(means) / len(means):6.1%}  95% CI {low:.0%} to {high:.0%}  ({len(means)} cases, {len(rows)} attempts)")
    costs = [r["meta"]["cost_usd"] for r in [*rows, *errors]]
    priced = [cost for cost in costs if cost is not None]
    count = len(rows)
    print(f"mean {sum(r['latency_s'] for r in rows) / count:.0f} s, {sum(r['tool_calls'] for r in rows) / count:.1f} tool calls; "
          f"spent ${sum(priced):.3f} ({len(costs) - len(priced)} unpriced); {len(errors)} errors")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--variant", default="baseline", help="baseline, v1, v2, ...")
    parser.add_argument("--binary", type=Path, default=Path(shutil.which("vtcode") or "vtcode"))
    parser.add_argument("--provider", default="meta")
    parser.add_argument("--model", default="muse-ember-1.1")
    parser.add_argument("--effort", default="max")
    parser.add_argument("--key-env", default="META_API_KEY")
    parser.add_argument("--cases", help="comma-separated case ids; default all")
    parser.add_argument("--reps", type=int, default=1)
    parser.add_argument("--jobs", type=int, default=3)
    parser.add_argument("--timeout-s", type=float, default=900)
    parser.add_argument("--case-usd", type=float, default=0.5, help="VT Code's own per-attempt budget threshold")
    parser.add_argument("--max-usd", type=float, default=5.0, help="start no new attempt after this much is spent")
    parser.add_argument("--flow", type=Path, default=FLOW)
    parser.add_argument("--approve-harness", action="store_true", help="for a person: accept the current runner and cases")
    options = parser.parse_args()

    known = {case.id: case for case in CASES}
    chosen = options.cases.split(",") if options.cases else list(known)
    if unknown := set(chosen) - known.keys():
        parser.error(f"unknown cases: {', '.join(sorted(unknown))}")
    if options.reps < 1 or options.jobs < 1:
        parser.error("--reps and --jobs must be at least 1")
    if options.variant != "baseline" and not (options.variant[:1] == "v" and options.variant[1:].isdigit()):
        parser.error("--variant must be baseline or v<N>")
    signal.signal(signal.SIGINT, signal.default_int_handler)  # shells start background jobs with it ignored
    options.flow.mkdir(parents=True, exist_ok=True)
    approval = options.flow / "harness.sha256"
    if options.approve_harness:
        approval.write_text(harness_sha() + "\n")
    if not approval.is_file() or approval.read_text().strip() != harness_sha():
        print("The runner or cases are new or changed. Review them, then run once with --approve-harness.", file=sys.stderr)
        return 2
    if not options.binary.is_file():
        parser.error(f"binary not found: {options.binary}")
    options.binary = options.binary.resolve()
    if not os.environ.get(options.key_env):
        print(f"{options.key_env} is not set.", file=sys.stderr)
        return 2

    out = options.flow / options.variant
    out.mkdir(exist_ok=True)
    setup = {"binary_sha256": hashlib.sha256(options.binary.read_bytes()).hexdigest(), "harness": harness_sha(), "provider": options.provider,
             "model": options.model, "effort": options.effort, "settings": SETTINGS, "timeout_s": options.timeout_s, "case_usd": options.case_usd}
    setup = json.loads(json.dumps(setup))
    recorded = out / "setup.json"
    if recorded.is_file() and json.loads(recorded.read_text()) != setup:
        print(f"{recorded} records a different setup. Use a new --variant instead of mixing results.", file=sys.stderr)
        return 2
    recorded.write_text(json.dumps(setup, indent=2))
    state = options.flow / "_state.json"
    if not state.is_file():
        state.write_text(json.dumps({"metrics": METRICS}, indent=2))

    finished = {(r["prompt_id"], r["rep"]) for r in read_rows(out / "results.jsonl")}
    # All cases once before any repeats, so an early stop still covers the set.
    todo = [(known[name], rep) for rep in range(options.reps) for name in chosen if (name, rep) not in finished]
    lock = threading.Lock()
    spent = 0.0
    failures_in_a_row = 0

    def work(case: Case, rep: int) -> None:
        nonlocal spent, failures_in_a_row
        with lock:
            if STOPPING.is_set() or spent >= options.max_usd or failures_in_a_row >= 3:
                return
        row: Row
        try:
            scorable, row = attempt(case, rep, options, out)
        except Interrupted:
            return
        except Exception as error:  # one broken attempt must not lose the others
            scorable = False
            row = {"prompt_id": case.id, "rep": rep, "status": "error", "error": "runner", "detail": repr(error), "meta": {"cost_usd": None}}
        with lock:
            spent += row["meta"].get("cost_usd") or 0
            failures_in_a_row = 0 if scorable else failures_in_a_row + 1
            with (out / ("results.jsonl" if scorable else "errors.jsonl")).open("a") as sink:
                sink.write(json.dumps(row, ensure_ascii=False) + "\n")
            print(f"{case.id} rep{rep}: {row.get('grade') or row['error']} {row.get('latency_s', '?')} s", flush=True)

    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        futures = [pool.submit(work, case, rep) for case, rep in todo]
        try:
            for future in futures:
                future.result()
        except KeyboardInterrupt:
            stop_all()
            print("Interrupted: running attempts were stopped and not recorded. Run again to continue.", file=sys.stderr)
            return 130
    if spent >= options.max_usd:
        print(f"Stopped starting attempts: spent ${spent:.2f} of ${options.max_usd:.2f}.")
    if failures_in_a_row >= 3:
        print("Stopped after three unscorable attempts in a row; see errors.jsonl.")
    summarize(out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
