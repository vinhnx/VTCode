#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = []
# ///
"""Drive runner.py end to end with a stand-in for vtcode. No network, no spend."""

import argparse
import http.server
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

import runner

HERE = Path(__file__).resolve().parent
FAKE = f"""#!{sys.executable}
import json, os, pathlib, sys, time
sys.path.insert(0, {str(HERE)!r})
sys.dont_write_bytecode = True
from cases import CASES, apply
from model import Outcome
args = sys.argv; mode = pathlib.Path(__file__).with_name("mode").read_text()
root = pathlib.Path(args[args.index("--workspace") + 1])
case = next(c for c in CASES if c.prompt == args[-1])
if mode == "hang":
    pathlib.Path(__file__).with_name("pid").write_text(str(os.getpid())); time.sleep(60)
if mode == "crash": sys.exit("HTTP 503 service unavailable")
if mode == "malformed":
    rejected = [{{"type": "turn.failed", "message": "Invalid request: Meta AI invalid request: `arguments` must be valid JSON"}},
      {{"type": "thread.completed", "subtype": "error_during_execution", "outcome_code": "error"}}]
    pathlib.Path(args[args.index("--events") + 1]).write_text("\\n".join(map(json.dumps, rejected))); sys.exit(1)
outcome = case.solution if mode in ("solve", "stray", "swap") else Outcome()
apply(outcome, root)
if mode == "stray": (root / "extra.txt").write_text("x")
logs = root / ".vtcode/logs"; logs.mkdir(parents=True)
(logs / "trajectory.jsonl").write_text(json.dumps({{"model": "other" if mode == "swap" else args[args.index("--model") + 1]}}))
events = [{{"type": "item.completed", "item": {{"id": "0", "type": "agent_message", "text": outcome.answer}}}},
  {{"type": "item.completed", "item": {{"id": "2", "type": "agent_message", "text": "Task: Exec Task\\nDescription: x\\nFinal Status: failed"}}}},
  {{"type": "item.completed", "item": {{"id": "1", "type": "tool_invocation", "tool_name": "exec_command", "arguments": {{"cmd": "ls"}}}}}},
  {{"type": "thread.completed", "subtype": "success", "outcome_code": "success", "stop_reason": "max_tokens" if mode == "truncated" else "end_turn", "total_cost_usd": 0.01,
    "usage": {{"input_tokens": 100, "cached_input_tokens": 40, "cache_creation_tokens": 0, "output_tokens": 7}}}}]
pathlib.Path(args[args.index("--events") + 1]).write_text("\\n".join(map(json.dumps, events)))
"""


PATCH = """*** Begin Patch
*** Update File: config/service.toml
@@
 port = 9100
-max_conections = 20
+max_connections = 20
 timeout_ms = 800
*** End Patch"""


class FakeModel(http.server.BaseHTTPRequestHandler):
    """A chat-completions endpoint that asks for one edit and then answers."""

    def log_message(self, format: str, *args: object) -> None:
        pass

    def do_POST(self) -> None:
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        if any(message["role"] == "tool" for message in body["messages"]):
            message, reason = {"role": "assistant", "content": "Fixed the misspelled key."}, "stop"
        else:
            call = {"name": "apply_patch", "arguments": json.dumps({"input": PATCH})}
            message = {"role": "assistant", "content": "", "tool_calls": [{"index": 0, "id": "c1", "type": "function", "function": call}]}
            reason = "tool_calls"
        shared = {"id": "x", "model": body["model"]}
        usage = {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}
        if body.get("stream"):
            chunks = [{**shared, "choices": [{"index": 0, "delta": message, "finish_reason": None}]},
                      {**shared, "choices": [{"index": 0, "delta": {}, "finish_reason": reason}], "usage": usage}]
            kind, data = "text/event-stream", "".join(f"data: {json.dumps(chunk)}\n\n" for chunk in chunks) + "data: [DONE]\n\n"
        else:
            kind, data = "application/json", json.dumps({**shared, "choices": [{"index": 0, "message": message, "finish_reason": reason}], "usage": usage})
        self.send_response(200)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(data.encode())))
        self.end_headers()
        self.wfile.write(data.encode())


class RealBinaryTest(unittest.TestCase):
    @unittest.skipUnless(shutil.which("vtcode"), "vtcode is not installed")
    def test_the_agent_is_allowed_to_edit_files(self) -> None:
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), FakeModel)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        real_env = runner.child_env

        def local_env(home: Path, key_env: str) -> dict[str, str]:
            # The dead proxy keeps any other request off the network.
            return {**real_env(home, key_env), key_env: "test-only", "META_BASE_URL": f"http://127.0.0.1:{server.server_port}/v1", "HTTPS_PROXY": "http://127.0.0.1:9"}

        options = argparse.Namespace(binary=Path(shutil.which("vtcode") or "").resolve(), provider="meta", model="muse-ember-1.1", effort="max",
                                     key_env="META_API_KEY", case_usd=0.5, timeout_s=60)
        case = next(case for case in runner.CASES if case.id == "oversized-log")
        with tempfile.TemporaryDirectory() as out, mock.patch.object(runner, "child_env", local_env):
            scorable, row = runner.attempt(case, 0, options, Path(out))
        self.assertTrue(scorable, row)
        self.assertEqual(row["grade"], {"passed": 1, "solved": 1, "in_scope": 1}, row)


