"""Session census must join chunked outputs, dedupe pairs, and merge double-reports."""

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("audit_session", Path(__file__).parents[1] / "audit_session.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


def line(outer_type, item=None):
    event = {"type": outer_type}
    if item is not None:
        event["item"] = item
    return {"schema_version": 1, "event": event}


def invocation(invocation_id, tool, arguments="__PRESENT__", **extra):
    item = {"id": invocation_id, "type": "tool_invocation", "tool_name": tool, **extra}
    if arguments != "__PRESENT__":
        item["arguments"] = arguments
    return item


def output(call_id, status="completed", text="ok"):
    return {"type": "tool_output", "call_id": call_id, "status": status, "output": text}


class AuditSessionTests(unittest.TestCase):
    maxDiff = 4000

    def analyze(self, rows, sidecars=True):
        with tempfile.TemporaryDirectory() as directory:
            session = Path(directory)
            session.joinpath("events.jsonl").write_text(
                "\n".join(row if isinstance(row, str) else json.dumps(row) for row in rows) + "\n",
                encoding="utf-8",
            )
            if sidecars:
                session.joinpath("manifest.json").write_text(
                    json.dumps({"session_id": "s1", "status": "completed", "turn_count": 1}), encoding="utf-8"
                )
                session.joinpath("goal").mkdir()
                session.joinpath("goal", "goal.json").write_text(
                    json.dumps({"objective": "do the thing"}), encoding="utf-8"
                )
                session.joinpath("index").mkdir()
                session.joinpath("index", "turns.json").write_text(
                    json.dumps({"entries": [{"turn_number": 1, "event_count": 3}]}), encoding="utf-8"
                )
            return module.analyze_session(session)

    def test_invocation_pairs_count_once_and_outputs_join_by_call_id(self):
        data = self.analyze(
            [
                line("item.started", invocation("c1", "exec_command", {"cmd": "ls  -la"})),
                line("item.updated", output("c1", "in_progress", "partial")),
                line("item.completed", invocation("c1", "exec_command", {"cmd": "ls  -la"})),
                line("item.completed", output("c1", "failed", "boom")),
            ]
        )
        self.assertEqual(data["invocation_count"], 1)
        self.assertEqual(data["tools"], [("exec_command", 1)])
        (failure,) = data["failures"]
        self.assertEqual(failure["tool"], "exec_command")
        self.assertEqual(failure["args"], "ls  -la")
        self.assertEqual(failure["output"], "boom")

    def test_background_double_report_merges_but_same_error_repeats_do_not(self):
        shared = "exit 1\npid=99"
        data = self.analyze(
            [
                line("item.started", invocation("exec1", "exec_command", {"cmd": "sleep 60"})),
                line("item.completed", output("exec1", "failed", shared)),
                line("item.started", invocation("wait1", "write_stdin", {"action": "wait"})),
                line("item.completed", output("wait1", "failed", shared)),
                line("item.started", invocation("exec2", "exec_command", {"cmd": "false"})),
                line("item.completed", output("exec2", "failed", "cap hit")),
                line("item.started", invocation("exec3", "exec_command", {"cmd": "false"})),
                line("item.completed", output("exec3", "failed", "cap hit")),
            ]
        )
        self.assertEqual(len(data["failures"]), 4)
        self.assertEqual(len(data["double_reports"]), 1)
        pairs = [sorted(group) for group in data["double_reports"]]
        wait_lines = [f["line"] for f in data["failures"] if f["tool"] == "write_stdin"]
        self.assertEqual(pairs, [[data["failures"][0]["line"], wait_lines[0]]])

    def test_tool_outcome_rates_join_outputs_by_call_id(self):
        # A small tool failing every call must not hide inside the
        # session-wide average: rates are per tool, joined by call_id.
        data = self.analyze(
            [
                line("item.started", invocation("e1", "exec_command", {"cmd": "false"})),
                line("item.completed", output("e1", "failed", "boom")),
                line("item.started", invocation("e2", "exec_command", {"cmd": "true"})),
                line("item.completed", output("e2", "completed", "ok")),
                line("item.started", invocation("t1", "task_tracker", {"action": "create"})),
                line("item.completed", output("t1", "failed", "missing items")),
                line("item.started", invocation("t2", "task_tracker", {"action": "create"})),
                line("item.completed", output("t2", "failed", "missing items again")),
            ]
        )
        self.assertEqual(
            data["tool_outcomes"],
            {"exec_command": {"failed": 1, "completed": 1}, "task_tracker": {"failed": 2}},
        )
        report = module.format_report(data)
        self.assertIn("task_tracker: completed=2 failed=2 rate=100.0%", report)
        self.assertIn("exec_command: completed=2 failed=1 rate=50.0%", report)
        # Most failures sorts first (anchor on the indented outcome lines).
        self.assertLess(report.index("\n  task_tracker:"), report.index("\n  exec_command:"))

    def test_streamed_arguments_replace_the_empty_started_row(self):
        # Streaming providers open the call without arguments, send partial
        # JSON text, and carry the parsed object only on later rows.
        def streamed(call_id, command):
            return [
                line("item.started", {"id": call_id, "type": "tool_invocation", "tool_name": "exec_command"}),
                line("item.updated", invocation(call_id, "exec_command", '{"cm')),
                line("item.completed", invocation(call_id, "exec_command", {"cmd": command})),
            ]

        data = self.analyze(
            [
                *streamed("a", "cat src/lib.rs"),
                line("item.completed", output("a", "failed", "boom")),
                *streamed("b", "cat  src/lib.rs"),
                line("item.started", invocation("c", "exec_command", '{"cm')),
            ]
        )
        self.assertEqual(data["failures"][0]["args"], "cat src/lib.rs")
        self.assertEqual(data["repeats"], [{"command": "cat src/lib.rs", "count": 2, "lines": [1, 5]}])
        self.assertEqual(data["rereads"], [{"path": "src/lib.rs", "count": 2}])
        self.assertEqual((data["exec_runs"], data["exec_redacted"]), (3, 1))

    def test_report_shows_why_a_turn_and_thread_failed(self):
        failed = {"schema_version": 1, "event": {"type": "turn.failed", "message": "Provider\nerror: 400"}}
        thread = {
            "schema_version": 1,
            "event": {"type": "thread.completed", "subtype": "error_during_execution", "stop_reason": "unknown_parameter"},
        }
        report = module.format_report(self.analyze([failed, thread]))
        self.assertIn("message=Provider error: 400", report)
        self.assertIn("stop_reason=unknown_parameter", report)

    def test_redacted_invocation_arguments_are_flagged_not_empty(self):
        data = self.analyze(
            [
                line("item.started", invocation("c9", "exec_command", None)),
                line("item.completed", output("c9", "failed", "per-file-path cap")),
            ]
        )
        (failure,) = data["failures"]
        self.assertEqual(failure["args"], "(harness-redacted retry)")

    def test_repeats_normalize_whitespace_and_flag_back_to_back(self):
        data = self.analyze(
            [
                line("item.started", invocation("a", "exec_command", {"cmd": "cargo  check"})),
                line("item.started", invocation("b", "exec_command", {"cmd": "cargo check"})),
                line("item.started", invocation("c", "exec_command", {"command": "ls"})),
                line("item.started", invocation("d", "exec_command", {"cmd": "cargo check"})),
            ]
        )
        (repeat,) = data["repeats"]
        self.assertEqual(repeat["command"], "cargo check")
        self.assertEqual(repeat["count"], 3)
        self.assertEqual(len(data["back_to_back"]), 1)
        self.assertEqual(data["exec_runs"], 4)
        self.assertEqual(data["exec_unique"], 2)

    def test_re_read_extraction_ignores_pipes_counts_and_separators(self):
        data = self.analyze(
            [
                line("item.started", invocation("a", "exec_command", {"cmd": "sed -n '1,10p' foo/bar.rs"})),
                line("item.started", invocation("b", "exec_command", {"cmd": "sed -n '11,20p' foo/bar.rs; grep x foo/bar.rs"})),
                line("item.started", invocation("c", "exec_command", {"cmd": "echo ===; cargo check 2>&1 | tail -20"})),
                line("item.started", invocation("d", "exec_command", {"cmd": "tail -n 5 docs/notes.md"})),
                line("item.started", invocation("p", "exec_command", {"cmd": "nl -ba a.rs | sed -n '1,5p' && nl b.rs | sed -n '1p' && ls"})),
                line("item.started", invocation("e", "exec_command", {"cmd": "cat src/main.rs | head -c 40"})),
            ]
        )
        rereads = {entry["path"]: entry["count"] for entry in data["rereads"]}
        self.assertEqual(rereads, {"foo/bar.rs": 2})
        for junk in ("echo", "20", "40", "bar.rs;"):
            self.assertNotIn(junk, rereads)

    def test_usage_latency_diagnostics_and_malformed_rows(self):
        data = self.analyze(
            [
                "not json",
                line("item.started", {"type": "harness"}),
                {"schema_version": 1, "event": {"type": "turn.completed", "usage": {"input_tokens": 100, "cached_input_tokens": 80, "output_tokens": 10}}},
                {"schema_version": 1, "event": {"type": "turn.failed", "usage": {"input_tokens": 50, "output_tokens": 5}}},
                line(
                    "item.completed",
                    {
                        "type": "harness",
                        "event": "tool_latency_recorded",
                        "message": "exec_command completed in 300ms",
                        "duration_ms": 300,
                    },
                ),
                line(
                    "item.completed",
                    {
                        "type": "harness",
                        "event": "tool_latency_recorded",
                        "message": "exec_command completed in ~30000ms",
                        "duration_ms": 30000,
                    },
                ),
                line(
                    "item.completed",
                    {"type": "harness", "event": "tool_latency_recorded", "message": "weird", "duration_ms": 7},
                ),
                line(
                    "item.completed",
                    {"type": "reasoning", "diagnostic": {"code": "tool.command_failed", "severity": "warning"}},
                ),
            ]
        )
        self.assertEqual(data["malformed"], 1)
        self.assertEqual((data["context_in"], data["context_out"]), (150, 15))
        self.assertEqual(data["context_cached"], 80)
        self.assertIn("cached=80 hit_rate=53.3%", module.format_report(data))
        self.assertEqual(data["latencies"]["exec_command"], [300, 30000])
        self.assertEqual(data["latencies"]["unknown"], [7])
        self.assertEqual(data["diag_codes"], [("tool.command_failed", 1)])

    def test_missing_sidecars_degrade_gracefully(self):
        data = self.analyze([line("thread.completed", None)], sidecars=False)
        self.assertEqual(data["goal"], None)
        self.assertEqual(data["turns_index"], [])

    def test_shape_malformed_rows_degrade_without_crashing(self):
        data = self.analyze(
            [
                json.dumps("just a string"),
                json.dumps({"schema_version": 1, "event": None}),
                json.dumps({"schema_version": 1, "event": {"type": "turn.completed", "usage": [1, 2]}}),
                json.dumps({"schema_version": 1, "event": {"type": "turn.started", "context": "oops"}}),
                line(
                    "item.completed",
                    {"type": "harness", "event": "tool_latency_recorded", "message": None, "duration_ms": 5},
                ),
            ]
        )
        self.assertEqual(data["malformed"], 2)
        self.assertEqual(data["latencies"]["unknown"], [5])
        report = module.format_report(data)
        self.assertIn("2 malformed", report)

    def test_report_renders_statuses_turn_outcomes_and_verdict(self):
        data = self.analyze(
            [
                line("item.started", invocation("c1", "exec_command", {"cmd": "ok"})),
                line("item.completed", output("c1", "completed", "fine")),
                line("item.started", invocation("c2", "exec_command", {"cmd": "bad"})),
                line("item.completed", output("c2", "failed", "boom")),
                {"schema_version": 1, "event": {"type": "turn.failed", "usage": {"input_tokens": 7}}},
                {
                    "schema_version": 1,
                    "event": {
                        "type": "thread.completed",
                        "subtype": "success",
                        "result": "done",
                        "usage": {"input_tokens": 9, "output_tokens": 1},
                    },
                },
            ]
        )
        self.assertEqual(data["output_statuses"], {"completed": 1, "failed": 1})
        report = module.format_report(data)
        self.assertIn("outputs: completed=1, failed=1", report)
        self.assertIn("turn.failed", report)
        self.assertIn("thread verdict", report)
        self.assertIn("turns total: input=7 cached=0 hit_rate=0.0% output=0", report)

    def test_cli_rejects_bad_invocation_and_missing_directory(self):
        script = str(Path(module.__file__))
        missing = subprocess.run([sys.executable, script, "/nonexistent-dir"], capture_output=True, text=True)
        self.assertEqual(missing.returncode, 2)
        self.assertIn("no events.jsonl", missing.stderr)
        usage = subprocess.run([sys.executable, script], capture_output=True, text=True)
        self.assertEqual(usage.returncode, 2)
        self.assertIn("Usage:", usage.stderr)


if __name__ == "__main__":
    unittest.main()
