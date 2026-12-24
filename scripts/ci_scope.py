#!/usr/bin/env python3
"""Decide which groups of CI jobs a pull request needs: Rust, web, desktop, or several.

Prints ``rust=<bool>``, ``web=<bool>`` and ``desktop=<bool>`` for ``$GITHUB_OUTPUT``. It needs no Rust toolchain, so ``ci.yml`` can ask
before it starts any Rust, macOS or Windows runner. ``select_tests.py`` then narrows the Rust tests by package.

The Rust jobs are skipped only when every changed file is on the short list of paths that cannot reach a Rust build.
Anything unknown runs them. ``scripts/tests/test_ci_scope.py`` checks that no file embedded in Rust code is on the list.

Usage:
    python3 scripts/ci_scope.py --base <sha>
"""

from __future__ import annotations

import argparse
import re
from pathlib import Path, PurePosixPath

from select_tests import changed_files_for_base

ROOT = Path(__file__).resolve().parents[1]

# Documentation that the binary embeds.
EMBEDDED_DOCS = frozenset({"docs/config/config_field_reference.md"})

# Inside a package these hold code and fixtures, so Markdown there can be a test input.
CODE_DIRS = frozenset({"src", "tests", "benches", "examples"})

# What the website and the WebMCP editor are built and tested from. Covers the `paths` of webmcp.yml.
WEB_DIRS = ("apps/", "resources/icons/")
WEB_FILES = frozenset(
    {
        ".github/workflows/ci.yml",
        ".github/workflows/webmcp.yml",
        "crates/codegen/vtcode-ui/src/theme/registry/curated.rs",
        "crates/codegen/vtcode-desktop/src/desktop/themes/mod.rs",
    }
)


def cannot_reach_rust(path: str) -> bool:
    """True when no Rust build, lint or test can depend on ``path``."""
    if path in EMBEDDED_DOCS:
        return False
    if path.startswith("apps/") or path in {".github/workflows/webmcp.yml", "CHANGELOG.md"}:
        return True
    if path.startswith("docs/"):
        return path.endswith(".md")
    parts = PurePosixPath(path).parts
    return parts[-1] in {"README.md", "AGENTS.md"} and not CODE_DIRS.intersection(parts)


def needs_rust(changed: list[str]) -> bool:
    """An empty diff counts as unknown, so it runs the Rust jobs."""
    return not changed or not all(cannot_reach_rust(path) for path in changed)


def needs_web(changed: list[str]) -> bool:
    return any(path.startswith(WEB_DIRS) or path in WEB_FILES for path in changed)


def desktop_paths() -> list[str]:
    """The ``paths`` that start desktop-macos.yml on main, so pull requests and main share one list."""
    workflow = (ROOT / ".github/workflows/desktop-macos.yml").read_text(encoding="utf-8")
    block = re.search(r"^    paths:\n((?:      - .*\n)+)", workflow, re.M)
    if block is None:
        raise ValueError("desktop-macos.yml has no paths list")
    return re.findall(r'^      - "([^"]+)"$', block.group(1), re.M)


def needs_desktop(changed: list[str]) -> bool:
    """An empty diff counts as unknown, so it runs the desktop job."""
    paths = desktop_paths()
    folders = tuple(path.removesuffix("**") for path in paths if path.endswith("/**"))
    return not changed or any(path in paths or path.startswith(folders) for path in changed)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--base", required=True, help="base git sha to diff against")
    args = parser.parse_args()
    changed = changed_files_for_base(args.base, str(ROOT))
    print(f"rust={str(needs_rust(changed)).lower()}")
    print(f"web={str(needs_web(changed)).lower()}")
    print(f"desktop={str(needs_desktop(changed)).lower()}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
