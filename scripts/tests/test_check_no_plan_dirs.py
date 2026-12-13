"""Coverage for the no-plan-dirs gate (check_no_plan_dirs.py).

Tracked plan/archive folders fail; grandfathered design docs under
docs/project/ whose names do not match the task-plan pattern pass.
"""

import contextlib
import importlib.util
import io
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location(
    "check_no_plan_dirs", SCRIPTS / "check_no_plan_dirs.py"
)
module = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = module
spec.loader.exec_module(module)


class NoPlanDirsTests(unittest.TestCase):
    def test_banned_paths_classifier(self):
        tracked = [
            "plans/today.md",
            "archive/old.md",
            "archives/old.md",
            "docs/archive/old.md",
            "docs/archives/old.md",
            "docs/plans/today.md",
            "docs/project/external-acp-agents-plan.md",
            "docs/project/my_plan.md",
            "docs/project/weekly-plans.md",
            "docs/project/plan-loop-engineering.md",
            "docs/project/roadmap.md",
            "docs/project/sub/nested-plan.md",
            "docs/guides/planning-workflow.md",
            "AGENTS.md",
        ]
        self.assertEqual(
            module.banned_paths(tracked),
            [
                "plans/today.md",
                "archive/old.md",
                "archives/old.md",
                "docs/archive/old.md",
                "docs/archives/old.md",
                "docs/plans/today.md",
                "docs/project/external-acp-agents-plan.md",
                "docs/project/my_plan.md",
                "docs/project/weekly-plans.md",
            ],
        )

    def test_non_git_root_fails_closed(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-no-plans-nogit-") as tmp:
            self.assertEqual(self._run(Path(tmp)), 1)

    def test_clean_tree_passes_and_plan_dir_fails(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-no-plans-") as tmp:
            root = Path(tmp)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            self._track(root, "docs/project/plan-loop-engineering.md")
            self._track(root, "AGENTS.md")
            self.assertEqual(self._run(root), 0)
            self._track(root, "plans/today.md")
            self.assertEqual(self._run(root), 1)

    def _track(self, root: Path, relative: str) -> None:
        path = root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("# fixture\n", encoding="utf-8")
        subprocess.run(["git", "add", "--", relative], cwd=root, check=True)

    def _run(self, root: Path) -> int:
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            return module.main(["--root", str(root)])


if __name__ == "__main__":
    unittest.main()
