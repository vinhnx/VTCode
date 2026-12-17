#!/usr/bin/env python3
"""Enforce link-memory guards in the Cargo build profiles.

Debug information for every dependency is the largest driver of linker peak
RAM and target/ bloat: dependency debug info was about half of a debug binary
in measured builds, while line tables for the workspace crate alone cost
almost nothing. Keep dependency debug info off in the profiles used for local
development/tests and distribution artifacts; workspace crates still keep
their own debug info (dev has none, release-dist keeps line tables for crash
sidecars). Cargo's wildcard package override excludes workspace members, so
these tables touch dependencies only.

Profiles that inherit a guarded profile (test, ci, dev-fast,
release-dist-jemalloc) inherit its wildcard as well and need no duplicate.

Usage:
    python3 scripts/check_link_profile.py            # check this checkout
    python3 scripts/check_link_profile.py --root DIR
"""

from __future__ import annotations

import argparse
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST_REL = Path("Cargo.toml")
# Profiles whose dependency debug info must stay off.
GUARDED_PROFILES = ("dev", "release-dist")
WILDCARD_TABLE = '[profile.{name}.package."*"]'


def debug_is_off(value: object) -> bool:
    """Accept every Cargo spelling of disabled debug info: false, 0, "none"."""
    if value is False or value == "none":
        return True
    return isinstance(value, int) and not isinstance(value, bool) and value == 0


def check(root: Path) -> list[str]:
    """Return human-readable findings; an empty list means the guards hold."""
    try:
        manifest = tomllib.loads((root / MANIFEST_REL).read_text(encoding="utf-8"))
        profiles = manifest["profile"]
    except (OSError, KeyError, TypeError, tomllib.TOMLDecodeError) as exc:
        return [f"cannot read Cargo.toml profile inputs: {exc}"]
    if not isinstance(profiles, dict):
        return [f"Cargo.toml: profile is {type(profiles).__name__}, expected a table"]

    findings: list[str] = []
    for name in GUARDED_PROFILES:
        profile = profiles.get(name)
        if not isinstance(profile, dict):
            findings.append(
                f"Cargo.toml: missing [profile.{name}] table required for the "
                "dependency debug-info guard"
            )
            continue
        packages = profile.get("package")
        wildcard = packages.get("*") if isinstance(packages, dict) else None
        debug = wildcard.get("debug") if isinstance(wildcard, dict) else None
        if not debug_is_off(debug):
            table = WILDCARD_TABLE.format(name=name)
            findings.append(
                f"Cargo.toml: {table} must set debug = false (found {debug!r}); "
                "dependency debug info inflates linker peak RAM and artifact size"
            )
    return findings


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args(argv)
    findings = check(args.root)
    if findings:
        for finding in findings:
            print(f"ERROR: {finding}", file=sys.stderr)
        return 1
    print("Build profiles keep dependency debug info disabled.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
