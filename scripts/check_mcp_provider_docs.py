#!/usr/bin/env python3
"""Fail when a new third-party provider guide or example is added.

Policy: docs/CONTRIBUTING.md#out-of-scope-contributions. The project no longer
accepts per-vendor setup documentation — MCP server guides or LLM/custom
provider guides — because those guides rot as endpoints, auth flows, and tool
catalogs change, and vendor-authored docs are indistinguishable from promotion.

This is a deterministic gate on purpose. The same rule also appears as review
guidance in `.coderabbit.yaml`, but LLM review is advisory and, on the Free plan,
does not run on pull requests at all. A repository policy needs an owner whose
verdict does not depend on plan tier or model output.

Scope is deliberately narrow so it cannot block legitimate work:

- Provider guides and examples that already exist are grandfathered. Editing or
  improving them is allowed; only *new* provider identities are rejected.
- The generic MCP surface stays open: `docs/guides/mcp-integration.md`,
  `docs/guides/mcp-interop.md`, and the `mcp` docs directory are not matched.
- Removing a stale guide is always allowed.
- Renaming, relocating, or re-suffixing a guide does not create a new identity:
  `docs/guides/<vendor>-mcp-guide.md`, `docs/guides/vendors/<vendor>-mcp.md`,
  and `docs/examples/<vendor>.toml` are matched the same as the canonical names.
- A new `docs/providers/<vendor>.md` guide is rejected only when the change is
  docs-only. A guide that ships with code for a built-in provider is allowed,
  because the code is the deliverable and the guide documents it. (PR #840 added
  `docs/providers/infer.md` with no code and passed the old `*-mcp.md` gate.)

Usage: python3 scripts/check_mcp_provider_docs.py [--root PATH]
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
from pathlib import Path


REPO_ROOT = Path(__file__).resolve().parent.parent

# CI sets this to the pull request's base SHA (github.event.pull_request.base.sha).
# It is the only reliable comparison point in a shallow checkout: without it the
# gate falls back to the root commit, which a shallow clone does not contain.
BASE_SHA_ENV = "VTCODE_PROVIDER_DOCS_BASE_SHA"

GUIDE_DIR = "docs/guides"
EXAMPLE_DIR = "docs/examples"
PROVIDER_GUIDE_DIR = "docs/providers"
GUIDE_SUFFIX = "-mcp.md"
EXAMPLE_SUFFIX = "-mcp.toml"
# Generic docs that share a watched directory but are not per-vendor guides.
GENERIC_GUIDES = {
    "docs/guides/mcp-integration.md",
    "docs/guides/mcp-interop.md",
}
GENERIC_EXAMPLES = {
    "docs/examples/background-subagent-demo.md",
}
GENERIC_PROVIDER_GUIDES = {
    "docs/providers/provider_guides.md",
    "docs/providers/local-servers.md",
}
# Suffixes that mark a provider guide/example regardless of where it sits.
MCP_GUIDE_SUFFIXES = ("-mcp.md", "-mcp-guide.md", "-mcp_guide.md")
MCP_EXAMPLE_SUFFIXES = ("-mcp.toml", ".toml")

REMOVAL_HINT = (
    "Remediation:\n"
    "1. Move the setup guide to the vendor's own documentation site.\n"
    "2. For MCP servers, point users at the generic [[mcp.providers]]\n"
    "   configuration in docs/guides/mcp-integration.md instead.\n"
    "3. For LLM/custom providers, document the generic custom-provider\n"
    "   configuration instead of a per-vendor guide.\n"
    "4. See docs/CONTRIBUTING.md#out-of-scope-contributions for the policy."
)


def tracked_provider_docs(root: Path) -> set[str]:
    """Provider guide/example paths that already exist in the committed tree.

    `git ls-tree HEAD` is used instead of `git ls-files` on purpose: `ls-files`
    also lists staged additions, which would let a newly `git add`-ed provider
    guide grandfather itself and slip through the pre-commit path.
    """
    return {
        _provider_key(path) for path in _committed_paths(root) if _provider_key(path)
    }


def tracked_provider_docs(root: Path, base: str | None = None) -> set[str]:
    """Provider guide/example paths that already exist in the comparison base.

    The baseline must come from the *base* revision, not `HEAD`. A provider guide
    committed on the branch is in `HEAD`, so using HEAD would grandfather the very
    addition this gate exists to reject, and a clean checkout of that branch would
    pass. `git ls-tree` is used instead of `git ls-files` for the same reason it
    replaced it earlier: `ls-files` also lists staged additions.
    """
    return {
        _provider_key(path)
        for path in _committed_paths(root, base)
        if _provider_key(path)
    }


def _resolve_base(root: Path, base: str | None) -> str | None:
    """The revision to compare against, or None when it cannot be determined.

    Order: an explicit base, the CI-provided base SHA (BASE_SHA_ENV), the
    merge-base with the upstream default branch, then the root commit. Falling
    back to the root commit keeps the gate strict in a full local checkout:
    every provider doc present at that point is treated as pre-existing, so a
    new one is still rejected. In a shallow CI checkout the root commit is
    absent and the merge-base is the merge commit itself, which would
    grandfather the violation; the CI base SHA avoids both.
    """
    if base:
        return base
    env_base = os.environ.get(BASE_SHA_ENV, "").strip()
    if env_base:
        return env_base
    head = _rev_parse(root, "HEAD")
    for candidate in ("origin/HEAD", "origin/main", "main"):
        result = subprocess.run(
            ["git", "merge-base", candidate, "HEAD"],
            cwd=root,
            capture_output=True,
        )
        if result.returncode == 0:
            merged = result.stdout.decode("utf-8", errors="ignore").strip()
            # On a merge commit (CI's pull_request checkout) the merge-base
            # with main is HEAD itself, which would grandfather every
            # addition. Fall through to the root commit instead.
            if merged and merged != head:
                return merged
    # No usable upstream: use the root commit so additions still stand out.
    result = subprocess.run(
        ["git", "rev-list", "--max-parents=0", "HEAD"],
        cwd=root,
        capture_output=True,
    )
    if result.returncode != 0:
        return None
    roots = result.stdout.decode("utf-8", errors="ignore").split()
    return roots[-1] if roots else None


def _rev_parse(root: Path, revision: str) -> str | None:
    result = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", revision],
        cwd=root,
        capture_output=True,
    )
    if result.returncode != 0:
        return None
    return result.stdout.decode("utf-8", errors="ignore").strip() or None


def _base_object_present(root: Path, revision: str) -> bool:
    result = subprocess.run(
        ["git", "cat-file", "-e", revision],
        cwd=root,
        capture_output=True,
    )
    return result.returncode == 0


def _committed_paths(root: Path, base: str | None = None) -> list[str]:
    revision = _resolve_base(root, base)
    if revision is None or not _has_head(root):
        return []
    result = subprocess.run(
        ["git", "ls-tree", "-r", "--name-only", "-z", revision],
        cwd=root,
        check=True,
        capture_output=True,
    )
    return [p for p in result.stdout.decode("utf-8", errors="ignore").split("\0") if p]


def _provider_key(relative: str) -> str | None:
    """Return the provider identity a path represents, or None if out of scope.

    Only a *new provider identity* is rejected. Guides and examples that already
    exist keep their key, so editing them is unaffected.

    Matching is by directory tree and suffix, not exact parent, so a guide
    cannot slip through by nesting (`docs/guides/vendors/<v>-mcp.md`),
    re-suffixing (`<v>-mcp-guide.md`), dropping the suffix
    (`docs/examples/<v>.toml`), or landing in the LLM provider directory
    (`docs/providers/<v>.md`, `docs/providers/<v>-mcp.md`).
    """
    path = Path(relative)
    parts = path.parts
    name = path.name
    stem = path.stem

    if relative in GENERIC_GUIDES or relative in GENERIC_EXAMPLES:
        return None
    if relative in GENERIC_PROVIDER_GUIDES:
        return None

    # MCP example config: any .toml under docs/examples/ is a provider example;
    # the only non-provider file there is the generic demo above.
    if parts[:2] == ("docs", "examples") and name.endswith(".toml"):
        provider = stem[: -len("-mcp")] if stem.endswith("-mcp") else stem
        return provider or None

    # MCP guides: any *-mcp*.md under docs/guides/ or docs/providers/, at any depth.
    if parts[:2] in (("docs", "guides"), ("docs", "providers")):
        for suffix in MCP_GUIDE_SUFFIXES:
            if name.endswith(suffix):
                provider = name[: -len(suffix)]
                return provider or None

    # LLM/custom-provider guides: docs/providers/<vendor>.md (any depth).
    # Grandfathered by identity in find_violations; docs-only additions are
    # rejected there (see _has_code_change).
    if parts[:2] == ("docs", "providers") and name.endswith(".md"):
        return stem or None

    return None


def find_violations(
    root: Path, staged_only: bool = False, base: str | None = None
) -> list[str]:
    """Provider docs added relative to the comparison point."""
    existing = tracked_provider_docs(root, base)

    if staged_only:
        added = _added_paths_staged(root)
    else:
        added = _added_paths_worktree(root)

    has_code = _has_code_change(root, staged_only=staged_only, base=base)

    violations: list[str] = []
    for relative in added:
        key = _provider_key(relative)
        if not key or key in existing:
            continue
        # A new docs/providers/ guide is only out of scope when docs-only.
        # Code-backed built-in provider docs ship with the code they document.
        if (
            relative.startswith(PROVIDER_GUIDE_DIR + "/")
            and not _is_mcp_path(relative)
            and has_code
        ):
            continue
        violations.append(relative)
    return sorted(violations)


def _is_mcp_path(relative: str) -> bool:
    name = Path(relative).name
    return name.endswith(MCP_GUIDE_SUFFIXES) or name.endswith(EXAMPLE_SUFFIX)


def _has_code_change(
    root: Path, staged_only: bool = False, base: str | None = None
) -> bool:
    """True when the change also touches code, not only docs.

    A new `docs/providers/<vendor>.md` guide that arrives with code is a
    built-in provider documenting itself; a docs-only one is the promotional
    guide the policy rejects (PR #840). MCP paths are never exempted by code:
    a code change cannot grandfather a new MCP guide.
    """
    if staged_only:
        result = subprocess.run(
            ["git", "diff", "--cached", "--name-only", "-z"],
            cwd=root,
            capture_output=True,
        )
        if result.returncode != 0:
            return False
        paths = [
            p for p in result.stdout.decode("utf-8", errors="ignore").split("\0") if p
        ]
        return any(_is_code_path(p) for p in paths)
    else:
        revision = _resolve_base(root, base)
        if revision is None:
            return False
        result = subprocess.run(
            ["git", "diff", "--name-only", "-z", revision],
            cwd=root,
            capture_output=True,
        )
        if result.returncode != 0:
            return False
        paths = [
            p
            for p in result.stdout.decode("utf-8", errors="ignore").split("\0")
            if p
        ]
        # `git diff <base>` omits untracked files; include them so an untracked
        # code file counts the same way untracked provider docs do.
        untracked = subprocess.run(
            ["git", "ls-files", "--others", "--exclude-standard", "-z"],
            cwd=root,
            capture_output=True,
        )
        if untracked.returncode == 0:
            paths += [
                p
                for p in untracked.stdout.decode("utf-8", errors="ignore").split("\0")
                if p
            ]
        return any(_is_code_path(p) for p in paths)


def _is_code_path(relative: str) -> bool:
    return not relative.startswith("docs/")


def _added_paths_staged(root: Path) -> list[str]:
    # `--no-renames` matters: with rename detection on, renaming `sem-mcp.md` to
    # `specstream-mcp.md` is reported as R, not A, so the destination would be
    # missed and a new provider identity would slip through.
    result = subprocess.run(
        [
            "git",
            "diff",
            "--cached",
            "--name-only",
            "--no-renames",
            "--diff-filter=A",
            "-z",
        ],
        cwd=root,
        check=True,
        capture_output=True,
    )
    return [p for p in result.stdout.decode("utf-8", errors="ignore").split("\0") if p]


def _added_paths_worktree(root: Path) -> list[str]:
    """Paths added in the working tree, compared against the base when it exists."""
    args = ["git", "diff", "--name-only", "--no-renames", "--diff-filter=A", "-z"]
    base = _resolve_base(root, None)
    if base is not None and _has_head(root):
        args.append(base)
    result = subprocess.run(args, cwd=root, check=True, capture_output=True)
    added = [p for p in result.stdout.decode("utf-8", errors="ignore").split("\0") if p]
    # `git diff HEAD` omits untracked files; include them so a new untracked
    # example cannot bypass the gate before it is staged.
    result = subprocess.run(
        ["git", "ls-files", "--others", "--exclude-standard", "-z"],
        cwd=root,
        check=True,
        capture_output=True,
    )
    untracked = [
        p for p in result.stdout.decode("utf-8", errors="ignore").split("\0") if p
    ]
    return added + untracked


def _is_git_repository(root: Path) -> bool:
    """True when `root` is inside a git checkout, including a linked worktree.

    `.git` is a directory in a normal clone but a file in a worktree, so the
    presence check must accept either.
    """
    if not (root / ".git").exists():
        return False
    result = subprocess.run(
        ["git", "rev-parse", "--git-dir"],
        cwd=root,
        capture_output=True,
    )
    return result.returncode == 0


def _has_head(root: Path) -> bool:
    result = subprocess.run(
        ["git", "rev-parse", "--verify", "--quiet", "HEAD"],
        cwd=root,
        capture_output=True,
    )
    return result.returncode == 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--root",
        type=Path,
        default=REPO_ROOT,
        help="Repository root (defaults to this checkout).",
    )
    parser.add_argument(
        "--staged",
        action="store_true",
        help="Check staged changes only instead of the working tree.",
    )
    parser.add_argument(
        "--base",
        default=None,
        help=(
            "Revision treated as pre-existing (default: merge-base with "
            "origin/HEAD, origin/main, or main)."
        ),
    )
    args = parser.parse_args(argv)

    if not _is_git_repository(args.root):
        print(
            f"check_mcp_provider_docs: {args.root} is not a git repository.\n"
            "This gate compares additions against tracked files.",
            file=sys.stderr,
        )
        return 1

    # Fail closed when the comparison base is missing (e.g. a shallow CI
    # checkout without the PR base SHA). Passing silently would let a new
    # provider guide merge; a traceback would be worse.
    if not args.staged:
        revision = _resolve_base(args.root, args.base)
        if revision is None or not _base_object_present(args.root, revision):
            print(
                "check_mcp_provider_docs: comparison base is unavailable "
                f"({revision or 'none'}); refusing to pass.\n"
                "Fetch the base revision (full history) or set "
                f"{BASE_SHA_ENV} to the pull request base SHA.",
                file=sys.stderr,
            )
            return 1

    violations = find_violations(args.root, staged_only=args.staged, base=args.base)
    if not violations:
        return 0

    listing = "\n".join(f"- {path}" for path in violations)
    print(
        "New third-party provider documentation is out of scope:\n"
        f"{listing}\n\n"
        f"{REMOVAL_HINT}",
        file=sys.stderr,
    )
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
