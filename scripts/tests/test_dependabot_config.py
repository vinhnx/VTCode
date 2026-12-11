#!/usr/bin/env python3
"""Dependabot grouping/coverage contracts, using only the standard library.

Pins the strategy in docs/development/ci-cd.md so it cannot silently drift:

- cargo and bun version updates are disabled (`open-pull-requests-limit: 0`,
  the documented switch that leaves security updates running) because every
  cargo bump needs a cargo-vet exemption regeneration Dependabot cannot do;
- cargo security updates below major are grouped (minor/patch together,
  majors individual);
- github-actions version updates stay enabled and grouped into one monthly
  PR, with no catch-all group swallowing a major bump;
- every tracked package.json directory remains covered by the bun entry
  (apps/webmcp and the computer-use browser package were previously
  uncovered because the entry pointed at "/" with the npm ecosystem), so
  re-enabling bun is a limit flip, not a coverage rediscovery;
- cooldowns: at least 7 days by default, majors soak at least as long.

The parser is deliberately tiny: it reads only the indentation shape this
file uses (verified by the syntax check below), not general YAML. Real YAML
validity is additionally enforced by zizmor in verify-lockfile.yml.
"""

import re
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CONFIG = ROOT / ".github/dependabot.yml"

IDENTIFIER = re.compile(r"^[A-Za-z][A-Za-z0-9_|-]*[A-Za-z]$")


def _scalar(value):
    return value.strip().strip('"').strip("'")


def _flow_list(value):
    """Parse a YAML flow list (`["a", "b"]`) or a single inline scalar."""
    value = value.strip()
    if value.startswith("[") and value.endswith("]"):
        return [_scalar(item) for item in value[1:-1].split(",") if item.strip()]
    return [_scalar(value)] if value else []


def parse_updates(text):
    """Extract per-ecosystem directories, cooldown days, and groups."""
    updates = []
    current = None
    group = None
    list_key = None
    in_cooldown = False
    for raw in text.splitlines():
        line = raw.rstrip()
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        indent = len(line) - len(line.lstrip(" "))
        # List item under a block list (`- "..."` / `- minor`).
        if stripped.startswith("- ") and not stripped.startswith("- package-"):
            value = _scalar(stripped[2:])
            if group is not None and indent >= 10 and list_key in group:
                group[list_key].append(value)
            elif list_key == "directories" and current is not None:
                current["directories"].append(value)
            continue
        if indent == 2 and stripped.startswith("- package-ecosystem:"):
            current = {
                "ecosystem": _scalar(stripped.split(":", 1)[1]),
                "directories": [],
                "cooldown": {},
                "groups": {},
                "group_order": [],
                "open_pull_requests_limit": None,
            }
            updates.append(current)
            group = None
            list_key = None
            in_cooldown = False
            continue
        if current is None:
            continue
        if indent == 4 and not stripped.startswith("-"):
            key = stripped.split(":", 1)[0]
            in_cooldown = key == "cooldown"
            group = None
            if key == "directory":
                current["directories"] = [_scalar(stripped.split(":", 1)[1])]
                list_key = None
            elif key == "directories":
                inline = stripped.split(":", 1)[1].strip()
                if inline:
                    current["directories"] = _flow_list(inline)
                    list_key = None
                else:
                    list_key = "directories"
            elif key == "groups":
                list_key = None
            elif key == "open-pull-requests-limit":
                current["open_pull_requests_limit"] = int(
                    stripped.split(":", 1)[1].strip()
                )
                list_key = None
            else:
                list_key = None
            continue
        if in_cooldown and indent == 6:
            key, _, value = stripped.partition(":")
            current["cooldown"][key.strip()] = int(value.strip())
            continue
        if indent == 6 and stripped.endswith(":") and not stripped.startswith("-"):
            # Group name under `groups:`.
            name = stripped[:-1].strip()
            group = {"patterns": [], "update-types": [], "applies-to": None}
            current["groups"][name] = group
            current["group_order"].append(name)
            list_key = None
            continue
        if group is not None and indent == 8:
            key, _, value = stripped.partition(":")
            key = key.strip()
            if key in ("patterns", "update-types"):
                list_key = key
                if value.strip():
                    group[key].extend(_flow_list(value))
            elif key == "applies-to":
                group[key] = _scalar(value)
                list_key = None
            else:
                list_key = None
    return updates


def by_ecosystem(updates, name):
    for update in updates:
        if update["ecosystem"] == name:
            return update
    raise AssertionError(f"no dependabot entry for ecosystem {name!r}")


