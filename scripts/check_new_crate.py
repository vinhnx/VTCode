#!/usr/bin/env python3
"""Enforce the workspace new-crate contract (replaces the prose checklist).

Every rule here was previously stated only in
`.agents/skills/adding-workspace-crate/SKILL.md`; two of those claims were
stale (publish order is derived from the dependency graph by
`scripts/publish_order.py`, and the release scripts loop over crates), so the
contract now lives in code and the skill only repeats the judgement calls.

Errors (exit 1 in enforce mode):
- crate manifest exists and parses, `package.name` matches;
- `version`/`edition`/`license`/`rust-version` are the workspace values
  (`workspace = true` or exactly the `[workspace.package]` value);
- non-empty `description`;
- publishable crates carry `readme`, 1-5 `keywords`, non-empty `categories`,
  a README.md, and appear in `PUBLISH_CRATES` in
  `scripts/publish_extracted_crates.sh` (the set is declared there, the
  order is derived from the graph -- never hand-place a crate);
- the crate is a workspace member and (except the GPUI binary and xtask,
  which nothing depends on by path) a `[workspace.dependencies]` entry;
- every path dependency on another workspace crate carries `version`
  unless it goes through `workspace = true`;
- `AGENTS.md` guidance exists (crate root, or `src/AGENTS.md` for the
  root binary crate) and the crate has `src/lib.rs` or `src/main.rs`.

Warnings (never fail the gate): missing `authors`/`repository`/
`documentation`, and absence from the crate table in
`docs/architecture.md` (the generated docs map indexes doc files only,
never crate names, so it cannot carry this signal).

Usage:
  python3 scripts/check_new_crate.py --all [--mode enforce|warn]
  python3 scripts/check_new_crate.py --crate <name> [--mode enforce|warn]
"""

from __future__ import annotations

import argparse
import re
import sys
import tomllib
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
PUBLISH_SCRIPT = "scripts/publish_extracted_crates.sh"
CRATE_TABLE_DOC = "docs/architecture.md"
# Nothing may path-depend on the desktop binary or the internal xtask tool,
# so they are the only members without a [workspace.dependencies] entry.
NO_WORKSPACE_DEP = ("vtcode-desktop", "xtask")

ERROR = "error"
WARN = "warn"


def load_toml(path: Path) -> dict:
    with path.open("rb") as handle:
        return tomllib.load(handle)


def member_paths(root: Path, manifest: dict) -> list[str]:
    """Workspace member paths with globs expanded (`.` is the root crate)."""
    members = manifest.get("workspace", {}).get("members", [])
    paths: list[str] = []
    for member in members:
        if any(char in member for char in "*?["):
            paths.extend(
                str(hit.relative_to(root))
                for hit in sorted(root.glob(member))
                if hit.is_dir()
            )
        else:
            paths.append(member)
    return paths


def publish_crates(root: Path) -> set[str]:
    script = root / PUBLISH_SCRIPT
    if not script.is_file():
        return set()
    match = re.search(r"PUBLISH_CRATES=\((.*?)\)", script.read_text(encoding="utf-8"), re.S)
    if match is None:
        return set()
    uncommented = "\n".join(line.split("#", 1)[0] for line in match.group(1).splitlines())
    return set(re.findall(r"[A-Za-z0-9][A-Za-z0-9_-]*", uncommented))


def member_map(root: Path, manifest: dict) -> dict[str, str]:
    """Map package name -> workspace-relative member path (`.` is the root)."""
    mapping: dict[str, str] = {}
    for member in member_paths(root, manifest):
        member_manifest = root / member / "Cargo.toml"
        if member_manifest.is_file():
            try:
                name = load_toml(member_manifest).get("package", {}).get("name")
            except tomllib.TOMLDecodeError:
                continue
            if name:
                mapping[name] = member
    return mapping


def find_crate_dir(root: Path, name: str) -> Path | None:
    for candidate in (
        root / name,
        root / "crates" / name,
        root / "crates" / "codegen" / name,
        root / "crates" / "common" / name,
    ):
        if (candidate / "Cargo.toml").is_file():
            return candidate
    return None


def _is_workspace_value(value: object, expected: object) -> bool:
    return value == {"workspace": True} or value == expected


