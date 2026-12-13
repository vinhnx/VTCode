"""Regression coverage for the new-crate contract gate (check_new_crate.py).

Each test builds a throwaway workspace so the contract runs for real:
- a complete publishable crate plus a minimal internal crate pass;
- a path dependency on a workspace crate without `version` fails;
- a stale rust-version (the old skill template said 1.88) fails;
- a publishable crate absent from PUBLISH_CRATES fails;
- a crate missing from [workspace] members, or without AGENTS.md/README.md,
  fails;
- internal crates (publish = false) are exempt from packaging rules;
- enforce mode exits 1 on errors while warn mode only reports.
"""

import contextlib
import importlib.util
import io
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("check_new_crate", SCRIPTS / "check_new_crate.py")
module = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = module
spec.loader.exec_module(module)


def publishable_manifest(dep_line: str = "") -> str:
    return (
        '[package]\nname = "foo"\nversion.workspace = true\nedition.workspace = true\n'
        'rust-version.workspace = true\nlicense.workspace = true\n'
        'description = "Foo crate for tests"\nreadme = "README.md"\n'
        'authors = ["Test"]\nrepository = "https://example.com/foo"\n'
        'documentation = "https://docs.rs/foo"\nkeywords = ["foo"]\n'
        'categories = ["development-tools"]\n\n[dependencies]\n' + dep_line
    )


INTERNAL_MANIFEST = (
    '[package]\nname = "bar"\nversion.workspace = true\nedition.workspace = true\n'
    'rust-version.workspace = true\npublish = false\n'
)


class CheckNewCrateTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="vtcode-new-crate-")
        self.root = Path(self._tmp.name)
        self.write(
            "Cargo.toml",
            '[workspace]\nmembers = ["crates/foo", "crates/bar"]\nresolver = "2"\n\n'
            '[workspace.package]\nversion = "0.1.0"\nedition = "2024"\n'
            'rust-version = "1.100.1"\nlicense = "MIT"\n\n'
            '[workspace.dependencies]\nfoo = { path = "crates/foo", version = "0.1.0" }\n'
            'bar = { path = "crates/bar", version = "0.1.0" }\n',
        )
        self.write("scripts/publish_extracted_crates.sh", "PUBLISH_CRATES=(\n\tfoo\n)\n")
        self.write("docs/architecture.md", "# architecture\n| foo | bar |\n")
        self.write_crate("foo", publishable_manifest())
        self.write_crate("bar", INTERNAL_MANIFEST)

    def tearDown(self):
        self._tmp.cleanup()

    def write(self, relative: str, text: str) -> None:
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def write_crate(self, name: str, manifest: str) -> None:
        base = f"crates/{name}"
        self.write(f"{base}/Cargo.toml", manifest)
        self.write(f"{base}/src/lib.rs", "pub fn answer() -> u32 { 42 }\n")
        self.write(f"{base}/AGENTS.md", f"# {name}\n\nTest guidance.\n")
        self.write(f"{base}/README.md", f"# {name}\n\nReadme.\n")

    def errors_for(self, name: str) -> list[str]:
        manifest, ws_deps, published, crate_table = module.workspace_context(self.root)
        findings = module.check_crate(self.root, name, manifest, ws_deps, published, crate_table)
        return [message for severity, _, message in findings if severity == module.ERROR]

    def run_cli(self, *args: str) -> tuple[int, str]:
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            status = module.main(list(args))
        return status, stdout.getvalue()

    def test_complete_publishable_crate_passes(self):
        self.assertEqual(self.errors_for("foo"), [])

    def test_internal_crate_exempt_from_packaging_rules(self):
        # bar has no license/description/keywords/categories and is not in
        # PUBLISH_CRATES; publish = false must exempt all of it.
        self.assertEqual(self.errors_for("bar"), [])

    def test_path_dependency_without_version_fails(self):
        self.write_crate("foo", publishable_manifest('bar = { path = "../bar" }\n'))
        errors = self.errors_for("foo")
        self.assertTrue(any("without `version`" in e for e in errors), errors)

    def test_path_dependency_with_version_passes(self):
        self.write_crate("foo", publishable_manifest('bar = { path = "../bar", version = "0.1.0" }\n'))
        self.assertEqual(self.errors_for("foo"), [])

    def test_renamed_path_dependency_without_version_fails(self):
        renamed = 'bar-alias = { package = "bar", path = "../bar" }\n'
        self.write_crate("foo", publishable_manifest(renamed))
        errors = self.errors_for("foo")
        self.assertTrue(any("without `version`" in e for e in errors), errors)

    def test_unparseable_manifest_is_a_finding_not_a_crash(self):
        self.write_crate("foo", "[package\n")
        errors = self.errors_for("foo")
        self.assertTrue(any("does not parse" in e for e in errors), errors)

    def test_stale_rust_version_fails(self):
        broken = publishable_manifest().replace(
            "rust-version.workspace = true", 'rust-version = "1.88"'
        )
        self.write_crate("foo", broken)
        errors = self.errors_for("foo")
        self.assertTrue(any("rust-version" in e for e in errors), errors)

    def test_missing_from_publish_crates_fails(self):
        self.write("scripts/publish_extracted_crates.sh", "PUBLISH_CRATES=(\n)\n")
        errors = self.errors_for("foo")
        self.assertTrue(any("PUBLISH_CRATES" in e for e in errors), errors)

    def test_missing_workspace_member_fails(self):
        root_manifest = (self.root / "Cargo.toml").read_text(encoding="utf-8")
        self.write(
            "Cargo.toml",
            root_manifest.replace('members = ["crates/foo", "crates/bar"]', 'members = ["crates/bar"]'),
        )
        errors = self.errors_for("foo")
        self.assertTrue(any("not listed" in e for e in errors), errors)

    def test_missing_agents_and_readme_fail(self):
        (self.root / "crates/foo/AGENTS.md").unlink()
        (self.root / "crates/foo/README.md").unlink()
        errors = self.errors_for("foo")
        self.assertTrue(any("AGENTS.md" in e for e in errors), errors)
        self.assertTrue(any("README.md" in e for e in errors), errors)

    def test_cli_enforce_and_warn_exit_codes(self):
        clean, _ = self.run_cli("--all", "--mode", "enforce", "--root", str(self.root))
        self.assertEqual(clean, 0)
        self.write_crate("foo", publishable_manifest('bar = { path = "../bar" }\n'))
        enforced, out = self.run_cli("--all", "--mode", "enforce", "--root", str(self.root))
        self.assertEqual(enforced, 1)
        self.assertIn("without `version`", out)
        warned, _ = self.run_cli("--all", "--mode", "warn", "--root", str(self.root))
        self.assertEqual(warned, 0)


if __name__ == "__main__":
    unittest.main()