def tracked_package_json_dirs():
    out = subprocess.run(
        ["git", "ls-files", "*/package.json", "package.json"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    dirs = set()
    for line in out.splitlines():
        path = line.strip()
        if path:
            dirs.add("/" + str(Path(path).parent).replace("\\", "/"))
    # Path("package.json").parent is "." -> ROOT dir "/" already via the join.
    return {"/" if d == "/." else d for d in dirs}


class DependabotConfigTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = CONFIG.read_text()
        cls.updates = parse_updates(cls.text)

    def test_syntax_shape(self):
        # The mini-parser must have seen the whole intended structure;
        # a silent parse miss fails here instead of weakening other tests.
        self.assertTrue(CONFIG.read_text().startswith("version: 2"))
        ecosystems = [u["ecosystem"] for u in self.updates]
        self.assertEqual(sorted(ecosystems), ["bun", "cargo", "github-actions"])

    def test_every_package_json_dir_is_covered_by_bun(self):
        bun = by_ecosystem(self.updates, "bun")
        self.assertEqual(
            set(bun["directories"]),
            tracked_package_json_dirs(),
            "bun entry must cover every tracked package.json directory",
        )

    def test_catch_all_groups_never_swallow_majors(self):
        for ecosystem in ("cargo", "bun", "github-actions"):
            entry = by_ecosystem(self.updates, ecosystem)
            for name, group in entry["groups"].items():
                if "*" in group["patterns"]:
                    self.assertEqual(
                        group["update-types"],
                        ["minor", "patch"],
                        f"{ecosystem} group {name!r} must exclude majors so "
                        "major bumps arrive as individual PRs",
                    )

    def test_cargo_security_grouped_below_major_without_version_group(self):
        cargo = by_ecosystem(self.updates, "cargo")
        version_groups = [
            g
            for g in cargo["groups"].values()
            if g["applies-to"] == "version-updates" and "*" in g["patterns"]
        ]
        security_groups = [
            g
            for g in cargo["groups"].values()
            if g["applies-to"] == "security-updates" and "*" in g["patterns"]
        ]
        # Version updates are disabled (limit 0 below); a leftover catch-all
        # version group would silently revive them if the limit is flipped.
        self.assertEqual(len(version_groups), 0)
        self.assertEqual(len(security_groups), 1)
        self.assertEqual(security_groups[0]["update-types"], ["minor", "patch"])

    def test_github_actions_version_updates_grouped(self):
        actions = by_ecosystem(self.updates, "github-actions")
        grouped = [
            g
            for g in actions["groups"].values()
            if g["applies-to"] == "version-updates" and "*" in g["patterns"]
        ]
        self.assertEqual(len(grouped), 1)

    def test_version_updates_disabled_for_cargo_and_bun_only(self):
        # open-pull-requests-limit: 0 is the documented switch that disables
        # version updates while security updates continue (cargo). bun has
        # no Dependabot security updates, so its entry goes fully inert;
        # github-actions keeps monthly grouped version updates.
        for ecosystem in ("cargo", "bun"):
            entry = by_ecosystem(self.updates, ecosystem)
            self.assertEqual(
                entry["open_pull_requests_limit"],
                0,
                f"{ecosystem} version updates must stay disabled (limit 0); "
                "re-enable deliberately with a vet-regen plan, not a flip",
            )
        actions = by_ecosystem(self.updates, "github-actions")
        self.assertIsNotNone(actions["open_pull_requests_limit"])
        self.assertGreater(actions["open_pull_requests_limit"], 0)

    def test_cooldown_floors(self):
        for update in self.updates:
            cooldown = update["cooldown"]
            self.assertGreaterEqual(
                cooldown.get("default-days", 0),
                7,
                f"{update['ecosystem']} default cooldown regressed below 7 days",
            )
            major = cooldown.get("semver-major-days")
            if update["ecosystem"] in ("cargo", "bun"):
                # Both ecosystems support semver tiers (github-actions does
                # not); deleting the tier must fail, not pass vacuously.
                self.assertIsNotNone(
                    major,
                    f"{update['ecosystem']} must define semver-major-days",
                )
                self.assertGreaterEqual(
                    major,
                    30,
                    f"{update['ecosystem']} major cooldown regressed below 30 days",
                )
            elif major is not None:
                self.assertGreaterEqual(major, cooldown["default-days"])

    def test_group_identifiers_valid(self):
        for update in self.updates:
            for name in update["groups"]:
                self.assertRegex(name, IDENTIFIER)


if __name__ == "__main__":
    unittest.main()
