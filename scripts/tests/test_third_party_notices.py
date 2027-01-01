#!/usr/bin/env python3
"""Risk-first coverage for the vendored-crate attribution gate.

The failure mode is silent drift in a hand-written notice, not a panic: every
case below uses asymmetric inputs (only one field changed at a time) with an
explicit finding oracle, plus a matching fixture that must pass so a checker
that always fails cannot hide behind the negative tests.
"""

import importlib.util
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location(
    "check_third_party_notices", ROOT / "scripts" / "check_third_party_notices.py"
)
gate = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(gate)

VENDORED_VERSION = "1.0.0"


def manifest(version: str) -> str:
    return (
        '[package]\nname = "gpui-component"\n'
        f'version = "{version}"\n'
    )


def header(
    version: str, source: str = "https://github.com/longbridge/gpui-kit"
) -> str:
    return (
        "longbridge GPUI Component (vendored)\n"
        f"  Source: {source}\n"
        f"  Snapshot: gpui-component {version}\n"
        "  License: Apache License, Version 2.0\n"
    )


class SyntheticCheckout:
    def __init__(
        self, manifest_text: str, header_text: str, notices_text: str | None = None
    ):
        self._tmp = tempfile.TemporaryDirectory(prefix="notices-gate-")
        self.root = Path(self._tmp.name)
        paths = {
            gate.MANIFEST_REL: manifest_text,
            gate.HEADER_REL: header_text,
            gate.NOTICES_REL: header_text if notices_text is None else notices_text,
        }
        for relative, text in paths.items():
            target = self.root / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text, encoding="utf-8")

    def close(self):
        self._tmp.cleanup()


class CheckoutTests(unittest.TestCase):
    def test_checkout_notice_names_the_vendored_snapshot(self):
        self.assertEqual(gate.check(ROOT), [])


class SyntheticTests(unittest.TestCase):
    def setUp(self):
        self.checkouts: list[SyntheticCheckout] = []

    def tearDown(self):
        for checkout in self.checkouts:
            checkout.close()

    def make(
        self, manifest_text: str, header_text: str, notices_text: str | None = None
    ):
        checkout = SyntheticCheckout(manifest_text, header_text, notices_text)
        self.checkouts.append(checkout)
        return checkout

    def test_matching_files_pass(self):
        checkout = self.make(manifest(VENDORED_VERSION), header(VENDORED_VERSION))
        self.assertEqual(gate.check(checkout.root), [])

    def test_version_drift_is_reported(self):
        checkout = self.make(manifest(VENDORED_VERSION), header("0.12.0"))
        findings = gate.check(checkout.root)
        self.assertTrue(any("version" in finding for finding in findings), findings)
        self.assertFalse(any("exactly one" in finding for finding in findings), findings)

    def test_generated_notice_with_a_different_header_is_reported(self):
        # Snapshot line is correct in both files; only the surrounding manual
        # header differs, so only the prefix check can catch this.
        checkout = self.make(
            manifest(VENDORED_VERSION),
            header(VENDORED_VERSION),
            header(VENDORED_VERSION, source="https://example.invalid/gpui-kit"),
        )
        findings = gate.check(checkout.root)
        self.assertTrue(
            any("no longer starts" in finding for finding in findings), findings
        )
        self.assertFalse(any("version" in finding for finding in findings), findings)

    def test_missing_snapshot_line_is_reported(self):
        checkout = self.make(
            manifest(VENDORED_VERSION),
            "longbridge GPUI Component (vendored)\n  License: Apache License, Version 2.0\n",
        )
        findings = gate.check(checkout.root)
        self.assertTrue(any("exactly one" in finding for finding in findings), findings)


if __name__ == "__main__":
    unittest.main()
