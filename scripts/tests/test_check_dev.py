"""The development gate must preserve its lockfile and fail on missing test evidence."""

import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parents[1]


class CheckDevTests(unittest.TestCase):
    def run_fixture(
        self,
        options=(),
        quick=True,
        changed_paths=("src/lib.rs",),
        deny_stub=False,
        rust_length_failure=False,
        **scenario,
    ):
        with tempfile.TemporaryDirectory(prefix="vtcode-check-dev-") as directory:
            root = Path(directory)
            scripts = root / "scripts"
            scripts.mkdir()
            for name in ("check-dev.sh", "common.sh"):
                shutil.copy2(SCRIPTS / name, scripts / name)
            stub = scripts / "check_file_length.py"
            stub.write_text(
                f"#!{sys.executable}\n"
                "import os, sys\n"
                "print('File length summary: stub')\n"
                "sys.exit(int(os.environ.get('CHECK_DEV_FILE_LENGTH_STATUS', '0')))\n"
            )
            # Stub every Python gate common.sh invokes, derived from the copied script so
            # adding a gate there cannot silently break this fixture.
            # Gates are not only scripts/check_*.py: the skill lint lives under
            # .agents/, so match every repo-relative .py path common.sh names.
            gates = set(
                re.findall(
                    r"(?<![\w./-])((?:scripts|\.agents)/[\w./-]+\.py)",
                    (scripts / "common.sh").read_text(),
                )
            )
            assert "scripts/check_file_length.py" in gates, "gate discovery matched nothing"
            for gate in sorted(gates - {"scripts/check_file_length.py"}):
                body = "import sys\nsys.exit(0)\n"
                if rust_length_failure and gate == "scripts/check_rust_file_length.py":
                    body = (
                        "import sys\n"
                        "print('Rust file length summary: stub violations')\n"
                        "sys.exit(1)\n"
                    )
                gate_path = root / gate
                gate_path.parent.mkdir(parents=True, exist_ok=True)
                gate_path.write_text(f"#!{sys.executable}\n{body}")
            if quick:
                config = root / ".config/nextest.toml"
                config.parent.mkdir()
                config.write_text("[profile.quick]\nfail-fast = true\n")
            lockfile = root / "Cargo.lock"
            lockfile.write_text("fixture lockfile\n")
            commands = root / "commands"
            commands.mkdir()
            cargo = commands / "cargo"
            cargo.write_text(
                f"#!{sys.executable}\n"
                "import json, os, pathlib, sys\n"
                "args = sys.argv[1:]\n"
                "scenario = json.loads(os.environ['CHECK_DEV_SCENARIO'])\n"
                "with open(os.environ['CHECK_DEV_CALLS'], 'a') as log:\n"
                "    log.write(json.dumps(args) + '\\n')\n"
                "if args == ['nextest', '--version']:\n"
                "    sys.exit(0 if scenario.get('nextest_available', True) else 1)\n"
                "if args[0] == 'deny':\n"
                "    sys.exit(scenario.get('deny_status', 0))\n"
                "is_verifier = '--version' not in args and (args[0] in ('check', 'clippy', 'metadata') or args[:2] == ['nextest', 'run'])\n"
                "if is_verifier and '--locked' not in args:\n"
                "    pathlib.Path('Cargo.lock').write_text('unlocked resolution changed the lockfile\\n')\n"
                "if args[0] == 'metadata':\n"
                "    root = pathlib.Path.cwd()\n"
                "    print(json.dumps({'packages': [\n"
                "        {'name': 'vtcode', 'manifest_path': str(root / 'Cargo.toml')},\n"
                "        {'name': 'vtcode-desktop', 'manifest_path': str(root / 'crates/codegen/vtcode-desktop/Cargo.toml')},\n"
                "    ]}))\n"
                "    sys.exit(scenario.get('metadata_status', 0))\n"
                "if args[:2] == ['nextest', 'run']:\n"
                "    if scenario.get('empty_suite') and '--no-tests=fail' in args:\n"
                "        sys.exit(4)\n"
                "    sys.exit(scenario.get('nextest_status', 0))\n"
                "if is_verifier:\n"
                "    sys.exit(scenario.get(args[0] + '_status', 0))\n"
            )
            cargo.chmod(0o755)
            git = commands / "git"
            git.write_text(
                f"#!{sys.executable}\n"
                "import json, os, sys\n"
                "if sys.argv[1] == 'diff':\n"
                "    paths = json.loads(os.environ['CHECK_DEV_CHANGED_PATHS'])\n"
                "    if '-z' in sys.argv:\n"
                "        sys.stdout.buffer.write(b''.join(os.fsencode(p) + b'\\0' for p in paths))\n"
                "    else:\n"
                "        print('\\n'.join(paths))\n"
                "elif sys.argv[1] == 'rev-parse':\n"
                "    print('.git')\n"
                "elif sys.argv[1] != 'ls-files':\n"
                "    sys.exit(91)\n"
            )
            git.chmod(0o755)
            if deny_stub:
                deny = commands / "cargo-deny"
                deny.write_text(f"#!{sys.executable}\nimport sys\nsys.exit(0)\n")
                deny.chmod(0o755)
            calls_file = root / "calls.jsonl"
            # Hermetic PATH: only the stubbed commands plus the system prefix,
            # so tool-presence scenarios (e.g. cargo-deny) do not depend on the
            # host's installed toolchain.
            environment = {
                **os.environ,
                "PATH": f"{commands}:/usr/bin:/bin",
                "CHECK_DEV_CALLS": str(calls_file),
                "CHECK_DEV_SCENARIO": json.dumps(scenario),
                "CHECK_DEV_CHANGED_PATHS": json.dumps(changed_paths),
                "CHECK_DEV_FILE_LENGTH_STATUS": str(
                    scenario.get("file_length_status", 0)
                ),
            }
            result = subprocess.run(
                ["bash", str(scripts / "check-dev.sh"), *options],
                cwd=root,
                env=environment,
                capture_output=True,
                text=True,
                timeout=20,
            )
            calls = [json.loads(line) for line in calls_file.read_text().splitlines()]
            return result, calls, lockfile.read_text()

    def assert_success(self, result):
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("All checks passed!", result.stdout)

    def assert_failure(self, result):
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn("All checks passed!", result.stdout)

    @staticmethod
    def plain(text: str) -> str:
        return re.sub(r"\x1b\[[0-9;]*m", "", text)

    def test_output_reports_each_check_once_without_progress_banners(self):
        # The gate stub prints "File length summary: stub"; the fast gate must
        # suppress that prose on success instead of echoing it as a second
        # SUCCESS line. Quiet mode keeps the per-check status lines.
        for options in ((), ("--quiet",)):
            with self.subTest(options=options):
                result, _, _ = self.run_fixture(options)
                self.assert_success(result)
                output = self.plain(result.stdout)
                self.assertIn("Fast development checks (default-members)", output)
                self.assertIn("SUCCESS: file length", output)
                self.assertIn("SUCCESS: rustfmt", output)
                self.assertNotIn("INFO: Checking", output)
                self.assertNotIn("INFO: Running", output)
                self.assertNotIn("File length summary: stub", output)
                self.assertNotIn("File lengths within budget!", output)
                self.assertNotIn("Starting fast development checks", output)
                self.assertNotIn("Quick fixes", output)

    def test_rust_length_gate_failure_keeps_full_diagnostic(self):
        result, _, _ = self.run_fixture(rust_length_failure=True)
        self.assert_failure(result)
        self.assertIn(
            "ERROR: rust file length: Rust file length violations found.",
            self.plain(result.stdout),
        )
        self.assertIn("Rust file length summary: stub violations", result.stderr)
        self.assertNotIn("SUCCESS: rust file length", self.plain(result.stdout))

    def test_failed_gate_keeps_full_diagnostic_but_one_status_line(self):
        result, _, _ = self.run_fixture(file_length_status=1)
        self.assert_failure(result)
        self.assertIn(
            "ERROR: file length: File length violations found.",
            self.plain(result.stdout),
        )
        self.assertIn("File length summary: stub", result.stderr)
        self.assertNotIn("SUCCESS: file length", self.plain(result.stdout))

    def test_default_and_workspace_checks_preserve_lockfile(self):
        for options in ((), ("--workspace", "--quiet")):
            with self.subTest(options=options):
                result, calls, lockfile = self.run_fixture(options)
                self.assert_success(result)
                self.assertEqual(lockfile, "fixture lockfile\n")
                for command in ("clippy", "check"):
                    call = next(
                        call
                        for call in calls
                        if call[0] == command and "--version" not in call
                    )
                    self.assertIn("--locked", call)
                    self.assertEqual("--workspace" in call, "--workspace" in options)
                self.assertFalse(
                    any(
                        call[0] == "test" or call[:2] == ["nextest", "run"]
                        for call in calls
                    )
                )

    def test_tests_use_locked_nextest_with_quick_or_default_profile(self):
        for quick in (True, False):
            with self.subTest(quick=quick):
                result, calls, lockfile = self.run_fixture(
                    ("--test", "--quiet"), quick=quick
                )
                self.assert_success(result)
                self.assertEqual(lockfile, "fixture lockfile\n")
                call = next(call for call in calls if call[:2] == ["nextest", "run"])
                self.assertIn("--locked", call)
                self.assertIn("--no-tests=fail", call)
                self.assertEqual(
                    call[call.index("--profile") + 1], "quick" if quick else "default"
                )

    def test_changed_selection_uses_locked_metadata_and_package_filter(self):
        result, calls, lockfile = self.run_fixture(("--changed",))
        self.assert_success(result)
        self.assertEqual(lockfile, "fixture lockfile\n")
        self.assertIn("--locked", next(call for call in calls if call[0] == "metadata"))
        call = next(call for call in calls if call[:2] == ["nextest", "run"])
        self.assertEqual(call[call.index("-p") + 1], "vtcode")

    def test_metadata_failure_is_not_treated_as_successful_selection(self):
        # Emit valid JSON before failing: only the pipeline exit status exposes the failure.
        result, calls, _ = self.run_fixture(("--changed",), metadata_status=23)
        self.assert_failure(result)
        self.assertIn("Failed to detect changed packages", result.stdout)
        self.assertFalse(any(call[:2] == ["nextest", "run"] for call in calls))

    def test_workspace_without_changed_selection_runs_workspace_tests(self):
        result, calls, _ = self.run_fixture(("--test", "--workspace"))
        self.assert_success(result)
        call = next(call for call in calls if call[:2] == ["nextest", "run"])
        self.assertIn("--workspace", call)
        self.assertEqual(call[call.index("--profile") + 1], "default")

    def test_nested_package_changes_only_select_the_owning_package(self):
        paths = ("crates/codegen/vtcode-desktop/src/file\nwith a space.rs",)
        result, calls, _ = self.run_fixture(("--changed",), changed_paths=paths)
        self.assert_success(result)
        self.assertIn("No changed packages in the selected test scope", result.stdout)
        self.assertFalse(any(call[:2] == ["nextest", "run"] for call in calls))

        result, calls, _ = self.run_fixture(
            ("--changed", "--workspace"), changed_paths=paths
        )
        self.assert_success(result)
        call = next(call for call in calls if call[:2] == ["nextest", "run"])
        self.assertEqual(
            [call[index + 1] for index, arg in enumerate(call) if arg == "-p"],
            ["vtcode-desktop"],
        )
        self.assertNotIn("--workspace", call)

    def test_unchanged_scope_explicitly_skips_tests(self):
        for options in (("--changed",), ("--changed", "--quiet")):
            with self.subTest(options=options):
                result, calls, _ = self.run_fixture(options, changed_paths=())
                self.assert_success(result)
                self.assertIn(
                    "No changed packages in the selected test scope; skipping tests.",
                    result.stdout,
                )
                self.assertFalse(any(call[:2] == ["nextest", "run"] for call in calls))

    def test_missing_nextest_fails_without_using_another_runner(self):
        result, calls, _ = self.run_fixture(("--test",), nextest_available=False)
        self.assert_failure(result)
        self.assertIn("cargo-nextest is required", result.stdout)
        self.assertFalse(
            any(call[0] == "test" or call[:2] == ["nextest", "run"] for call in calls)
        )

    def test_empty_suite_and_failed_tests_fail_the_gate(self):
        for scenario in ({"empty_suite": True}, {"nextest_status": 29}):
            with self.subTest(scenario=scenario):
                result, _, _ = self.run_fixture(("--test",), **scenario)
                self.assert_failure(result)
                self.assertNotIn("All tests passed!", result.stdout)

    def test_file_length_gate_failure_fails_the_gate(self):
        result, _, _ = self.run_fixture(file_length_status=1)
        self.assert_failure(result)
        self.assertIn("File length violations found.", result.stdout)

    def test_failed_locked_check_or_clippy_fails_the_gate(self):
        for scenario in ({"check_status": 31}, {"clippy_status": 32}):
            with self.subTest(scenario=scenario):
                result, _, lockfile = self.run_fixture(**scenario)
                self.assert_failure(result)
                self.assertEqual(lockfile, "fixture lockfile\n")

    def test_deny_flag_runs_locked_cargo_deny_before_the_subcommand(self):
        result, calls, lockfile = self.run_fixture(
            ("--deny", "--quiet"), deny_stub=True
        )
        self.assert_success(result)
        self.assertEqual(lockfile, "fixture lockfile\n")
        # --locked is a global cargo-deny flag: it must precede the subcommand.
        self.assertEqual(
            next(call for call in calls if call[0] == "deny"),
            ["deny", "--locked", "check"],
        )

    def test_deny_is_opt_in_and_absent_by_default(self):
        for options in ((), ("--test",)):
            with self.subTest(options=options):
                result, calls, _ = self.run_fixture(options)
                self.assert_success(result)
                self.assertFalse(any(call[0] == "deny" for call in calls))

    def test_deny_policy_violation_fails_the_gate(self):
        # A missing cargo-deny surfaces the same way in required mode: the
        # `cargo deny` invocation exits nonzero and fails the gate.
        result, _, _ = self.run_fixture(
            ("--deny", "--quiet"), deny_stub=True, deny_status=1
        )
        self.assert_failure(result)
        self.assertIn(
            "cargo-deny found policy violations", result.stdout + result.stderr
        )


if __name__ == "__main__":
    unittest.main()
