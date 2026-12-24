#!/usr/bin/env python3
"""Checks which CI job groups a diff turns on."""

import json
import os
import re
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))

import ci_scope  # noqa: E402

CI = (ROOT / ".github/workflows/ci.yml").read_text()
DESKTOP = (ROOT / ".github/workflows/desktop-macos.yml").read_text()
EMBED = re.compile(r'include(?:_str|_bytes)?!\s*\(\s*(concat!\(\s*env!\("CARGO_MANIFEST_DIR"\)\s*,\s*)?"([^"]+)"')


def embedded_files():
    """Every tracked file that Rust code embeds at compile time, relative to the root."""
    listed = subprocess.check_output(["git", "ls-files", "-z", "--", "*.rs"], cwd=ROOT, text=True)
    for source in filter(None, listed.split("\0")):
        path = ROOT / source
        if not path.is_file():
            continue
        for from_manifest, target in EMBED.findall(path.read_text(errors="replace")):
            base = path.parent
            if from_manifest:
                base = next(parent for parent in path.parents if (parent / "Cargo.toml").is_file())
                target = target.lstrip("/")
            resolved = Path(os.path.normpath(base / target))
            if resolved.is_file() and resolved.is_relative_to(ROOT):
                yield resolved.relative_to(ROOT).as_posix()


class ScopeTests(unittest.TestCase):
    def assert_scope(self, changed, *, rust, web):
        self.assertEqual((ci_scope.needs_rust(changed), ci_scope.needs_web(changed)), (rust, web), changed)

    def test_website_change_runs_only_the_web_job(self):
        self.assert_scope(
            [
                "apps/site/index.html",
                "apps/webmcp/src/deployments.ts",
                ".github/workflows/webmcp.yml",
                "crates/codegen/vtcode-webmcp/README.md",
                "docs/development/ci-cd.md",
                "scripts/README.md",
            ],
            rust=False,
            web=True,
        )

    def test_docs_change_runs_neither(self):
        self.assert_scope(["docs/faq.md", "README.md", "AGENTS.md"], rust=False, web=False)

    def test_one_rust_file_brings_the_rust_jobs_back(self):
        self.assert_scope(["apps/site/index.html", "src/main.rs"], rust=True, web=True)
        self.assert_scope(["crates/codegen/vtcode-core/src/lib.rs"], rust=True, web=False)

    def test_files_the_build_or_tests_read_run_the_rust_jobs(self):
        for path in (
            "Cargo.lock",
            "docs/config/config_field_reference.md",
            "docs/models.json",
            "crates/codegen/vtcode-config/data/default_config.toml",
            "crates/codegen/vtcode-skills/src/skills/assets/samples/README.md",
            "tests/fixtures/README.md",
            "scripts/common.sh",
            ".github/workflows/deny.yml",
        ):
            self.assert_scope([path], rust=True, web=False)

    def test_shared_inputs_run_both(self):
        for path in (
            ".github/workflows/ci.yml",
            "resources/icons/vtcode.svg",
            "crates/codegen/vtcode-ui/src/theme/registry/curated.rs",
        ):
            self.assert_scope([path], rust=True, web=True)

    def test_unknown_and_empty_diffs_run_the_rust_jobs(self):
        self.assert_scope(["something-new.txt"], rust=True, web=False)
        self.assert_scope([], rust=True, web=False)

    def test_no_embedded_file_is_treated_as_unable_to_reach_rust(self):
        embedded = set(embedded_files())
        self.assertIn("docs/config/config_field_reference.md", embedded, "the scan must see known embeds")
        self.assertIn("resources/icons/vtcode-mono.svg", embedded, "the scan must see known embeds")
        self.assertEqual(sorted(filter(ci_scope.cannot_reach_rust, embedded)), [])

    def test_every_path_that_deploys_the_web_apps_is_checked_on_pull_requests(self):
        deploy = (ROOT / ".github/workflows/webmcp.yml").read_text()
        block = re.search(r"^    paths:\n((?:      - .*\n)+)", deploy, re.M)
        assert block is not None
        paths = re.findall(r'- "?([^"\n]+)"?', block.group(1))
        self.assertGreater(len(paths), 1)
        for path in paths:
            self.assertTrue(ci_scope.needs_web([path.replace("**", "file")]), path)

    def test_desktop_inputs_select_the_desktop_job(self):
        for path in (
            "Cargo.lock",
            "crates/codegen/vtcode-desktop/src/main.rs",
            "src/cli/desktop_server/turns.rs",
            "tests/desktop_server.rs",
            ".github/workflows/desktop-macos.yml",
        ):
            self.assertTrue(ci_scope.needs_desktop(["docs/faq.md", path]), path)
        for path in (
            "crates/codegen/vtcode-core/src/lib.rs",
            "crates/codegen/vtcode-desktop-extra/src/lib.rs",
            "tests/desktop_server.rs.bak",
            "apps/site/index.html",
        ):
            self.assertFalse(ci_scope.needs_desktop([path]), path)

    def test_an_empty_diff_runs_the_desktop_job(self):
        self.assertTrue(ci_scope.needs_desktop([]))

    def test_one_macos_job_always_runs_the_smoke_tests(self):
        # The same condition starts the desktop job and drops the macOS leg here, so exactly one of them runs the tests.
        # An unknown scope starts the desktop job.
        condition = "github.event_name == 'pull_request' && needs.scope.outputs.desktop != 'false'"
        self.assertIn(f"if: ${{{{ !cancelled() && {condition} }}}}\n    uses: $/.github/workflows/desktop-macos.yml\n", CI)
        legs = re.search(r"include: \$\{\{ fromJSON\((.+?) && '(\[.*?\])' \|\| '(\[.*?\])'\) \}\}", CI)
        assert legs is not None
        windows = {"os": "windows-latest", "run_pty": False}
        self.assertEqual(legs.group(1), condition)
        self.assertEqual(json.loads(legs.group(2)), [windows])
        self.assertEqual(json.loads(legs.group(3)), [{"os": "macos-15", "run_pty": True}, windows])
        self.assertNotRegex(DESKTOP, r"(?m)^  pull_request:")
        self.assertRegex(DESKTOP, r"(?m)^  workflow_call:")

    def test_the_desktop_job_runs_every_macos_smoke_test(self):
        shared = re.search(r"filter='(\(package\(vtcode-safety\).+)'", CI)
        pty = re.search(r'filter="\$filter \| (.+)"', CI)
        assert shared is not None and pty is not None
        self.assertIn(f"{shared.group(1)} | {pty.group(1)}", DESKTOP)
        self.assertIn("--profile ci-partition -p vtcode-safety -p vtcode -p vtcode-core", DESKTOP)

    def test_jobs_run_when_the_scope_is_unknown(self):
        # A failed scope job leaves the output empty, which must not skip anything.
        for output, count in (("rust", 3), ("web", 1)):
            condition = f"if: ${{{{ !cancelled() && needs.scope.outputs.{output} != 'false' }}}}"
            self.assertEqual(CI.count(condition), count, output)


if __name__ == "__main__":
    unittest.main()
