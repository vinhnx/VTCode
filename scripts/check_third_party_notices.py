#!/usr/bin/env python3
"""Verify the manual third-party notice header against the vendored crate.

VT Code vendors longbridge's `gpui-component` under `patches/gpui-component`
(Apache-2.0, notices retained in-tree). The manual header in
THIRD-PARTY-NOTICES names that vendored version by hand, while the vendored
crate already carries its identity in its manifest, so the two can drift
silently. This gate compares them and also checks that the generated notices
still begin with the current header.

The earlier `gpui-pre-macos` snapshot vendoring retired with the gpui-kit
1.0.0 migration: GPUI 0.3.0 proper now comes from crates.io, so its license
flows through the generated notices like every other dependency.

Usage:
    python3 scripts/check_third_party_notices.py          # check this checkout
    python3 scripts/check_third_party_notices.py --root DIR
"""

from __future__ import annotations

import argparse
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST_REL = Path("patches/gpui-component/Cargo.toml")
HEADER_REL = Path("scripts/templates/third-party-header.txt")
NOTICES_REL = Path("THIRD-PARTY-NOTICES")
CRATE = "gpui-component"
SNAPSHOT_LINE = re.compile(
    r"^[ \t]*Snapshot:[ \t]*(\S+)[ \t]+(\S+)[ \t]*$",
    re.MULTILINE,
)


def vendored_version(root: Path) -> str:
    """Return the vendored crate version from its manifest, one source of truth."""
    data = tomllib.loads((root / MANIFEST_REL).read_text(encoding="utf-8"))
    return data["package"]["version"]


def check(root: Path) -> list[str]:
    """Return human-readable findings; an empty list means the notices agree."""
    try:
        version = vendored_version(root)
        header = (root / HEADER_REL).read_text(encoding="utf-8")
    except (OSError, KeyError, TypeError, tomllib.TOMLDecodeError) as exc:
        return [f"cannot read vendored crate metadata or notice header: {exc}"]

    findings: list[str] = []
    matches = [m for m in SNAPSHOT_LINE.findall(header) if m[0] == CRATE]
    if len(matches) != 1:
        findings.append(
            f"{HEADER_REL}: expected exactly one '{CRATE}' Snapshot line, "
            f"found {len(matches)}"
        )
    else:
        _, header_version = matches[0]
        if header_version != version:
            findings.append(
                f"{HEADER_REL}: snapshot version {header_version} "
                f"but vendored crate is {version}"
            )

    try:
        notices = (root / NOTICES_REL).read_text(encoding="utf-8")
    except OSError as exc:
        findings.append(f"cannot read {NOTICES_REL}: {exc}")
    else:
        if not notices.startswith(header):
            findings.append(
                f"{NOTICES_REL} no longer starts with {HEADER_REL}; "
                "regenerate with scripts/generate-notices.sh"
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
        print(
            "Update scripts/templates/third-party-header.txt to match the "
            "vendored crate, then run scripts/generate-notices.sh.",
            file=sys.stderr,
        )
        return 1
    print("Third-party vendored-crate attribution matches the vendored crate.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
