"""Paired comparisons must distinguish change, noise, and threshold boundaries."""

import importlib.util
import io
import json
import math
import os
import random
import signal
import time
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock


SCRIPT = Path(__file__).resolve().parents[1] / "perf/paired_compare.py"
SPEC = importlib.util.spec_from_file_location("paired_compare", SCRIPT)
assert SPEC is not None and SPEC.loader is not None
paired_compare = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(paired_compare)


class PairedCompareTests(unittest.TestCase):
    def test_timed_run_does_not_inherit_stdin(self):
        with mock.patch.object(paired_compare.subprocess, "Popen") as popen:
            process = popen.return_value
            process.wait.return_value = 0
            process.returncode = 0
            with mock.patch.object(
                paired_compare.time, "perf_counter", side_effect=[1.0, 1.25]
            ):
                duration = paired_compare.timed_run(["baseline"])

        self.assertEqual(duration, 250.0)
        options = (
            {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}
            if os.name == "nt"
            else {"start_new_session": True}
        )
        popen.assert_called_once_with(
            ["baseline"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            **options,
        )
        process.wait.assert_called_once_with(timeout=None)

    def test_timeout_kills_the_posix_process_group_and_reaps_it(self):
        expected_signal = mock.sentinel.sigkill
        process = mock.Mock(pid=1234)
        process.wait.side_effect = [
            subprocess.TimeoutExpired(["baseline"], 1.0),
            0,
        ]
        with mock.patch.object(paired_compare.os, "name", "posix"):
            with mock.patch.object(
                paired_compare.signal, "SIGKILL", expected_signal, create=True
            ):
                with mock.patch.object(
                    paired_compare.subprocess, "Popen", return_value=process
                ):
                    with mock.patch.object(paired_compare.os, "killpg") as killpg:
                        with self.assertRaises(subprocess.TimeoutExpired):
                            paired_compare.run_command(["baseline"], 1.0)
        killpg.assert_called_once_with(1234, expected_signal)
        process.kill.assert_called_once_with()
        self.assertEqual(
            process.wait.call_args_list, [mock.call(timeout=1.0), mock.call()]
        )

    def test_timeout_uses_taskkill_for_the_windows_process_tree(self):
        process = mock.Mock(pid=1234)
        process.wait.side_effect = [
            subprocess.TimeoutExpired(["baseline"], 1.0),
            0,
        ]
        with mock.patch.object(paired_compare.os, "name", "nt"):
            with mock.patch.object(
                subprocess, "CREATE_NEW_PROCESS_GROUP", 512, create=True
            ):
                with mock.patch.object(
                    paired_compare.subprocess, "Popen", return_value=process
                ) as popen:
                    with mock.patch.object(paired_compare.subprocess, "run") as run:
                        with self.assertRaises(subprocess.TimeoutExpired):
                            paired_compare.run_command(["baseline"], 1.0)
        self.assertEqual(popen.call_args.kwargs["creationflags"], 512)
        run.assert_called_once_with(
            ["taskkill", "/PID", "1234", "/T", "/F"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        )
        process.kill.assert_called_once_with()

    def test_invalid_timeouts_are_rejected_before_running(self):
        for timeout in (0, -1, float("nan"), float("inf")):
            with self.subTest(timeout=timeout):
                runner = mock.Mock()
                with self.assertRaisesRegex(ValueError, "finite and greater than zero"):
                    paired_compare.compare(
                        ["baseline"], ["candidate"], 2, runner, timeout=timeout
                    )
                runner.assert_not_called()

    def test_cli_rejects_invalid_timeouts_before_running(self):
        for timeout in ("0", "-1", "nan", "inf", "not-a-number"):
            with self.subTest(timeout=timeout):
                with mock.patch.object(paired_compare, "compare") as compare:
                    with redirect_stderr(io.StringIO()) as stderr:
                        with self.assertRaises(SystemExit) as raised:
                            paired_compare.main(
                                [
                                    "--timeout",
                                    timeout,
                                    "--",
                                    "baseline",
                                    "--",
                                    "candidate",
                                ]
                            )
                self.assertEqual(raised.exception.code, 2)
                self.assertIn("--timeout", stderr.getvalue())
                compare.assert_not_called()

    def test_timeout_is_forwarded_and_recorded(self):
        runner = mock.Mock(return_value=10.0)
        report = paired_compare.compare(
            ["baseline"], ["candidate"], 2, runner, timeout=2.5
        )
        self.assertEqual(report["timeout_seconds"], 2.5)
        self.assertEqual(runner.call_count, 12)

    @unittest.skipIf(os.name == "nt", "POSIX process-group integration test")
    def test_timeout_terminates_a_real_child_process(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-paired-tree-") as directory:
            root = Path(directory)
            parent_file = root / "parent.pid"
            child_file = root / "child.pid"
            parent_code = (
                "import subprocess, sys, time\n"
                f"child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)'])\n"
                f"open({str(child_file)!r}, 'w').write(str(child.pid))\n"
                f"open({str(parent_file)!r}, 'w').write(str(__import__('os').getpid()))\n"
                "time.sleep(30)\n"
            )
            with self.assertRaises(subprocess.TimeoutExpired):
                paired_compare.timed_run(
                    [sys.executable, "-c", parent_code], timeout=1.0
                )
            self.assertTrue(parent_file.exists())
            child_pid = int(child_file.read_text())
            deadline = time.monotonic() + 3.0
            while time.monotonic() < deadline:
                result = subprocess.run(
                    ["ps", "-o", "stat=", "-p", str(child_pid)],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                state = result.stdout.strip()
                if not state or state.startswith("Z"):
                    break
                time.sleep(0.02)
            else:
                self.fail(f"child {child_pid} survived the process-group timeout")

    def compare_samples(self, baseline_ms, candidate_ms, control_second_ms=None):
        calls = []

        def runner(command):
            calls.append(command[0])
            if command[0] == "candidate":
                return candidate_ms
            # Controls follow each measured pair; the second control gets the
            # independently supplied value so A/A drift is observable.
            if len(calls) > 4 and (len(calls) - 5) % 4 == 3:
                return control_second_ms
            return baseline_ms

        report = paired_compare.compare(
            ["baseline"], ["candidate"], 6, runner, seed=7
        )
        # Two warmups per command, then two measured and two control runs per round.
        self.assertEqual(len(calls), 28)
        self.assertEqual(calls[:4], ["baseline", "candidate", "baseline", "candidate"])
        return report, calls

    def test_faster_candidate_passes_and_order_rotates(self):
        report, calls = self.compare_samples(100.0, 94.0, 100.0)
        self.assertEqual(report["verdict"], "pass")
        self.assertEqual(report["reason"], "better-than-baseline")
        self.assertEqual(report["detail"], "better")
        self.assertAlmostEqual(report["delta_pct"], -6.0)
        self.assertEqual(report["control_delta_pct"], 0.0)
        self.assertAlmostEqual(report["paired"]["hl_ratio"], 0.94)
        self.assertEqual(report["paired"]["ci95_ratio"], [0.94, 0.94])
        # Seeded shuffle: every round runs one of each command, in the seeded order.
        expected_rng = random.Random(7)
        expected_order = [
            "candidate_first" if expected_rng.random() < 0.5 else "baseline_first"
            for _ in range(6)
        ]
        self.assertEqual(report["round_order"], expected_order)
        self.assertEqual(report["seed"], 7)
        for index, order in enumerate(expected_order):
            pair = calls[4 + index * 4 : 6 + index * 4]
            self.assertEqual(sorted(pair), ["baseline", "candidate"], order)

    def test_slower_candidate_fails(self):
        report, _ = self.compare_samples(100.0, 106.0, 100.0)
        self.assertEqual(report["verdict"], "fail")
        self.assertEqual(report["reason"], "worse-than-baseline")
        self.assertAlmostEqual(report["delta_pct"], 6.0)

    def test_outlier_does_not_replace_the_median_with_the_mean(self):
        baseline_calls = 0

        def runner(command):
            nonlocal baseline_calls
            if command[0] == "candidate":
                return 94.0
            baseline_calls += 1
            # The third baseline invocation is the first measured round (the
            # first two are warmups); controls and later rounds are normal.
            return 1000.0 if baseline_calls == 3 else 100.0

        report = paired_compare.compare(
            ["baseline"], ["candidate"], 6, runner, seed=7
        )
        self.assertEqual(report["baseline_median_ms"], 100.0)
        self.assertEqual(report["verdict"], "pass")
        self.assertAlmostEqual(report["delta_pct"], -6.0)

    def test_pass_and_fail_boundaries_are_inclusive(self):
        passing, _ = self.compare_samples(100.0, 103.0, 100.0)
        failing, _ = self.compare_samples(100.0, 105.0, 100.0)
        self.assertEqual(passing["verdict"], "pass")
        self.assertEqual(passing["reason"], "parity-within-margin")
        self.assertEqual(failing["verdict"], "fail")
        self.assertEqual(failing["reason"], "worse-than-baseline")

    def test_identical_code_drift_overrides_apparent_pass(self):
        report, _ = self.compare_samples(100.0, 90.0, 104.0)
        self.assertEqual(report["verdict"], "inconclusive")
        self.assertEqual(report["reason"], "host-noise-control-exceeded")

    def test_noisy_candidate_inside_margin_is_inconclusive(self):
        measured = iter([92.0, 116.0, 98.0, 110.0, 104.0, 108.0])
        candidate_calls = 0

        def runner(command):
            nonlocal candidate_calls
            if command[0] == "baseline":
                return 100.0
            candidate_calls += 1
            if candidate_calls <= 2:
                return 104.0
            return next(measured)

        report = paired_compare.compare(
            ["baseline"], ["candidate"], 6, runner, seed=7
        )
        self.assertEqual(report["verdict"], "inconclusive")
        self.assertEqual(report["reason"], "insufficient-evidence")

    def test_negative_control_drift_overrides_apparent_pass(self):
        report, _ = self.compare_samples(100.0, 94.0, 96.0)
        self.assertEqual(report["verdict"], "inconclusive")
        self.assertEqual(report["reason"], "host-noise-control-exceeded")

    def test_large_true_effect_is_not_masked_by_control_spread(self):
        report, _ = self.compare_samples(100.0, 130.0, 100.0)
        self.assertEqual(report["verdict"], "fail")
        self.assertEqual(report["reason"], "worse-than-baseline")
        self.assertGreater(report["spread_pct"], 6.0)

    def test_single_round_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "at least 2"):
            paired_compare.compare(["baseline"], ["candidate"], 1)

    def test_command_failure_is_not_a_successful_comparison(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-paired-test-") as directory:
            result = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--rounds",
                    "2",
                    "--",
                    sys.executable,
                    "-c",
                    "pass",
                    "--",
                    sys.executable,
                    "-c",
                    "raise SystemExit(7)",
                ],
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(result.returncode, 2)
            self.assertIn("paired_compare:", result.stderr)
            self.assertEqual(result.stdout, "")

    def test_cli_timeout_returns_inconclusive_without_a_report(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-paired-test-") as directory:
            report_path = Path(directory) / "report.json"
            result = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--rounds",
                    "2",
                    "--timeout",
                    "0.1",
                    "--report",
                    str(report_path),
                    "--",
                    sys.executable,
                    "-c",
                    "import time; time.sleep(30)",
                    "--",
                    sys.executable,
                    "-c",
                    "pass",
                ],
                capture_output=True,
                text=True,
                timeout=5,
            )
            self.assertEqual(result.returncode, 2)
            self.assertIn("timed out", result.stderr)
            self.assertEqual(result.stdout, "")
            self.assertFalse(report_path.exists())

    def test_cli_maps_a_fail_verdict_to_exit_one(self):
        output = io.StringIO()
        with mock.patch.object(
            paired_compare, "compare", return_value={"verdict": "fail"}
        ):
            with redirect_stdout(output):
                status = paired_compare.main(["--", "baseline", "--", "candidate"])
        self.assertEqual(status, 1)
        self.assertEqual(json.loads(output.getvalue()), {"verdict": "fail"})

    def test_report_replacement_is_atomic_and_private(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-paired-test-") as directory:
            destination = Path(directory) / "report.json"
            destination.write_text("old report\n")
            with mock.patch.object(
                paired_compare.os,
                "replace",
                side_effect=OSError("simulated replace failure"),
            ):
                with self.assertRaisesRegex(OSError, "simulated replace failure"):
                    paired_compare.write_report(str(destination), {"new": True})
            self.assertEqual(destination.read_text(), "old report\n")
            self.assertEqual(list(Path(directory).iterdir()), [destination])

            paired_compare.write_report(str(destination), {"new": True})
            self.assertEqual(json.loads(destination.read_text()), {"new": True})
            self.assertEqual(list(Path(directory).iterdir()), [destination])
            if sys.platform != "win32":
                self.assertEqual(destination.stat().st_mode & 0o777, 0o600)

    def test_report_write_failure_does_not_print_success_json(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-paired-test-") as directory:
            result = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--rounds",
                    "2",
                    "--report",
                    str(Path(directory) / "missing" / "report.json"),
                    "--",
                    sys.executable,
                    "-c",
                    "pass",
                    "--",
                    sys.executable,
                    "-c",
                    "pass",
                ],
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(result.returncode, 2)
            self.assertIn("paired_compare:", result.stderr)
            self.assertEqual(result.stdout, "")

    def test_cli_writes_report_and_preserves_argument_boundaries(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-paired-test-") as directory:
            report_path = Path(directory) / "report.json"
            command = [sys.executable, "-c", "pass"]
            result = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--rounds",
                    "2",
                    "--report",
                    str(report_path),
                    "--",
                    *command,
                    "--",
                    *command,
                ],
                capture_output=True,
                text=True,
                timeout=20,
            )
            # The commands are deliberately trivial, so host noise can still make
            # the A/A control inconclusive. This test covers argument boundaries
            # and report output, not a timing verdict.
            self.assertIn(result.returncode, (0, 2), result.stderr)
            report = json.loads(report_path.read_text())
            self.assertEqual(
                result.returncode,
                {"pass": 0, "fail": 1, "inconclusive": 2}[report["verdict"]],
            )
            self.assertEqual(report["baseline_command"], command)
            self.assertEqual(report["candidate_command"], command)
            self.assertEqual(report["rounds"], 2)
            self.assertEqual(json.loads(result.stdout), report)

    def test_pilot_rounds_report_effect_without_verdict(self):
        def runner(command):
            return 94.0 if command[0] == "candidate" else 100.0

        report = paired_compare.compare(
            ["baseline"], ["candidate"], 3, runner, seed=7
        )
        self.assertEqual(report["verdict"], "inconclusive")
        self.assertEqual(report["reason"], "too-few-rounds-for-exact-interval")
        self.assertAlmostEqual(report["paired"]["hl_ratio"], 0.94)
        self.assertIsNone(report["paired"]["ci95_ratio"])
        self.assertEqual(
            report["paired"]["log_ratio_range"],
            [math.log(0.94), math.log(0.94)],
        )

    def test_wilcoxon_exact_table_at_six_rounds(self):
        result = paired_compare.wilcoxon_p_values(
            [0.01, 0.02, 0.03, 0.04, 0.05, 0.06]
        )
        self.assertEqual(result["method"], "exact")
        self.assertAlmostEqual(result["p_two_sided"], 2 / 64)

    def test_exact_95_interval_needs_six_rounds(self):
        five = paired_compare.paired_analysis([0.01, -0.02, 0.03, 0.005, -0.01])
        six = paired_compare.paired_analysis(
            [0.01, -0.02, 0.03, 0.005, -0.01, 0.02]
        )
        self.assertIsNone(five["ci95_ratio"])
        self.assertIsNotNone(five["ci90_ratio"])
        self.assertIsNotNone(six["ci95_ratio"])

    def test_hl_interval_above_exact_limit_uses_normal_cut(self):
        # n=40 distinct diffs: the exact table would be cubic to build, so
        # the interval comes from the normal cut and must bracket the HL.
        diffs = [index * 0.001 - 0.02 for index in range(40)]
        analysis = paired_compare.paired_analysis(diffs)
        ci95 = analysis["ci95_ratio"]
        self.assertIsNotNone(ci95)
        self.assertLessEqual(ci95[0], analysis["hl_ratio"])
        self.assertLessEqual(analysis["hl_ratio"], ci95[1])
        self.assertLess(ci95[0], ci95[1])

    def test_hl_estimate_matches_independent_brute_force(self):
        diffs = [0.03, -0.01, 0.005, 0.02, -0.04, 0.012]
        pairwise = sorted(
            (diffs[i] + diffs[j]) / 2.0
            for i in range(len(diffs))
            for j in range(i, len(diffs))
        )
        count = len(pairwise)
        expected = (
            pairwise[count // 2]
            if count % 2
            else (pairwise[count // 2 - 1] + pairwise[count // 2]) / 2.0
        )
        analysis = paired_compare.paired_analysis(diffs)
        self.assertAlmostEqual(analysis["hl_ratio"], math.exp(expected))

    def test_retry_once_recovers_and_counts_invalid_attempt(self):
        candidate_calls = 0
        failed_once = False

        def runner(command):
            nonlocal candidate_calls, failed_once
            if command[0] == "candidate":
                candidate_calls += 1
                # Fail the first measured candidate run, not a warmup.
                if candidate_calls > 2 and not failed_once:
                    failed_once = True
                    raise subprocess.CalledProcessError(3, command)
                return 94.0
            return 100.0

        report = paired_compare.compare(
            ["baseline"], ["candidate"], 6, runner, seed=7
        )
        self.assertEqual(report["invalid_attempts"], {"baseline": 0, "candidate": 1})
        self.assertEqual(report["verdict"], "pass")

    def test_seed_makes_round_order_reproducible(self):
        sequences = []
        for _ in range(2):
            calls = []

            def runner(command):
                calls.append(command[0])
                return 100.0

            report = paired_compare.compare(
                ["baseline"], ["candidate"], 6, runner, seed=99
            )
            sequences.append((list(calls), list(report["round_order"])))
        self.assertEqual(sequences[0], sequences[1])

    def test_nonpositive_duration_is_rejected(self):
        def runner(command):
            return 0.0 if command[0] == "candidate" else 100.0

        with self.assertRaisesRegex(ValueError, "finite and positive"):
            paired_compare.compare(["baseline"], ["candidate"], 6, runner, seed=7)

    def test_plan_rounds_from_tight_pilot(self):
        plan = paired_compare.plan_rounds([0.01, -0.005, 0.02], sims=200, seed=1)
        self.assertFalse(plan["zero_variance"])
        self.assertGreater(plan["sd_planning_log"], plan["sd_measured_log"])
        self.assertIsNotNone(plan["rounds_recommended"])
        self.assertGreaterEqual(plan["rounds_recommended"], 6)

    def test_plan_rounds_two_value_pilot_uses_exact_chi2(self):
        # df=1 boundary: the Wilson-Hilferty cubic collapses there, so the
        # planner must use the exact percentile (factor ~16x, not ~30000x).
        plan = paired_compare.plan_rounds([0.0, 0.02], sims=20, seed=1)
        self.assertAlmostEqual(
            plan["sd_planning_log"] / plan["sd_measured_log"],
            math.sqrt(1.0 / 0.003932140028544284),
            places=6,
        )

    def test_plan_rounds_flags_zero_variance_pilot(self):
        plan = paired_compare.plan_rounds([0.01, 0.01, 0.01], sims=20)
        self.assertTrue(plan["zero_variance"])
        self.assertIsNone(plan["rounds_recommended"])

    def test_plan_from_paired_report_file(self):
        candidate_values = iter([99.0, 102.0, 101.0, 100.0, 103.0, 99.0])

        def runner(command):
            if command[0] == "baseline":
                return 100.0
            return next(candidate_values, 101.0)

        report = paired_compare.compare(
            ["baseline"], ["candidate"], 3, runner, seed=7
        )
        with tempfile.TemporaryDirectory(prefix="vtcode-paired-plan-") as directory:
            path = Path(directory) / "pilot.json"
            path.write_text(json.dumps(report), encoding="utf-8")
            plan = paired_compare._plan_from_report(str(path), sims=50, seed=1)
        self.assertEqual(plan["pilot_rounds"], 3)


if __name__ == "__main__":
    unittest.main()
