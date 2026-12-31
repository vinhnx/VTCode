#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# ///
"""Run the same DeepSWE tasks on two VT Code builds through Harbor and compare them.

Needs Docker, `harbor`, a DeepSWE checkout at the pinned commit, and DEEPSEEK_API_KEY in the environment. Load the key
from a file with `uv run --env-file .env scripts/evals/harbor/compare.py ...`.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import secrets
import subprocess
from collections import Counter
from collections.abc import Iterable
from pathlib import Path
from typing import Any

import meter

HERE = Path(__file__).resolve().parent
MODEL = "deepseek-flash"  # Served by DeepSeek-V4.1-Flash, one of the three Leaderboard Lite setups.
EFFORT = "low"
DEEP_SWE_COMMIT = "0b9fabbb63b9104d678fe965e1632f2dd9eaa2ea"
CONTAINER_HOST = "host.docker.internal"
ALLOWED_TOOLS = (
    "apply_patch",
    "write_stdin",
    "exec_command",
    "code_search",
    "task_tracker",
    "start_planning",
    "matrix",
)


def lite_config(base_url: str) -> str:
    """The `vtcode.toml` that Leaderboard Lite writes, with only the endpoint and model name changed."""
    policies = "\n".join(f'{tool} = "allow"' for tool in ALLOWED_TOOLS)
    return f"""[agent]
provider = "hlb"
default_model = "{MODEL}"
reasoning_effort = "{EFFORT}"

[automation.full_auto]
enabled = true

[telemetry]
atif_enabled = false

[tools.policies]
{policies}

[commands]
allow_list = []
allow_glob = []
allow_regex = []

