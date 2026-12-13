#!/usr/bin/env python3
"""Block new tracked plan/archive folders (plans and archives live in git history).

Living plan files in git rot silently: they restate shipped code, go stale,
and still cost context on every read. This gate fails when any tracked file
sits under a plan/archive directory or matches the plan filename pattern in
`docs/project/`. Tracked survivors that predate the gate (for example
`docs/project/plan-loop-engineering.md`, a design doc rather than a task
plan) do not match the patterns and stay allowed.

Usage:
  python3 scripts/check_no_plan_dirs.py [--root <path>]
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

BANNED_PREFIXES = (
    "plans/",
    "archive/",
    "archives/",
    "docs/archive/",
    "docs/archives/",
    "docs/plans/",
)
PLAN_FILENAME = re.compile(r"^docs/project/[^/]*[-_]plan(s)?\.md$")


def banned_paths(tracked: list[str]) -> list[str]:
    return [
        path
        for path in tracked
        if path.startswith(BANNED_PREFIXES) or PLAN_FILENAME.match(path)
    ]


def tracked_files(root: Path) -> list[str]:
    result = subprocess.run(
        ["git", "ls-files"],
        cwd=root,
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        # Fail closed: an unreadable index must not silently pass the gate.
        raise RuntimeError(
            f"`git ls-files` failed in {root} (exit {result.returncode}): "
            f"{result.stderr.strip()}"
        )
    return [line for line in result.stdout.splitlines() if line]


def main(argv: list[str] | None = None, root: Path = REPO_ROOT) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--root", type=Path, default=root, help="repo root (default: repo root)"
    )
    args = parser.parse_args(argv)

    try:
        tracked = tracked_files(args.root)
    except RuntimeError as exc:
        print(f"check_no_plan_dirs: {exc}", file=sys.stderr)
        return 1
    banned = banned_paths(tracked)
    if banned:
        listing = "\n".join(f"- {path}" for path in banned)
        print(
            "Tracked plan/archive files found (git history is the archive):\n"
            f"{listing}\n\n"
            "Remediation:\n"
            "1. Delete the file (or `git rm` it); shipped behavior belongs in code, tests, and living docs under docs/.\n"
            "2. Unshipped work belongs in the issue tracker, not a committed plan file.\n"
            "3. Re-run: python3 scripts/check_no_plan_dirs.py",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
