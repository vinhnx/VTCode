#!/usr/bin/env python3
"""Warn when production code changes land without any documentation change.

Converts the root AGENTS.md rule "every new major feature must update docs"
(user-facing docs, prompt guidance, tool schema, ThreadEvent contract) into
a warn-mode gate. Warn-only by design: the gate cannot tell a feature from a
refactor, so it names the uncovered code areas and lets a human (or agent)
judge. Wire-up lives in `scripts/common.sh` governance gates.

Usage:
  python3 scripts/check_feature_docs.py [--mode warn|enforce] [--base <ref>]

The default base mirrors the commit-subject gate: HEAD~20 when it resolves,
otherwise HEAD (an empty range never warns).
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

CODE_FILE = re.compile(r"^((crates|apps)/.*/src/|src/).*\.rs$")
DOC_MARKERS = ("docs/", "/prompts/", "vtcode-exec-events")


def uncovered_code_areas(changed: list[str]) -> list[str]:
    """Return code areas changed without any docs/prompts/events change."""
    code = [path for path in changed if CODE_FILE.match(path)]
    if not code:
        return []
    if any(path.startswith("docs/") or path.endswith("AGENTS.md") for path in changed):
        return []
    if any(marker in path for path in changed for marker in DOC_MARKERS[1:]):
        return []

    def area(path: str) -> str:
        parts = path.split("/")
        return "/".join(parts[:3]) if path.startswith("crates/") else parts[0]

    return sorted({area(path) for path in code})


def changed_files(root: Path, base: str) -> list[str]:
    result = subprocess.run(
        ["git", "diff", "--name-only", f"{base}..HEAD"],
        cwd=root,
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        return []
    return [line for line in result.stdout.splitlines() if line]


def default_base(root: Path) -> str:
    probe = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", "HEAD~20^{commit}"],
        cwd=root,
        capture_output=True,
        check=False,
    )
    return "HEAD~20" if probe.returncode == 0 else "HEAD"


def main(argv: list[str] | None = None, root: Path = REPO_ROOT) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("warn", "enforce"), default="warn")
    parser.add_argument("--base", default=None, help="diff base ref (default: HEAD~20 or HEAD)")
    parser.add_argument("--root", type=Path, default=root, help="repo root (default: repo root)")
    args = parser.parse_args(argv)

    areas = uncovered_code_areas(changed_files(args.root, args.base or default_base(args.root)))
    for area_name in areas:
        print(
            f"WARN feature-docs: {area_name} changed without docs/, prompt "
            "guidance, or ThreadEvent changes in range; update the matching "
            "surface or ignore if this was a refactor."
        )
    if areas and args.mode == "enforce":
        print("Feature documentation contract violated (see warnings above).", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