[[custom_providers]]
name = "hlb"
display_name = "Harness Leaderboard meter"
base_url = {json.dumps(base_url)}
api_key_env = "HLB_VTCODE_API_KEY"
model = "{MODEL}"
api_format = "openai-chat"
context_window = 1048576
max_tokens = 262144
supports_vision = true
"""


def pick_tasks(names: list[str], count: int) -> list[str]:
    """A fixed sample that nobody chose by hand: the names with the lowest SHA-256."""
    return sorted(names, key=lambda name: hashlib.sha256(name.encode()).hexdigest())[:count]


def summarize_events(lines: Iterable[str]) -> dict[str, Any]:
    """Turns, outcome, and how often the most repeated read-only call ran."""
    result: dict[str, Any] = {"turns": None, "outcome": "no_result"}
    reads: Counter[str] = Counter()
    for line in lines:
        try:
            event = json.loads(line)
        except ValueError:
            continue  # A killed run can leave a partial last line.
        item = event.get("item") or {}
        if event.get("type") == "item.completed" and item.get("type") == "tool_invocation":
            if (item.get("context") or {}).get("activity") == "inspection":
                reads[json.dumps([item.get("tool_name"), item.get("arguments")], sort_keys=True)] += 1
        elif event.get("type") == "thread.completed":
            result = {"turns": event.get("num_turns"), "outcome": event.get("outcome_code") or event.get("subtype")}
    return {**result, "inspections": reads.total(), "most_repeated_inspection": max(reads.values(), default=0)}


def summarize_trial(job_dir: Path) -> dict[str, Any]:
    def first(pattern: str) -> str | None:
        path = next(iter(sorted(job_dir.glob(pattern))), None)
        return path.read_text(errors="replace") if path else None

    reward = json.loads(first("*/verifier/reward.json") or "{}").get("reward")
    patch = first("*/artifacts/**/model.patch")
    return {
        "reward": reward,
        "patch_bytes": len(patch) if patch is not None else None,
        **summarize_events((first("*/agent/vtcode-events.jsonl") or "").splitlines()),
    }


def new_job_name(jobs_dir: Path, task: str, build: str) -> str:
    """A job folder no earlier attempt has used, so leftovers of an interrupted trial are never read as its result."""
    attempt = 1
    while (jobs_dir / f"{task}-{build}-{attempt}").exists():
        attempt += 1
    return f"{task}-{build}-{attempt}"


def run_trial(args: argparse.Namespace, task: str, build: str, binary: Path, port: int, token: str) -> dict[str, Any]:
    jobs_dir = args.output / "jobs"
    job = new_job_name(jobs_dir, task, build)
    environment = {key: value for key, value in os.environ.items() if key != "DEEPSEEK_API_KEY"}
    environment |= {"VTCODE_EVAL_METER_TOKEN": token, "PYTHONPATH": str(HERE)}
    command = [
        "harbor", "run", "--yes", "--quiet",
        "--path", str(args.deep_swe / "tasks"), "--include-task-name", f"*{task}",
        "--agent", "vtcode_agent:VtCode",
        "--agent-kwarg", f"binary={binary}",
        "--agent-kwarg", f"meter=http://{CONTAINER_HOST}:{port}",
        "--allow-agent-host", CONTAINER_HOST,
        "--jobs-dir", str(jobs_dir), "--job-name", job,
        "--n-concurrent", "1", "--max-retries", "0",
        "--agent-setup-timeout-multiplier", "3", "--environment-build-timeout-multiplier", "3",
    ]  # fmt: skip
    status = subprocess.run(command, env=environment, check=False).returncode
    return {"task": task, "build": build, "harbor_exit": status, **summarize_trial(jobs_dir / job)}


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--deep-swe", type=Path, required=True, help=f"DeepSWE checkout at {DEEP_SWE_COMMIT[:12]}")
    parser.add_argument("--baseline", type=Path, required=True, help="x86_64 Linux vtcode binary to compare against")
    parser.add_argument("--candidate", type=Path, required=True, help="x86_64 Linux vtcode binary under test")
    parser.add_argument("--tasks-file", type=Path, required=True, help="JSON list of candidate task names")
    parser.add_argument(
        "--output", type=Path, required=True, help="directory for Harbor jobs, results.jsonl and spend.jsonl"
    )
    parser.add_argument("--count", type=int, default=12, help="size of the fixed task sample")
    parser.add_argument("--limit", type=int, help="run only the first tasks of the sample, for a pilot")
    parser.add_argument("--cap-usd", type=float, default=5.0, help="spending cap over every run in --output")
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    api_key = os.environ.get("DEEPSEEK_API_KEY")
    if not api_key:
        raise SystemExit("DEEPSEEK_API_KEY is not set")
    head = subprocess.run(
        ["git", "-C", str(args.deep_swe), "rev-parse", "HEAD"], capture_output=True, text=True, check=True
    ).stdout.strip()
    if head != DEEP_SWE_COMMIT:
        raise SystemExit(f"DeepSWE checkout is at {head}, expected {DEEP_SWE_COMMIT}")

    args.output = args.output.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    results = args.output / "results.jsonl"
    earlier = [json.loads(line) for line in results.read_text().splitlines()] if results.exists() else []
    finished = {(row["task"], row["build"]) for row in earlier}
    ledger = meter.Ledger.open(args.output / "spend.jsonl", args.cap_usd)
    token = secrets.token_urlsafe(24)
    server = meter.serve(ledger, api_key, token, MODEL, EFFORT)

    tasks = pick_tasks(json.loads(args.tasks_file.read_text()), args.count)[: args.limit]
    for task in tasks:
        for build, binary in (("baseline", args.baseline.resolve()), ("candidate", args.candidate.resolve())):
            if (task, build) in finished:
                continue
            if ledger.exhausted():
                print(f"Stopped: ${ledger.spent_usd:.2f} spent, cap ${ledger.cap_usd:.2f}")
                return 0
            before, first_call = ledger.spent_usd, len(ledger.calls)
            row = run_trial(args, task, build, binary, server.server_port, token)
            calls = ledger.calls[first_call:]
            if not calls:
                # The setup is broken, so every later trial would fail too. Unrecorded, this one runs again next time.
                raise SystemExit(f"{task} on {build} made no model call (harbor exit {row['harbor_exit']}). Stopped.")
            row |= {
                "cost_usd": ledger.spent_usd - before,
                "requests": len(calls),
                "largest_prompt": max((call["usage"].get("prompt_tokens") or 0 for call in calls), default=0),
                "cap_reached": ledger.exhausted(),
            }
            with results.open("a") as handle:
                handle.write(json.dumps(row) + "\n")
            print(json.dumps(row), flush=True)
    print(f"Spent ${ledger.spent_usd:.2f} of ${ledger.cap_usd:.2f}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