def check_crate(
    root: Path,
    name: str,
    manifest: dict,
    workspace_dep_names: set[str],
    published: set[str],
    crate_table_text: str,
) -> list[tuple[str, str, str]]:
    """Return (severity, crate, message) findings for one crate name."""
    findings: list[tuple[str, str, str]] = []

    def error(message: str) -> None:
        findings.append((ERROR, name, message))

    def warn(message: str) -> None:
        findings.append((WARN, name, message))

    members = member_paths(root, manifest)
    member_names = member_map(root, manifest)
    member_rel = member_names.get(name)
    crate_dir = (root if member_rel == "." else root / member_rel) if member_rel else find_crate_dir(root, name)
    if crate_dir is None:
        error(f"no Cargo.toml found for crate '{name}' (looked at the root and crates/*)")
        return findings
    rel_dir = "." if crate_dir == root else str(crate_dir.relative_to(root))
    if rel_dir not in members:
        error(f"'{rel_dir}' is not listed in [workspace] members in the root Cargo.toml")

    try:
        crate_manifest = load_toml(crate_dir / "Cargo.toml")
    except tomllib.TOMLDecodeError as exc:
        error(f"Cargo.toml does not parse: {exc}")
        return findings
    package = crate_manifest.get("package", {})
    if package.get("name") != name:
        error(f"package.name is {package.get('name')!r}, expected '{name}'")

    ws_package = manifest.get("workspace", {}).get("package", {})
    publishable = package.get("publish") is not False
    for field in ("version", "edition", "rust-version"):
        if not _is_workspace_value(package.get(field), ws_package.get(field)):
            error(
                f"package.{field} is {package.get(field)!r}; use `workspace = true` "
                f"or the [workspace.package] value {ws_package.get(field)!r}"
            )
    # Packaging-facing fields bind publishable crates only: internal crates
    # (publish = false, e.g. xtask) are never packaged, so license,
    # description, and path-dependency versions do not apply to them.
    if publishable:
        if not _is_workspace_value(package.get("license"), ws_package.get("license")):
            error(
                f"package.license is {package.get('license')!r}; use `workspace = true` "
                f"or the [workspace.package] value {ws_package.get('license')!r}"
            )
        if not str(package.get("description", "")).strip():
            error("package.description is missing or empty")
        if package.get("readme") != "README.md":
            error("publishable crate must set readme = \"README.md\"")
        keywords = package.get("keywords")
        if not isinstance(keywords, list) or not 1 <= len(keywords) <= 5:
            found = len(keywords) if isinstance(keywords, list) else "a non-list value"
            error(f"publishable crate needs 1-5 keywords, found {found}")
        if not package.get("categories"):
            error("publishable crate needs non-empty package.categories")
        readme = crate_dir / "README.md"
        if not readme.is_file() or not readme.read_text(encoding="utf-8", errors="replace").strip():
            error("publishable crate needs a non-empty README.md")
        if name not in published:
            error(
                f"not in PUBLISH_CRATES in {PUBLISH_SCRIPT} "
                "(add the name to the set; publish order is derived from the graph)"
            )
    # `homepage` is deliberately not warned on: the old skill template
    # required it, but no crate in the tree sets it, so the tree wins.
    for field in ("authors", "repository", "documentation"):
        if publishable and not package.get(field):
            warn(f"package.{field} is missing")

    if name not in workspace_dep_names and name not in NO_WORKSPACE_DEP:
        error(f"missing [workspace.dependencies] entry in the root Cargo.toml")
    own_ws_dep = manifest.get("workspace", {}).get("dependencies", {}).get(name)
    if publishable and isinstance(own_ws_dep, dict) and own_ws_dep.get("path") and "version" not in own_ws_dep:
        error("[workspace.dependencies] entry for this crate is a path dependency without `version`")

    for section in ("dependencies", "dev-dependencies", "build-dependencies") if publishable else ():
        for dep_name, dep_value in crate_manifest.get(section, {}).items():
            target_name = dep_value.get("package", dep_name) if isinstance(dep_value, dict) else dep_name
            if target_name in member_names and isinstance(dep_value, dict) and dep_value.get("path"):
                if dep_value.get("workspace") is not True and "version" not in dep_value:
                    error(
                        f"{section}.{dep_name} is a workspace path dependency without "
                        "`version` (crates.io packaging needs it)"
                    )

    agents = crate_dir / "AGENTS.md"
    if crate_dir == root:
        agents = crate_dir / "src" / "AGENTS.md"
    if not agents.is_file():
        error(f"missing {agents.relative_to(root)} per-crate guidance file")
    else:
        # Line budget itself is enforced by check_docs_links.py (600-char
        # lines plus the shared byte budget); only a hard stop lives here.
        line_count = len(agents.read_text(encoding="utf-8", errors="replace").splitlines())
        if line_count > 60:
            error(f"{agents.relative_to(root)} has {line_count} lines (budget is ~30, hard stop 60)")

    if not (crate_dir / "src" / "lib.rs").is_file() and not (crate_dir / "src" / "main.rs").is_file():
        error("crate has neither src/lib.rs nor src/main.rs")

    if crate_table_text and not re.search(r"(?<![\w-])" + re.escape(name) + r"(?![\w-])", crate_table_text):
        warn(f"absent from {CRATE_TABLE_DOC} crate table; add a row")
    return findings


def workspace_context(root: Path) -> tuple[dict, set[str], set[str], str]:
    manifest = load_toml(root / "Cargo.toml")
    workspace_dep_names = set(manifest.get("workspace", {}).get("dependencies", {}))
    crate_table = root / CRATE_TABLE_DOC
    crate_table_text = crate_table.read_text(encoding="utf-8", errors="replace") if crate_table.is_file() else ""
    return manifest, workspace_dep_names, publish_crates(root), crate_table_text


def all_crate_names(root: Path, manifest: dict) -> list[str]:
    return list(member_map(root, manifest))


def main(argv: list[str] | None = None, root: Path = REPO_ROOT) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--crate", action="append", default=[], help="crate name to check (repeatable)")
    parser.add_argument("--all", action="store_true", help="check every workspace member")
    parser.add_argument("--mode", choices=("enforce", "warn"), default="enforce")
    parser.add_argument("--root", type=Path, default=root, help="workspace root (default: repo root)")
    args = parser.parse_args(argv)
    root = args.root

    manifest, workspace_dep_names, published, crate_table_text = workspace_context(root)
    names = args.crate or (all_crate_names(root, manifest) if args.all else [])
    if not names:
        parser.error("pass --crate <name> or --all")

    findings: list[tuple[str, str, str]] = []
    for name in names:
        findings.extend(check_crate(root, name, manifest, workspace_dep_names, published, crate_table_text))

    for severity, crate, message in findings:
        print(f"{severity.upper()} {crate}: {message}")
    errors = [finding for finding in findings if finding[0] == ERROR]
    if errors and args.mode == "enforce":
        print(
            f"\n{len(errors)} new-crate contract violation(s). Fix each finding above, "
            "then re-run: python3 scripts/check_new_crate.py --all",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

