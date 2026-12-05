#!/usr/bin/env python3
"""Prove compatibility checks preserve Cargo failures when output is truncated."""

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


class CompatibilityVerifierTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="compatibility-verifiers-")
        self.root = Path(self._tmp.name)
        scripts = self.root / "scripts"
        scripts.mkdir()
        shutil.copy2(ROOT / "scripts" / "check_compatibility.sh", scripts)
        (self.root / "rust-toolchain.toml").write_text(
            '[toolchain]\nchannel = "1.100.1"\n', encoding="utf-8"
        )
        (self.root / "Cargo.toml").write_text(
            '[package]\nname = "fixture"\nedition = "2024"\nrust-version = "1.100.1"\n',
            encoding="utf-8",
        )
        (self.root / "clippy.toml").write_text('msrv = "1.100.1"\n', encoding="utf-8")
        (self.root / "Dockerfile.build").write_text(
            "FROM rust:1.100.1-slim-bookworm@sha256:fixture AS builder\n",
            encoding="utf-8",
        )
        (self.root / ".github" / "workflows").mkdir(parents=True)
        for crate in ("vtcode-core", "vtcode-config", "vtcode-exec-events"):
            (self.root / crate).mkdir()
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        self.write_executable(
            bin_dir / "cargo",
            """#!/bin/sh
if [ "$1" = clippy ]; then
    echo "clippy-diagnostic"
    i=0
    while [ "$i" -lt 30 ]; do
        echo "clippy-detail-$i"
        i=$((i + 1))
    done
    exit "${FAKE_CLIPPY_STATUS:-0}"
fi
if [ "$1" = check ]; then
    echo "check-diagnostic"
    status="${FAKE_CHECK_STATUS:-0}"
    if [ "${FAKE_CHECK_FAILURE_MODE:-}" = no_default ] && [ "$2" = "--workspace" ] && [ "$3" = "--no-default-features" ]; then
        status=17
    fi
    if [ "${FAKE_CHECK_FAILURE_MODE:-}" = individual ] && [ "$2" = "-p" ]; then
        status=17
    fi
    exit "$status"
fi
echo "cargo-$1-passed"
""",
        )
        self.write_executable(bin_dir / "cargo-msrv", "#!/bin/sh\nexit 0\n")
        self.write_executable(
            bin_dir / "rustc", "#!/bin/sh\necho 'rustc 1.100.1 (fixture)'\n"
        )
        self.write_executable(
            bin_dir / "rustup",
            '#!/bin/sh\nif [ "$1" = target ] && [ "$2" = list ]; then echo aarch64-apple-darwin; fi\n',
        )
        self.env = os.environ.copy()
        self.env["PATH"] = f"{bin_dir}{os.pathsep}{self.env['PATH']}"
        self.env.pop("FAKE_CLIPPY_STATUS", None)
        self.env.pop("FAKE_CHECK_STATUS", None)
        self.env.pop("FAKE_CHECK_FAILURE_MODE", None)

    def tearDown(self):
        self._tmp.cleanup()

    @staticmethod
    def write_executable(path: Path, contents: str):
        path.write_text(contents, encoding="utf-8")
        path.chmod(0o755)

    def run_checker(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["bash", str(self.root / "scripts" / "check_compatibility.sh"), *args],
            cwd=self.root,
            env=self.env,
            text=True,
            capture_output=True,
            check=False,
        )

    def test_passing_verifiers_keep_the_checker_successful(self):
        result = self.run_checker("--msrv")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("Clippy checks passed", result.stdout)
        self.assertIn("All critical compatibility checks passed", result.stdout)

    def test_failed_clippy_is_not_masked_by_output_truncation(self):
        self.env["FAKE_CLIPPY_STATUS"] = "42"
        result = self.run_checker("--msrv")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("clippy-detail-20", result.stdout)
        self.assertIn("clippy-detail-29", result.stdout)
        self.assertNotIn("clippy-detail-0\n", result.stdout)
        self.assertIn("Clippy checks failed", result.stdout)
        self.assertIn("Some compatibility checks failed", result.stdout)

    def test_failed_cargo_check_is_not_masked_by_output_truncation(self):
        self.env["FAKE_CHECK_STATUS"] = "17"
        result = self.run_checker("--features")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("check-diagnostic", result.stdout)
        self.assertIn("Default features build failed", result.stdout)
        self.assertIn("Some compatibility checks failed", result.stdout)

    def test_failed_no_default_features_check_is_fatal(self):
        self.env["FAKE_CHECK_FAILURE_MODE"] = "no_default"
        result = self.run_checker("--features")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("Default features build successfully", result.stdout)
        self.assertIn("All features build successfully", result.stdout)
        self.assertIn("No default features build failed", result.stdout)
        self.assertIn("Some compatibility checks failed", result.stdout)

    def test_failed_individual_feature_check_is_fatal(self):
        self.env["FAKE_CHECK_FAILURE_MODE"] = "individual"
        result = self.run_checker("--features")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("vtcode-core features failed", result.stdout)
        self.assertIn("Some compatibility checks failed", result.stdout)

    def test_failed_target_workspace_check_is_fatal(self):
        self.env["FAKE_CHECK_STATUS"] = "17"
        result = self.run_checker("--targets")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("Workspace check failed", result.stdout)
        self.assertIn("Some compatibility checks failed", result.stdout)


if __name__ == "__main__":
    unittest.main()
