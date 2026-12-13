"""Coverage for the warn-mode feature-docs gate (check_feature_docs.py).

The pure classifier is the contract: production src changes without any
docs/, prompt-guidance, AGENTS.md, or ThreadEvent-surface change surface
their crate area; every other change shape stays silent.
"""

import importlib.util
import sys
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("check_feature_docs", SCRIPTS / "check_feature_docs.py")
module = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = module
spec.loader.exec_module(module)


class FeatureDocsTests(unittest.TestCase):
    def uncovered(self, changed: list[str]) -> list[str]:
        return module.uncovered_code_areas(changed)

    def test_src_change_without_docs_warns_with_area(self):
        self.assertEqual(
            self.uncovered(["crates/codegen/vtcode-core/src/lib.rs"]),
            ["crates/codegen/vtcode-core"],
        )

    def test_root_binary_src_change_warns(self):
        self.assertEqual(self.uncovered(["src/main.rs"]), ["src"])

    def test_docs_change_covers_src_change(self):
        changed = ["crates/codegen/vtcode-core/src/lib.rs", "docs/development/testing.md"]
        self.assertEqual(self.uncovered(changed), [])

    def test_prompt_guidance_change_covers_src_change(self):
        changed = [
            "crates/codegen/vtcode-core/src/lib.rs",
            "crates/codegen/vtcode-core/src/prompts/guidelines/mod.rs",
        ]
        self.assertEqual(self.uncovered(changed), [])

    def test_thread_event_surface_change_covers_src_change(self):
        changed = [
            "crates/codegen/vtcode-core/src/lib.rs",
            "crates/common/vtcode-exec-events/src/lib.rs",
        ]
        self.assertEqual(self.uncovered(changed), [])

    def test_agents_change_covers_src_change(self):
        changed = ["src/main.rs", "crates/codegen/vtcode-core/AGENTS.md"]
        self.assertEqual(self.uncovered(changed), [])

    def test_test_only_changes_stay_silent(self):
        self.assertEqual(self.uncovered(["crates/codegen/vtcode-core/tests/pty_tests.rs"]), [])
        self.assertEqual(self.uncovered(["crates/codegen/vtcode-core/src/lib.rs".replace("/src/", "/tests/")]), [])

    def test_script_only_changes_stay_silent(self):
        self.assertEqual(self.uncovered(["scripts/check_new_crate.py"]), [])

    def test_empty_range_stays_silent(self):
        self.assertEqual(self.uncovered([]), [])

    def test_multiple_areas_sorted_and_deduplicated(self):
        changed = [
            "crates/codegen/vtcode-ui/src/a.rs",
            "crates/codegen/vtcode-core/src/b.rs",
            "crates/codegen/vtcode-core/src/c.rs",
        ]
        self.assertEqual(
            self.uncovered(changed),
            ["crates/codegen/vtcode-core", "crates/codegen/vtcode-ui"],
        )


if __name__ == "__main__":
    unittest.main()
