#!/usr/bin/env python3
"""Decide which checks a change needs: Rust, web, Windows and Mac.

Prints ``rust``, ``web``, ``windows`` and ``mac`` as ``<name>=<bool>`` lines. ``ci.yml`` starts its jobs from the first
three. The pre-push hook reads ``mac``: those checks run on the developer's Mac (``scripts/check.sh macos``), because
GitHub has few free macOS runners. It needs no Rust toolchain. ``select_tests.py`` then narrows the Rust tests by package.

The Rust jobs are skipped only when every changed file is on the short list of paths that cannot reach a Rust build.
Anything unknown runs them. ``scripts/tests/test_ci_scope.py`` checks that no file embedded in Rust code is on the list.

Usage:
    python3 scripts/ci_scope.py --base <sha>          # a pull request
    python3 scripts/ci_scope.py --base <sha> --main   # main, since the commit <sha> that last passed
"""

from __future__ import annotations

import argparse
from pathlib import Path, PurePosixPath

from select_tests import changed_files_for_base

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

# What the desktop app is built, tested and packaged from. A trailing slash means the whole folder.
DESKTOP_PATHS = frozenset(
    {
        "Cargo.toml",
        "Cargo.lock",
        "crates/codegen/vtcode-desktop/",
        "crates/codegen/vtcode-bash-runner/",
        "crates/codegen/vtcode-core/src/cli/",
        "crates/codegen/vtcode-ui/src/tui/",
        "crates/common/vtcode-desktop-protocol/",
        "src/agent/runloop/unified/",
        "src/cli/desktop_server/",
        "src/cli/dispatch/commands.rs",
        "src/cli/mod.rs",
        "src/main.rs",
        "src/startup/",
        "tests/desktop_server.rs",
        "scripts/package-desktop-macos.sh",
        "scripts/open-desktop-macos.sh",
        "scripts/check.sh",
        "scripts/install.sh",
        "scripts/tests/test_package_desktop_macos.sh",
        "scripts/tests/test_open_desktop_macos.sh",
        "scripts/tests/test_install_desktop.sh",
        ".github/workflows/desktop-macos.yml",
    }
)

# Sandbox, terminal and process code that differs by operating system, and the lockfile, which holds dependencies for one
# platform only. Windows runs these on pull requests; everything else is smoke-tested there after it reaches main.
PLATFORM_PREFIXES = (
    "Cargo.lock",
    "crates/codegen/vtcode-bash-runner/",
    "crates/codegen/vtcode-core/src/sandboxing/",
    "crates/codegen/vtcode-core/src/tools/handlers/sandboxing",
    "crates/codegen/vtcode-core/src/tools/pty",
    "crates/codegen/vtcode-core/src/tools/registry/executors/sandbox_runtime",
    "crates/codegen/vtcode-core/tests/pty_",
    "crates/codegen/vtcode-safety/",
    "src/cli/sandbox_debug.rs",
)


def cannot_reach_rust(path: str) -> bool:
    """True when no Rust build, lint or test can depend on ``path``."""
    # Vendored crates are upstream code, which may embed its own README.
    if path in EMBEDDED_DOCS or path.startswith("patches/"):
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


def needs_mac(changed: list[str]) -> bool:
    """An empty diff counts as unknown, so it runs the Mac checks."""
    folders = tuple(path for path in DESKTOP_PATHS if path.endswith("/"))
    return not changed or any(
        path in DESKTOP_PATHS or (path.startswith((*folders, *PLATFORM_PREFIXES)) and not cannot_reach_rust(path))
        for path in changed
    )


def needs_windows(changed: list[str], *, on_main: bool) -> bool:
    """An empty diff counts as unknown, so it runs the Windows job."""
    if on_main or not changed:
        return needs_rust(changed)
    return any(
        path == ".github/workflows/ci.yml" or (path.startswith(PLATFORM_PREFIXES) and not cannot_reach_rust(path))
        for path in changed
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--base", required=True, help="git sha to diff against")
    parser.add_argument("--main", action="store_true", help="also cover what pull requests leave to main")
    parser.add_argument("--head", default="HEAD", help="Commit to compare instead of the checkout.")
    args = parser.parse_args()
    changed = changed_files_for_base(args.base, str(Path(__file__).resolve().parents[1]), args.head)
    needs = {
        "rust": needs_rust(changed),
        "web": needs_web(changed),
        "windows": needs_windows(changed, on_main=args.main),
        "mac": needs_mac(changed),
    }
    for name, needed in needs.items():
        print(f"{name}={str(needed).lower()}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
