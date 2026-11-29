#!/usr/bin/env python3
"""Risk-first coverage for the workspace version-unity gate.

The failure mode is silent version drift, not a panic: a sibling dependency can
be pinned to an older version (the semver-trick footprint) or Cargo.lock can
resolve one crate at two versions (the ecosystem split). Each synthetic case
changes only one field, has an explicit finding oracle, and a matching fixture
passes so an always-fail checker cannot hide in the negative tests.
"""

import importlib.util
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location(
    "check_workspace_version_unity",
    ROOT / "scripts" / "check_workspace_version_unity.py",
)
gate = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(gate)

VERSION = "0.1.0"


def root_manifest(sibling_req: str = VERSION) -> str:
    return (
        "[workspace.package]\n"
        f'version = "{VERSION}"\n\n'
        "[workspace]\n"
        'members = ["crates/vtcode-alpha"]\n\n'
        "[workspace.dependencies]\n"
        f'vtcode-core = {{ path = "crates/vtcode-core", version = "{sibling_req}" }}\n\n'
        "[package]\n"
        'name = "root"\n'
        f'version = "{VERSION}"\n'
    )


def member_manifest(
    dep_line: str = "vtcode-core = { workspace = true }",
    version_line: str = f'version = "{VERSION}"',
) -> str:
    return (
        "[package]\n"
        'name = "vtcode-alpha"\n'
        f"{version_line}\n\n"
        "[dependencies]\n"
        f"{dep_line}\n"
    )


def lock_text(versions: dict[str, list[str]] | None = None) -> str:
    packages = versions or {
        "vtcode-core": [VERSION],
        "vtcode-alpha": [VERSION],
        "serde": ["1.0.0", "1.1.0"],  # a third party may legitimately split
    }
    return "version = 4\n\n" + "".join(
        f'[[package]]\nname = "{name}"\nversion = "{version}"\n\n'
        for name, found in packages.items()
        for version in found
    )


class SyntheticCheckout:
    def __init__(self, manifest: str, member: str, lock: str):
        self._tmp = tempfile.TemporaryDirectory(prefix="version-unity-gate-")
        self.root = Path(self._tmp.name)
        (self.root / "Cargo.toml").write_text(manifest, encoding="utf-8")
        (self.root / "Cargo.lock").write_text(lock, encoding="utf-8")
        member_dir = self.root / "crates" / "vtcode-alpha"
        member_dir.mkdir(parents=True)
        (member_dir / "Cargo.toml").write_text(member, encoding="utf-8")

    def close(self):
        self._tmp.cleanup()


class CheckoutTests(unittest.TestCase):
    def test_checkout_keeps_one_version_per_vtcode_crate(self):
        self.assertEqual(gate.check(ROOT), [])


class SyntheticTests(unittest.TestCase):
    def setUp(self):
        self.checkouts: list[SyntheticCheckout] = []

    def tearDown(self):
        for checkout in self.checkouts:
            checkout.close()

    def make(
        self,
        manifest: str | None = None,
        member: str | None = None,
        lock: str | None = None,
    ):
        checkout = SyntheticCheckout(
            root_manifest() if manifest is None else manifest,
            member_manifest() if member is None else member,
            lock_text() if lock is None else lock,
        )
        self.checkouts.append(checkout)
        return checkout

    def test_matching_versions_pass(self):
        self.assertEqual(gate.check(self.make().root), [])

    def test_workspace_dependency_at_an_older_version_is_reported(self):
        checkout = self.make(manifest=root_manifest(sibling_req="0.0.9"))
        findings = gate.check(checkout.root)
        self.assertEqual(len(findings), 1, findings)
        self.assertIn("Cargo.toml", findings[0])
        self.assertIn("vtcode-core", findings[0])
        self.assertIn("0.0.9", findings[0])

    def test_member_dependency_pinned_to_an_older_version_is_reported(self):
        checkout = self.make(
            member=member_manifest(
                'vtcode-core = { version = "0.0.9", path = "../vtcode-core" }'
            )
        )
        findings = gate.check(checkout.root)
        self.assertEqual(len(findings), 1, findings)
        self.assertIn("crates/vtcode-alpha/Cargo.toml", findings[0])
        self.assertIn("vtcode-core", findings[0])

    def test_member_dependency_given_as_a_bare_version_is_reported(self):
        checkout = self.make(member=member_manifest('vtcode-core = "0.0.9"'))
        findings = gate.check(checkout.root)
        self.assertEqual(len(findings), 1, findings)
        self.assertIn("vtcode-core", findings[0])

    def test_dependency_inheriting_only_its_version_passes(self):
        # Cargo allows `version.workspace = true` plus extra dep keys.
        checkout = self.make(
            member=member_manifest(
                "vtcode-core = { version.workspace = true, features = [] }"
            )
        )
        self.assertEqual(gate.check(checkout.root), [])

    def test_target_specific_dependency_is_checked_too(self):
        member = (
            member_manifest("") + "[target.'cfg(unix)'.dependencies]\n"
            'vtcode-core = { version = "0.0.9", path = "../vtcode-core" }\n'
        )
        checkout = self.make(member=member)
        findings = gate.check(checkout.root)
        self.assertEqual(len(findings), 1, findings)
        self.assertIn("vtcode-core", findings[0])

    def test_path_only_member_dependency_has_no_version_to_check(self):
        # xtask depends on vtcode-core by path alone; that is intentional.
        checkout = self.make(
            member=member_manifest('vtcode-core = { path = "../vtcode-core" }')
        )
        self.assertEqual(gate.check(checkout.root), [])

    def test_member_package_version_drift_is_reported(self):
        checkout = self.make(member=member_manifest(version_line='version = "0.0.9"'))
        findings = gate.check(checkout.root)
        self.assertEqual(len(findings), 1, findings)
        self.assertIn("crates/vtcode-alpha/Cargo.toml", findings[0])
        self.assertIn("[package].version", findings[0])

    def test_member_inheriting_the_workspace_version_passes(self):
        checkout = self.make(
            member=member_manifest(version_line="version.workspace = true")
        )
        self.assertEqual(gate.check(checkout.root), [])

    def test_two_locked_versions_of_one_vtcode_crate_are_reported(self):
        checkout = self.make(
            lock=lock_text(
                {
                    "vtcode-core": [VERSION, "0.0.9"],
                    "vtcode-alpha": [VERSION],
                }
            )
        )
        findings = gate.check(checkout.root)
        self.assertEqual(len(findings), 1, findings)
        self.assertIn("Cargo.lock", findings[0])
        self.assertIn("vtcode-core", findings[0])

    def test_split_third_party_lock_versions_are_ignored(self):
        # The matching fixture already contains serde at two versions.
        self.assertEqual(gate.check(self.make().root), [])


if __name__ == "__main__":
    unittest.main()
