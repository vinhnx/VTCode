"""Regression coverage for Zen allowlist hygiene.

Risk-first notes (agentic-testing): line-pinned rules drift when code above
them moves. A drifted rule suppresses nothing today and would silently allow
whatever unwrap or panic later lands on its line, so the hygiene check must
flag it. The list is shared by two scans, so a rule used by either one is
live and must not be flagged.
"""

import contextlib
import importlib.util
import io
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))

spec = importlib.util.spec_from_file_location("check_zen_allowlist", SCRIPTS / "check_zen_allowlist.py")
module = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = module
spec.loader.exec_module(module)

SOURCE = """fn reads() -> u32 {
    let x = foo.unwrap();
    x
}

fn checked() -> Result<(), String> {
    debug_assert!(ready(), "invariant");
    Ok(())
}
"""


class UnusedRuleTests(unittest.TestCase):
    def run_check(self, allowlist: str) -> tuple[int, str]:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "src" / "lib.rs"
            src.parent.mkdir(parents=True, exist_ok=True)
            src.write_text(SOURCE, encoding="utf-8")
            allow = root / "allow.txt"
            allow.write_text(allowlist, encoding="utf-8")
            stdout = io.StringIO()
            with (
                mock.patch.object(module, "REPO_ROOT", root),
                mock.patch.object(module.unwrap_scan, "REPO_ROOT", root),
                mock.patch.object(module.panic_scan, "REPO_ROOT", root),
                mock.patch.object(module, "list_tracked_paths", return_value=["src/lib.rs"]),
                mock.patch.object(module.unwrap_scan, "list_tracked_rust_files", return_value=[src]),
                mock.patch.object(
                    sys,
                    "argv",
                    ["check_zen_allowlist.py", "--mode", "enforce", "--allowlist", str(allow)],
                ),
                contextlib.redirect_stdout(stdout),
                contextlib.redirect_stderr(io.StringIO()),
            ):
                code = module.main()
        return code, stdout.getvalue()

    def test_rules_used_by_either_scan_pass(self):
        code, out = self.run_check("src/lib.rs:2 | unwrap invariant\nsrc/lib.rs:7 | panic invariant\n")
        self.assertEqual(code, 0, out)
        self.assertIn("unused=0", out)

    def test_drifted_line_rule_is_unused_and_fails_enforce(self):
        code, out = self.run_check("src/lib.rs:2 | unwrap invariant\nsrc/lib.rs:6 | drifted panic rule\n")
        self.assertEqual(code, 1, out)
        self.assertIn("unused=1", out)
        self.assertIn("- src/lib.rs:6", out)
        self.assertNotIn("- src/lib.rs:2", out)

    def test_bare_path_rule_counts_as_used_when_it_suppresses_anything(self):
        code, out = self.run_check("src/lib.rs | whole-file exemption\n")
        self.assertEqual(code, 0, out)
        self.assertIn("unused=0", out)


if __name__ == "__main__":
    unittest.main()
