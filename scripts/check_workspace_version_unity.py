#!/usr/bin/env python3
"""Keep every published vtcode crate on one workspace version.

The semver trick (https://github.com/dtolnay/semver-trick) removes a public item
in a breaking release and restores source compatibility in a later patch release
that re-exports the type from the breaking version. That only works while both
releases ship together: if the compatibility patch is published later, a
downstream crate that added the new version behind a feature flag implements the
trait twice on what is now the same type, and the ecosystem breaks
(https://sgued.fr/blog/semver-trick-wait/).

VT Code publishes its internal crates in one lockstep release driven by
`scripts/publish_extracted_crates.sh`. This gate encodes the three footprints that
would break that invariant:

1. a workspace crate declares a dependency on a sibling at a version other than
   the workspace version (the re-export/two-version footprint);
2. Cargo.lock resolves two different versions of the same `vtcode-*` crate (the
   ecosystem split that makes type identity ambiguous);
3. a member package hardcodes a version that no longer matches the workspace
   version (the drift a manual bump leaves behind).

Third-party crates may legitimately have multiple locked versions, and path-only
dependencies (dev tools such as `xtask`) intentionally carry no version. This is
the CI-enforced anti-split check; `cargo xtask check-versions` remains the
bump-time sanity check for explicit path-dep pins in member manifests.

Usage:
    python3 scripts/check_workspace_version_unity.py            # check checkout
    python3 scripts/check_workspace_version_unity.py --root DIR
"""

from __future__ import annotations

import argparse
import glob
import sys
import tomllib
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEP_TABLE_KEYS = {"dependencies", "dev-dependencies", "build-dependencies"}


def workspace_version(manifest: dict) -> str:
    """Return the version shared by the workspace and its root package."""
    version = manifest.get("workspace", {}).get("package", {}).get("version")
    if version is None:
        version = manifest.get("package", {}).get("version")
    if not isinstance(version, str) or not version:
        raise ValueError("Cargo.toml has no workspace/package version")
    return version


def inherits_workspace(value: object) -> bool:
    """True for a Cargo field inherited from `[workspace.dependencies]`."""
    return isinstance(value, dict) and value.get("workspace") is True


def dependency_tables(node: dict):
    """Yield every dependency table, including target-specific ones."""
    for key, value in node.items():
        if key in DEP_TABLE_KEYS and isinstance(value, dict):
            yield value
        if isinstance(value, dict):
            yield from dependency_tables(value)


def sibling_version_findings(manifest: dict, version: str, label: str) -> list[str]:
    """Flag vtcode dependencies declared at a version other than `version`."""
    findings: list[str] = []
    for table in dependency_tables(manifest):
        for name, spec in table.items():
            if not name.startswith("vtcode"):
                continue
            if isinstance(spec, str):
                required = spec
            elif isinstance(spec, dict):
                required = spec.get("version")
            else:
                continue
            if required is None or inherits_workspace(required):
                continue
            if required != version:
                findings.append(
                    f"{label}: dependency on '{name}' requires version "
                    f"'{required}', expected the workspace version '{version}'"
                )
    return findings


def member_version_findings(manifest: dict, version: str, label: str) -> list[str]:
    """Flag a member package pinned to a version other than the workspace one.

    Most members inherit with `version.workspace = true`; dev tools such as
    `xtask` hardcode the version and can drift during a manual bump.
    """
    package = manifest.get("package", {})
    if not isinstance(package, dict) or "version" not in package:
        return []
    declared = package["version"]
    if inherits_workspace(declared):
        return []
    if isinstance(declared, dict):
        return [
            f"{label}: [package].version must inherit the workspace version, "
            f"found {declared!r}"
        ]
    if declared != version:
        return [
            f"{label}: [package].version is '{declared}', expected the "
            f"workspace version '{version}'"
        ]
    return []


def locked_version_findings(lock: dict) -> list[str]:
    """Flag a vtcode crate resolved at more than one version."""
    versions: dict[str, set[str]] = defaultdict(set)
    for package in lock.get("package", []):
        name = package.get("name", "")
        if name.startswith("vtcode") and isinstance(package.get("version"), str):
            versions[name].add(package["version"])
    return [
        f"Cargo.lock: '{name}' resolves to multiple versions "
        f"({', '.join(sorted(found))}); a lockstep workspace must have one"
        for name, found in sorted(versions.items())
        if len(found) > 1
    ]


def check(root: Path) -> list[str]:
    """Return human-readable findings; an empty list means versions are unified."""
    try:
        manifest = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
        version = workspace_version(manifest)
        lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
    except (OSError, KeyError, TypeError, ValueError, tomllib.TOMLDecodeError) as exc:
        return [f"cannot read Cargo.toml / Cargo.lock version inputs: {exc}"]

    findings = sibling_version_findings(manifest, version, "Cargo.toml")

    for pattern in manifest.get("workspace", {}).get("members", []):
        for member in sorted(glob.glob(str(root / pattern))):
            member_manifest = Path(member) / "Cargo.toml"
            if not member_manifest.is_file():
                continue
            try:
                data = tomllib.loads(member_manifest.read_text(encoding="utf-8"))
            except (OSError, tomllib.TOMLDecodeError) as exc:
                findings.append(f"{member_manifest}: cannot parse manifest: {exc}")
                continue
            label = str(member_manifest.relative_to(root))
            findings.extend(sibling_version_findings(data, version, label))
            findings.extend(member_version_findings(data, version, label))

    findings.extend(locked_version_findings(lock))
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
            "ERROR: publish every vtcode crate in one lockstep release at the "
            "workspace version; do not combine versions via re-exports.",
            file=sys.stderr,
        )
        return 1
    print("All vtcode crates share one workspace version.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
