#!/usr/bin/env python3
"""Checks which CI job groups a diff turns on."""

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))

import ci_scope  # noqa: E402

CI = (ROOT / ".github/workflows/ci.yml").read_text()
DESKTOP = (ROOT / ".github/workflows/desktop-macos.yml").read_text()
GATED = "needs.fast-gates.result == 'success'"
CHECK = (ROOT / "scripts/check.sh").read_text()
HOOK = (ROOT / "scripts/hooks/pre-push").read_text()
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


def job(text, name):
    match = re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)", text, re.M | re.S)
    assert match is not None, f"missing job: {name}"
    return match.group(1)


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
            "patches/openai-harmony/README.md",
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
        self.assertIn("resources/icons/vtcode-glyph.svg", embedded, "the scan must see known embeds")
        self.assertEqual(sorted(filter(ci_scope.cannot_reach_rust, embedded)), [])

    def test_every_path_that_deploys_the_web_apps_is_checked_on_pull_requests(self):
        deploy = (ROOT / ".github/workflows/webmcp.yml").read_text()
        block = re.search(r"^    paths:\n((?:      - .*\n)+)", deploy, re.M)
        assert block is not None
        paths = re.findall(r'- "?([^"\n]+)"?', block.group(1))
        self.assertGreater(len(paths), 1)
        for path in paths:
            self.assertTrue(ci_scope.needs_web([path.replace("**", "file")]), path)

    def test_desktop_inputs_need_the_mac_checks(self):
        for path in (
            "Cargo.lock",
            "crates/codegen/vtcode-desktop/src/main.rs",
            "crates/codegen/vtcode-core/src/cli/args.rs",
            "crates/codegen/vtcode-ui/src/tui/mod.rs",
            "crates/common/vtcode-desktop-protocol/src/lib.rs",
            "src/cli/desktop_server/turns.rs",
            "tests/desktop_server.rs",
            ".github/workflows/desktop-macos.yml",
        ):
            self.assertTrue(ci_scope.needs_mac(["docs/faq.md", path]), path)
        for path in (
            "crates/codegen/vtcode-core/src/lib.rs",
            "crates/codegen/vtcode-desktop-extra/src/lib.rs",
            "tests/desktop_server.rs.bak",
            "crates/codegen/vtcode-desktop/README.md",
            "crates/codegen/vtcode-desktop/AGENTS.md",
            "apps/site/index.html",
        ):
            self.assertFalse(ci_scope.needs_mac([path]), path)
        self.assertTrue(ci_scope.needs_mac([]), "an empty diff is unknown")

    def test_desktop_and_platform_paths_exist(self):
        # A renamed folder would silently stop selecting its checks.
        tracked = subprocess.check_output(["git", "ls-files"], cwd=ROOT, text=True).splitlines()
        for path in (*ci_scope.DESKTOP_PATHS, *ci_scope.PLATFORM_PREFIXES):
            self.assertTrue(any(name.startswith(path) for name in tracked), path)

    def test_sandbox_and_terminal_code_is_checked_on_every_platform(self):
        for path in (
            "crates/codegen/vtcode-safety/src/sandboxing/manager.rs",
            "crates/codegen/vtcode-core/src/tools/pty/manager.rs",
            "crates/codegen/vtcode-core/src/tools/pty.rs",
            "crates/codegen/vtcode-bash-runner/src/pipe.rs",
            "Cargo.lock",
        ):
            self.assertTrue(ci_scope.needs_mac([path]), path)
            self.assertTrue(ci_scope.needs_windows([path], on_main=False), path)

    def test_every_file_that_uses_the_mac_sandbox_needs_the_mac_checks(self):
        users = subprocess.check_output(
            ["git", "grep", "-lE", "MacosSeatbelt", "--", "crates/*.rs", "src/*.rs"], cwd=ROOT, text=True
        ).splitlines()
        self.assertIn("crates/codegen/vtcode-core/src/tools/handlers/sandboxing.rs", users)
        for path in users:
            self.assertTrue(ci_scope.needs_mac([path]), path)

    def test_a_rejected_provider_guide_stays_rejected_on_the_next_push(self):
        # Compared with the previous push alone, a guide that already failed there would look accepted.
        self.assertIn('echo "base=$BASE_SHA" >> "$GITHUB_OUTPUT"', job(CI, "scope"))
        self.assertIn("      base: ${{ steps.scope.outputs.base }}\n", job(CI, "scope"))
        gates = job(CI, "fast-gates")
        self.assertIn("VTCODE_PROVIDER_DOCS_BASE_SHA: ${{ needs.scope.outputs.base ||", gates)
        self.assertIn("    needs: scope\n    if: ${{ !cancelled() }}\n", gates, "a failed scope job must not skip the gate")

    def test_another_commit_can_be_compared_without_checking_it_out(self):
        with tempfile.TemporaryDirectory() as tmp:
            def git(*args):
                identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "core.hooksPath=/dev/null"]
                return subprocess.check_output(["git", *identity, *args], cwd=tmp, text=True).strip()

            git("init", "-q")
            git("commit", "-q", "--allow-empty", "-m", "base")
            base = git("rev-parse", "HEAD")
            (Path(tmp) / "pushed.rs").touch()
            git("add", ".")
            git("commit", "-q", "-m", "other")
            other = git("rev-parse", "HEAD")
            git("checkout", "-q", base)
            (Path(tmp) / "untracked.rs").touch()
            self.assertEqual(ci_scope.changed_files_for_base(base, tmp, head=other), ["pushed.rs"])
            self.assertEqual(ci_scope.changed_files_for_base(base, tmp), ["untracked.rs"])

    def test_pull_requests_leave_shared_code_on_windows_to_main(self):
        shared = ["crates/codegen/vtcode-core/src/lib.rs"]
        self.assertFalse(ci_scope.needs_windows(shared, on_main=False))
        self.assertTrue(ci_scope.needs_windows(shared, on_main=True))
        self.assertTrue(ci_scope.needs_windows([".github/workflows/ci.yml"], on_main=False), "the job itself changed")
        self.assertFalse(ci_scope.needs_windows(["apps/site/index.html"], on_main=True))
        self.assertTrue(ci_scope.needs_windows([], on_main=False), "an empty diff is unknown")

    def test_jobs_run_when_the_scope_is_unknown(self):
        # A failed scope job leaves the outputs empty, which must not skip anything.
        for name, guard in (
            ("web", "needs.scope.outputs.web != 'false'"),
            ("clippy", "needs.scope.outputs.rust != 'false'"),
            ("tests", "needs.scope.outputs.rust != 'false'"),
            ("platform-smoke", f"{GATED} && needs.scope.outputs.windows != 'false'"),
        ):
            self.assertIn(f"    if: ${{{{ !cancelled() && {guard} }}}}\n", job(CI, name), name)

    def test_windows_waits_for_the_fast_gates(self):
        self.assertIn("    needs: [scope, fast-gates]\n", job(CI, "platform-smoke"))

    def test_changes_do_not_wait_for_a_github_mac(self):
        # GitHub has few free Macs and jobs were cancelled while waiting for one, so these checks run on the developer's Mac.
        self.assertNotIn("macos", re.sub(r"(?m)^\s*#.*$", "", CI))
        triggers = DESKTOP.split("\npermissions:", 1)[0]
        self.assertEqual(re.findall(r"(?m)^  (\w+):", triggers), ["workflow_dispatch", "schedule"])

    def test_the_mac_checks_are_one_command_everywhere(self):
        command = "./scripts/check.sh macos"
        release = (ROOT / "scripts/release.sh").read_text()
        for name, text in (("workflow", DESKTOP), ("pre-push hook", HOOK), ("release", release)):
            self.assertIn(command, text, name)

    def test_the_mac_checks_include_the_windows_smoke_set(self):
        shared = re.search(r"-E '(\(package\(vtcode-safety\).+)'", job(CI, "platform-smoke"))
        assert shared is not None
        self.assertIn(shared.group(1), CHECK)
        self.assertIn("(package(vtcode-core) & binary(/pty_tests/))", CHECK)

    def test_windows_builds_exactly_the_smoke_binaries_it_filters_for(self):
        # A binary in the filter but not in the target list would silently stop running.
        smoke = job(CI, "platform-smoke")
        built = re.findall(r"--test (\w+)", smoke)
        filtered = re.findall(r"binary\(/(\w+)/\)", smoke)
        self.assertTrue(built)
        self.assertEqual(sorted(built), sorted(filtered))
        for name in built:
            self.assertTrue((ROOT / f"tests/{name}.rs").is_file(), name)

    def test_only_main_saves_rust_caches(self):
        # The 10 GB cache limit is shared, and only its own pull request can read what a pull request saves.
        for text in (CI, DESKTOP):
            steps = re.findall(r"uses: Swatinem/rust-cache@.*\n        with:\n((?:          .*\n)+)", text)
            self.assertEqual(len(steps), text.count("Swatinem/rust-cache@"))
            for step in steps:
                self.assertIn("save-if: ${{ github.ref == 'refs/heads/main' }}", step)

    def test_main_compares_with_its_last_green_run(self):
        # The previous commit is not enough: a newer push cancels a run, and its changes would never be tested.
        scope = job(CI, "scope")
        self.assertIn("actions/workflows/ci.yml/runs?branch=main&event=push&status=success&per_page=1", scope)
        self.assertIn("      actions: read ", scope)
        self.assertNotIn("github.event.before", scope)

    def test_a_new_push_to_main_does_not_cancel_the_running_one(self):
        # A cancelled run is never green, so main would keep testing the same changes again.
        self.assertIn("  cancel-in-progress: ${{ github.ref != 'refs/heads/main' }}\n", CI)


if __name__ == "__main__":
    unittest.main()
