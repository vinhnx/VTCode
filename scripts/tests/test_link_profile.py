#!/usr/bin/env python3
"""Risk-first coverage for the build-profile link-memory gate.

The failure mode is silent regression after a profile edit: a wildcard package
override is dropped or sets debug info again, and the next local or distribution
link pays the memory cost. Each synthetic case changes one field with an
explicit finding oracle, plus a matching fixture that must pass so an
always-fail checker cannot hide in the negative tests.
"""

import importlib.util
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location(
    "check_link_profile", ROOT / "scripts" / "check_link_profile.py"
)
assert _spec is not None and _spec.loader is not None
gate = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(gate)

DEV_WILDCARD = '[profile.dev.package."*"]\ndebug = false\n'
DIST_WILDCARD = '[profile.release-dist.package."*"]\ndebug = false\n'


def manifest_text(
    dev: str = DEV_WILDCARD, dist: str = DIST_WILDCARD, extra: str = ""
) -> str:
    return (
        "[profile.dev]\ndebug = 0\n\n"
        + dev
        + "\n[profile.release-dist]\ndebug = 1\n\n"
        + dist
        + "\n"
        + extra
    )


class SyntheticCheckout:
    def __init__(self, manifest: str):
        self._tmp = tempfile.TemporaryDirectory(prefix="link-profile-gate-")
        self.root = Path(self._tmp.name)
        (self.root / "Cargo.toml").write_text(manifest, encoding="utf-8")

    def close(self):
        self._tmp.cleanup()


class CheckoutTests(unittest.TestCase):
    def test_checkout_keeps_dependency_debug_info_disabled(self):
        self.assertEqual(gate.check(ROOT), [])


class SyntheticTests(unittest.TestCase):
    def setUp(self):
        self.checkouts: list[SyntheticCheckout] = []

    def make(self, manifest: str) -> Path:
        checkout = SyntheticCheckout(manifest)
        self.checkouts.append(checkout)
        return checkout.root

    def tearDown(self):
        for checkout in self.checkouts:
            checkout.close()

    def test_matching_profiles_pass(self):
        self.assertEqual(gate.check(self.make(manifest_text())), [])

    def test_missing_dev_wildcard_is_reported(self):
        findings = gate.check(self.make(manifest_text(dev="")))
        self.assertEqual(len(findings), 1, findings)
        self.assertIn('[profile.dev.package."*"]', findings[0])
        self.assertIn("debug = false", findings[0])

    def test_missing_release_dist_wildcard_is_reported(self):
        findings = gate.check(self.make(manifest_text(dist="")))
        self.assertEqual(len(findings), 1, findings)
        self.assertIn('[profile.release-dist.package."*"]', findings[0])

    def test_debug_true_is_reported_for_that_profile_only(self):
        dev = '[profile.dev.package."*"]\ndebug = true\n'
        findings = gate.check(self.make(manifest_text(dev=dev)))
        self.assertEqual(len(findings), 1, findings)
        self.assertIn('[profile.dev.package."*"]', findings[0])
        self.assertNotIn("release-dist", findings[0])

    def test_full_debug_level_is_reported(self):
        dist = '[profile.release-dist.package."*"]\ndebug = 2\n'
        findings = gate.check(self.make(manifest_text(dist=dist)))
        self.assertEqual(len(findings), 1, findings)
        self.assertIn('[profile.release-dist.package."*"]', findings[0])
        self.assertIn("found 2", findings[0])

    def test_zero_and_none_spellings_pass(self):
        manifest = manifest_text(
            dev='[profile.dev.package."*"]\ndebug = 0\n',
            dist='[profile.release-dist.package."*"]\ndebug = "none"\n',
        )
        self.assertEqual(gate.check(self.make(manifest)), [])

    def test_both_wildcards_missing_reports_both_profiles(self):
        findings = gate.check(self.make(manifest_text(dev="", dist="")))
        self.assertEqual(len(findings), 2, findings)
        self.assertTrue(any('[profile.dev.package."*"]' in f for f in findings))
        self.assertTrue(
            any('[profile.release-dist.package."*"]' in f for f in findings)
        )

    def test_missing_profile_table_is_reported(self):
        findings = gate.check(self.make("[profile.dev]\ndebug = 0\n\n" + DEV_WILDCARD))
        self.assertEqual(len(findings), 1, findings)
        self.assertIn("missing [profile.release-dist] table", findings[0])

    def test_unrelated_profiles_and_aliases_need_no_duplicate(self):
        extra = (
            "[profile.release-fast]\nopt-level = 1\n\n"
            '[profile.release-dist-jemalloc]\ninherits = "release-dist"\n'
        )
        self.assertEqual(gate.check(self.make(manifest_text(extra=extra))), [])

    def test_malformed_manifest_is_a_finding_not_a_crash(self):
        findings = gate.check(self.make("[profile.dev\ndebug = 0\n"))
        self.assertEqual(len(findings), 1, findings)
        self.assertIn("cannot read Cargo.toml", findings[0])


if __name__ == "__main__":
    unittest.main()
