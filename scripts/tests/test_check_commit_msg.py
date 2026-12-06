"""Regression coverage for the Conventional Commits subject gate."""

import contextlib
import importlib.util
import io
import subprocess
import sys
import unittest
from pathlib import Path
from unittest import mock

SCRIPTS = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location(
    "check_commit_msg", SCRIPTS / "check_commit_msg.py"
)
module = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = module
spec.loader.exec_module(module)


class SubjectTests(unittest.TestCase):
    def test_valid_types_accepted(self):
        for subject in (
            "feat(scope): add thing",
            "fix: repair bug",
            "chore(release): 1.2.3",
        ):
            with self.subTest(subject=subject):
                self.assertIsNone(module.check_subject(subject))

    def test_invalid_subjects_rejected(self):
        for subject in ("", "bad commit here", "bench: run numbers"):
            with self.subTest(subject=subject):
                self.assertIsNotNone(module.check_subject(subject))

    def test_automation_subjects_excluded(self):
        for subject in (
            "Bump version to 1.2.3",
            "Merge pull request #1 from foo",
            "Update README",
        ):
            with self.subTest(subject=subject):
                self.assertIsNone(module.check_subject(subject))

    def test_git_failure_fails_even_in_warn_mode(self):
        failed = subprocess.CompletedProcess([], 128, "", "fatal: bad revision")
        with mock.patch.object(module.subprocess, "run", return_value=failed):
            with contextlib.redirect_stderr(io.StringIO()) as err:
                rc = module.main(["--mode", "warn", "missing-range"])
        self.assertEqual(rc, 1)
        self.assertIn("git log failed", err.getvalue())


if __name__ == "__main__":
    unittest.main()
