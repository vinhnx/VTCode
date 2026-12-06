#!/usr/bin/env python3
"""Warn or enforce Conventional Commits subject format."""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

CONVENTIONAL_TYPES = (
    "feat",
    "fix",
    "perf",
    "refactor",
    "security",
    "docs",
    "test",
    "build",
    "ci",
    "deps",
    "chore",
    "style",
    "revert",
)

SUBJECT_RE = re.compile(
    r"^(?P<type>[a-z]+)(?P<scope>\([^)]+\))?(?P<breaking>!)?: (?P<subject>.+)$"
)

EXCLUDED_RE = re.compile(
    r"(?i)^(?:"
    r"chore\(release\):"
    r"|chore: Release$"
    r"|.*bump version.*to"
    r"|.*update version.*number"
    r"|.*version bump"
    r"|chore.*version|chore.*release|build.*version"
    r"|update homebrew"
    r"|update[^\n]*todo"
    r"|docs\(todos?\)"
    r"|docs\(project\)[^\n]*todo"
    r"|docs: update[^\n]*todo"
    r"|update project$"
    r"|updates?(\s|:|$)"
    r"|.*update changelog for"
    r".*\[skip ci\]"
    r"|Merge (pull request|branch)"
    r")"
)


def check_subject(subject: str) -> str | None:
    """Return an error string, or None when the subject is acceptable."""
    line = subject.strip()
    if not line:
        return "empty commit subject"
    if EXCLUDED_RE.match(line):
        return None
    match = SUBJECT_RE.match(line)
    if not match:
        return f"not Conventional Commits (expected `type(scope): subject`): {line!r}"
    if match.group("type") not in CONVENTIONAL_TYPES:
        known = ", ".join(CONVENTIONAL_TYPES)
        return f"unknown commit type {match.group('type')!r} (expected one of {known})"
    if not match.group("subject").strip():
        return "empty subject after `type(scope): ` prefix"
    return None


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Validate commit subjects follow Conventional Commits.",
    )
    parser.add_argument(
        "--mode",
        choices=("warn", "enforce"),
        default="warn",
        help="warn: report only; enforce: fail on findings.",
    )
    parser.add_argument(
        "--stdin",
        action="store_true",
        help="Read commit subjects (one per line) from stdin.",
    )
    parser.add_argument(
        "--file",
        type=Path,
        default=None,
        help="Read the commit message from a file (commit-msg hook passes the path).",
    )
    parser.add_argument(
        "commits",
        nargs="*",
        help="Commit ranges or SHAs to check (default: HEAD).",
    )
    return parser.parse_args(argv)


def subjects_from_git(revs: list[str]) -> list[str] | None:
    cmd = ["git", "log", "--format=%s"]
    if revs:
        cmd.extend(revs)
    else:
        cmd.append("HEAD")
    out = subprocess.run(
        cmd, capture_output=True, text=True, cwd=REPO_ROOT, check=False
    )
    if out.returncode != 0:
        print(f"git log failed: {out.stderr.strip()}", file=sys.stderr)
        return None
    return [line for line in out.stdout.splitlines() if line.strip()]


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if args.file is not None:
        try:
            text = args.file.read_text(encoding="utf-8", errors="ignore")
        except OSError as exc:
            print(f"cannot read {args.file}: {exc}", file=sys.stderr)
            return 1
        subjects = [text.splitlines()[0]] if text.splitlines() else []
    elif args.stdin:
        subjects = [line for line in sys.stdin.read().splitlines() if line.strip()]
    else:
        subjects = subjects_from_git(args.commits)
        if subjects is None:
            # A git failure is a gate failure even in warn mode: reporting
            # success here would claim the subjects were checked when none were.
            return 1
    problems = []
    for subject in subjects:
        err = check_subject(subject)
        if err is not None:
            problems.append(err)
    for problem in problems:
        print(f"commit-msg: {problem}", file=sys.stderr)
    if problems and args.mode == "enforce":
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
