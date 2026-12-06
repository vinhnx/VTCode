"""Paired comparisons must distinguish change, noise, and threshold boundaries."""

import importlib.util
import io
import json
from contextlib import redirect_stdout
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

        report = paired_compare.compare(["baseline"], ["candidate"], 4, runner)
        # Two warmups per command, then two measured and two control runs per round.
        self.assertEqual(len(calls), 20)
        self.assertEqual(calls[:4], ["baseline", "candidate", "baseline", "candidate"])
        return report, calls

    def test_faster_candidate_passes_and_order_rotates(self):
        report, calls = self.compare_samples(100.0, 94.0, 100.0)
        self.assertEqual(report["verdict"], "pass")
        self.assertAlmostEqual(report["delta_pct"], -6.0)
        self.assertEqual(report["control_delta_pct"], 0.0)
        self.assertEqual(calls[4:8], ["baseline", "candidate", "baseline", "baseline"])
        self.assertEqual(calls[8:12], ["candidate", "baseline", "baseline", "baseline"])

    def test_slower_candidate_fails(self):
        report, _ = self.compare_samples(100.0, 106.0, 100.0)
        self.assertEqual(report["verdict"], "fail")
        self.assertAlmostEqual(report["delta_pct"], 6.0)

    def test_outlier_does_not_replace_the_median_with_the_mean(self):
        calls = 0

        def runner(command):
            nonlocal calls
            calls += 1
            if command[0] == "candidate":
                return 94.0
            # The first measured baseline is an outlier; warmups and controls are normal.
            return 1000.0 if calls == 5 else 100.0

        report = paired_compare.compare(["baseline"], ["candidate"], 4, runner)
        self.assertEqual(report["baseline_median_ms"], 100.0)
        self.assertEqual(report["verdict"], "pass")
        self.assertAlmostEqual(report["delta_pct"], -6.0)

    def test_pass_and_fail_boundaries_are_inclusive(self):
        passing, _ = self.compare_samples(100.0, 103.0, 100.0)
        failing, _ = self.compare_samples(100.0, 105.0, 100.0)
        self.assertEqual(passing["verdict"], "pass")
        self.assertEqual(failing["verdict"], "fail")

    def test_identical_code_drift_overrides_apparent_pass(self):
        report, _ = self.compare_samples(100.0, 90.0, 104.0)
        self.assertEqual(report["verdict"], "inconclusive")
        self.assertEqual(report["reason"], "host-noise-control-exceeded")

    def test_between_thresholds_is_inconclusive(self):
        report, _ = self.compare_samples(100.0, 104.0, 100.0)
        self.assertEqual(report["verdict"], "inconclusive")
        self.assertEqual(report["reason"], "between-pass-and-fail-limits")

    def test_inconsistent_control_and_candidate_are_inconclusive(self):
        report, _ = self.compare_samples(100.0, 104.0, 97.0)
        self.assertEqual(report["verdict"], "inconclusive")
        self.assertEqual(report["reason"], "host-noise-control-exceeded")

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
            self.assertEqual(result.returncode, 0, result.stderr)
            report = json.loads(report_path.read_text())
            self.assertEqual(report["baseline_command"], command)
            self.assertEqual(report["candidate_command"], command)
            self.assertEqual(report["rounds"], 2)
            self.assertEqual(json.loads(result.stdout), report)


if __name__ == "__main__":
    unittest.main()