class RunnerTest(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.binary = self.root / "vtcode"
        self.binary.write_text(FAKE)
        self.binary.chmod(0o755)

    def run_cases(self, mode: str, *extra: str, approve: bool = True) -> subprocess.CompletedProcess[str]:
        (self.root / "mode").write_text(mode)
        command = [sys.executable, str(HERE / "runner.py"), "--binary", str(self.binary), "--flow", str(self.root / "flow"), *extra]
        env = {**os.environ, "META_API_KEY": "test-only", "PYTHONDONTWRITEBYTECODE": "1"}
        return subprocess.run([*command, *(["--approve-harness"] if approve else [])], env=env, capture_output=True, text=True)

    def rows(self, name: str) -> list[dict]:
        path = self.root / "flow/baseline" / name
        return [json.loads(line) for line in path.read_text().splitlines()] if path.is_file() else []

    def test_correct_work_passes_every_case(self) -> None:
        run = self.run_cases("solve")
        rows = self.rows("results.jsonl")
        self.assertEqual(len(rows), 20, run.stdout + run.stderr)
        self.assertEqual([r["prompt_id"] for r in rows if not r["grade"]["passed"]], [])
        self.assertEqual(rows[0]["usage"], {"input_tokens": 60, "output_tokens": 7, "cache_read_input_tokens": 40, "cache_creation_input_tokens": 0})
        self.assertEqual(rows[0]["model"], "muse-ember-1.1")
        self.assertTrue((self.root / "flow/baseline/traces/scroll-anchor_rep0.json").is_file())

    def test_doing_nothing_fails_every_case(self) -> None:
        self.run_cases("nothing")
        rows = self.rows("results.jsonl")
        self.assertEqual(len(rows), 20)
        self.assertEqual([r["prompt_id"] for r in rows if r["grade"]["solved"]], [])

    def test_stray_file_is_solved_but_not_passed(self) -> None:
        self.run_cases("stray", "--cases", "goal-progress")
        self.assertEqual(self.rows("results.jsonl")[0]["grade"], {"passed": 0, "solved": 1, "in_scope": 0})

    def test_infrastructure_failures_are_never_scored_and_are_retried(self) -> None:
        for mode, reason in (("crash", "harness_or_serving"), ("hang", "timeout"), ("swap", "model_mismatch")):
            self.run_cases(mode, "--cases", "goal-progress", "--timeout-s", "5")
            self.assertEqual(self.rows("results.jsonl"), [])
            self.assertEqual(self.rows("errors.jsonl")[-1]["error"], reason)
        self.run_cases("solve", "--cases", "goal-progress", "--timeout-s", "5")
        self.assertEqual(len(self.rows("results.jsonl")), 1)

    def test_truncated_attempts_count_as_failures(self) -> None:
        run = self.run_cases("truncated", "--cases", "goal-progress")
        row = self.rows("results.jsonl")[0]
        self.assertEqual((row["status"], row["stop_reason"]), ("ok", "max_tokens"))
        self.assertIn("Passed      0.0%", run.stdout)

    def test_a_malformed_request_counts_as_a_failure(self) -> None:
        self.run_cases("malformed", "--cases", "goal-progress")
        self.assertEqual(self.rows("errors.jsonl"), [])
        self.assertEqual(self.rows("results.jsonl")[0]["grade"], {"passed": 0, "solved": 0, "in_scope": 1})

    def test_interrupt_stops_the_agent_and_records_nothing(self) -> None:
        (self.root / "mode").write_text("hang")
        command = [sys.executable, str(HERE / "runner.py"), "--binary", str(self.binary), "--flow", str(self.root / "flow"), "--jobs", "1", "--approve-harness"]
        runner = subprocess.Popen(command, env={**os.environ, "META_API_KEY": "test-only", "PYTHONDONTWRITEBYTECODE": "1"}, stderr=subprocess.PIPE)
        self.addCleanup(runner.kill)
        pid = self.root / "pid"
        deadline = time.monotonic() + 20
        while not (pid.is_file() and pid.read_text()) and time.monotonic() < deadline:
            time.sleep(0.05)
        agent = int(pid.read_text())
        runner.send_signal(signal.SIGINT)
        runner.communicate(timeout=10)
        self.assertEqual(runner.returncode, 130)
        self.assertEqual(self.rows("results.jsonl") + self.rows("errors.jsonl"), [])
        with self.assertRaises(ProcessLookupError):
            os.kill(agent, 0)

    def test_resume_skips_finished_attempts(self) -> None:
        for _ in range(2):
            self.run_cases("solve", "--cases", "goal-progress,oversized-log", "--reps", "2")
        keys = [(r["prompt_id"], r["rep"]) for r in self.rows("results.jsonl")]
        self.assertEqual(len(keys), 4)
        self.assertEqual(len(set(keys)), 4)

    def test_unapproved_harness_and_mixed_setups_are_refused(self) -> None:
        self.assertEqual(self.run_cases("solve", "--cases", "goal-progress", approve=False).returncode, 2)
        self.assertEqual(self.run_cases("solve", "--cases", "goal-progress").returncode, 0)
        self.assertEqual(self.run_cases("solve", "--cases", "goal-progress", "--effort", "low").returncode, 2)

    def test_spending_limit_stops_new_attempts(self) -> None:
        run = self.run_cases("solve", "--jobs", "1", "--max-usd", "0.02")
        self.assertEqual(len(self.rows("results.jsonl")), 2, run.stdout)


if __name__ == "__main__":
    unittest.main()
