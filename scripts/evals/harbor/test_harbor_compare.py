from __future__ import annotations

import http.client
import io
import json
import socket
import subprocess
import sys
import tempfile
import time
import tomllib
import unittest
from datetime import UTC, datetime
from pathlib import Path
from typing import ClassVar
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import compare
import meter

SATURDAY = datetime(2026, 12, 26, 2, tzinfo=UTC)
WEDNESDAY_PEAK = datetime(2026, 12, 30, 2, tzinfo=UTC)
WEDNESDAY_AFTER_PEAK = datetime(2026, 12, 30, 4, tzinfo=UTC)


class FakeUpstream(io.BytesIO):
    status = 200
    headers: ClassVar[dict[str, str]] = {"Content-Type": "text/event-stream"}


class MeterTests(unittest.TestCase):
    def start(self, cap: float) -> tuple[meter.Ledger, http.client.HTTPConnection]:
        ledger = meter.Ledger(cap_usd=cap)
        server = meter.serve(ledger, "real-key", "sandbox-token", "deepseek-flash", "low")
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        connection = http.client.HTTPConnection("127.0.0.1", server.server_port, timeout=10)
        self.addCleanup(connection.close)
        return ledger, connection

    def post(self, connection: http.client.HTTPConnection, token: str) -> tuple[int, bytes]:
        body = json.dumps({"model": "other", "stream": True, "messages": []})
        connection.request("POST", "/v1/chat/completions", body, {"Authorization": f"Bearer {token}"})
        response = connection.getresponse()
        return response.status, response.read()

    def test_the_container_forwarder_reaches_the_meter_under_its_own_host_name(self) -> None:
        ledger, connection = self.start(cap=1)
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            local_port = probe.getsockname()[1]
        script = Path(compare.__file__).with_name("forward.pl")
        forwarder = subprocess.Popen(["perl", script, str(local_port), "localhost", str(connection.port)])
        self.addCleanup(forwarder.wait)
        self.addCleanup(forwarder.terminate)
        for _ in range(100):
            with socket.socket() as probe:
                if probe.connect_ex(("127.0.0.1", local_port)) == 0:
                    break
            time.sleep(0.05)
        hosts = []
        send = meter.BaseHTTPRequestHandler.parse_request

        def record_host(handler: meter.BaseHTTPRequestHandler) -> bool:
            parsed = send(handler)
            hosts.append(handler.headers.get("Host"))
            return parsed

        stream = b"data: " + b"x" * 200_000 + b"\n\n"
        with (
            mock.patch.object(meter.BaseHTTPRequestHandler, "parse_request", record_host),
            mock.patch.object(meter.urllib.request, "urlopen", side_effect=lambda *_, **__: FakeUpstream(stream)),
        ):
            for _ in range(2):
                through = http.client.HTTPConnection("127.0.0.1", local_port, timeout=10)
                self.addCleanup(through.close)
                self.assertEqual(self.post(through, "sandbox-token"), (200, stream))
        self.assertEqual(hosts, [f"localhost:{connection.port}"] * 2)
        self.assertEqual(len(ledger.calls), 2)

    def test_price_counts_cached_tokens_once_and_doubles_at_peak(self) -> None:
        usage = {"prompt_tokens": 3_000_000, "prompt_cache_hit_tokens": 1_000_000, "completion_tokens": 1_000_000}
        self.assertAlmostEqual(meter.cost_usd(usage, SATURDAY), 0.903)
        self.assertAlmostEqual(meter.cost_usd(usage, WEDNESDAY_PEAK), 1.806)
        self.assertAlmostEqual(meter.cost_usd(usage, WEDNESDAY_AFTER_PEAK), 0.903)

    def test_request_gets_the_real_key_model_and_effort_then_stops_at_the_cap(self) -> None:
        stream = (
            b'data: {"choices":[]}\n\ndata: {"usage":{"prompt_tokens":10,"completion_tokens":2}}\n\ndata: [DONE]\n\n'
        )
        ledger, connection = self.start(cap=0.0000001)
        with mock.patch.object(meter.urllib.request, "urlopen", return_value=FakeUpstream(stream)) as urlopen:
            status, body = self.post(connection, "sandbox-token")
            self.assertEqual((status, body), (200, stream))
            sent = urlopen.call_args.args[0]
            payload = json.loads(sent.data)
            self.assertEqual(sent.get_header("Authorization"), "Bearer real-key")
            self.assertEqual((payload["model"], payload["reasoning_effort"]), ("deepseek-flash", "low"))
            connection.close()
            status, _ = self.post(connection, "sandbox-token")
            self.assertEqual(status, 402)
            self.assertEqual(urlopen.call_count, 1)
        self.assertEqual(ledger.calls[0]["usage"], {"prompt_tokens": 10, "completion_tokens": 2})

    def test_wrong_token_never_reaches_the_provider(self) -> None:
        _, connection = self.start(cap=1)
        with mock.patch.object(meter.urllib.request, "urlopen") as urlopen:
            self.assertEqual(self.post(connection, "guess")[0], 401)
            urlopen.assert_not_called()

    def test_a_stream_without_usage_is_still_charged(self) -> None:
        ledger, connection = self.start(cap=1)
        with mock.patch.object(meter.urllib.request, "urlopen", return_value=FakeUpstream(b"data: {}\n" * 40)):
            self.post(connection, "sandbox-token")
        self.assertTrue(ledger.calls[0]["estimated"])
        self.assertGreater(ledger.spent_usd, 0)

    def test_spending_survives_a_run_that_never_finished_its_trial(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "spend.jsonl"
            interrupted = meter.Ledger.open(path, cap_usd=5)
            interrupted.record({"completion_tokens": 1_000_000}, estimated=False)
            interrupted.record({"completion_tokens": 500_000}, estimated=False)
            with path.open("a") as handle:
                handle.write('{"cost_usd": 1')  # Killed while writing.

            resumed = meter.Ledger.open(path, cap_usd=5)
            self.assertGreater(interrupted.spent_usd, 0)
            self.assertAlmostEqual(resumed.spent_usd, interrupted.spent_usd)
            resumed.record({"completion_tokens": 1_000_000}, estimated=False)
            self.assertAlmostEqual(meter.Ledger.open(path, cap_usd=5).spent_usd, resumed.spent_usd)


class CompareTests(unittest.TestCase):
    def test_a_rerun_never_reuses_the_folder_of_an_interrupted_trial(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            jobs = Path(folder)
            first = compare.new_job_name(jobs, "task", "candidate")
            (jobs / first).mkdir()
            second = compare.new_job_name(jobs, "task", "candidate")
            self.assertNotEqual(first, second)
            self.assertFalse((jobs / second).exists())

    def test_config_matches_the_leaderboard_settings(self) -> None:
        config = tomllib.loads(compare.lite_config("http://host:1/v1"))
        provider = config["custom_providers"][0]
        self.assertEqual(provider["base_url"], "http://host:1/v1")
        self.assertEqual((provider["context_window"], provider["max_tokens"]), (1048576, 262144))
        self.assertTrue(config["automation"]["full_auto"]["enabled"])
        self.assertEqual(config["commands"]["allow_list"], [])
        self.assertNotIn("max_turns", config["automation"]["full_auto"])

    def test_the_sample_does_not_depend_on_input_order(self) -> None:
        names = [f"task-{index}" for index in range(50)]
        picked = compare.pick_tasks(names, 12)
        self.assertEqual(picked, compare.pick_tasks(names[::-1], 12))
        self.assertEqual(picked[:2], compare.pick_tasks(names, 2))
        self.assertEqual(len(set(picked)), 12)

    def test_events_report_turns_outcome_and_repeated_reads(self) -> None:
        def read(path: str) -> str:
            item = {
                "type": "tool_invocation",
                "tool_name": "exec_command",
                "arguments": {"cmd": f"cat {path}"},
                "context": {"activity": "inspection"},
            }
            return json.dumps({"type": "item.completed", "item": item})

        end = {"type": "thread.completed", "num_turns": 100, "outcome_code": "turn_limit_reached"}
        summary = compare.summarize_events([read("a"), read("b"), read("a"), json.dumps(end), '{"type": "item.comp'])
        self.assertEqual(
            summary,
            {"turns": 100, "outcome": "turn_limit_reached", "inspections": 3, "most_repeated_inspection": 2},
        )
        self.assertEqual(compare.summarize_events([])["outcome"], "no_result")



class RunTests(unittest.TestCase):
    def test_a_trial_that_never_called_the_model_stops_the_run_and_is_not_recorded(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "tasks.json").write_text('["a", "b"]')
            argv = ["compare.py", "--deep-swe", folder, "--baseline", "old", "--candidate", "new"]
            argv += ["--tasks-file", str(root / "tasks.json"), "--output", str(root / "out")]
            head = mock.Mock(stdout=compare.DEEP_SWE_COMMIT)
            row = {"task": "a", "build": "baseline", "harbor_exit": 1}
            with (
                mock.patch.object(sys, "argv", argv),
                mock.patch.dict(compare.os.environ, {"DEEPSEEK_API_KEY": "test"}),
                mock.patch.object(compare.subprocess, "run", return_value=head),
                mock.patch.object(compare.meter, "serve"),
                mock.patch.object(compare, "run_trial", return_value=row) as run_trial,
                self.assertRaisesRegex(SystemExit, "no model call"),
            ):
                compare.main()
            self.assertEqual(run_trial.call_count, 1)
            self.assertFalse((root / "out" / "results.jsonl").exists())


if __name__ == "__main__":
    unittest.main()
