#!/usr/bin/env python3
"""Lint repo-local agent skills under .agents/skills for drift.

Catches the failure modes found in the 2026-11-05 audit:
- a skill directory without SKILL.md (or with a mismatched/missing name or description);
- relative markdown links and backticked `scripts/...` paths that no longer resolve;
- `cmd-<name>` skills whose slash command VT Code no longer registers;
- repo copies that shadow an embedded system skill shipped in vtcode-skills;
- `cargo test` in a SKILL.md (the repo runner is nextest; only `cargo test --doc` is allowed).

Usage: python3 .agents/skills/vtcode-dev-helper/scripts/lint_skills.py [repo_root]
Exit status 1 when any problem is found.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

COMMAND_SPECS = Path("crates/codegen/vtcode-skills/src/command_skills.rs")
EMBEDDED_SKILLS = Path("crates/codegen/vtcode-skills/src/skills/assets/samples")
LINK = re.compile(r"\]\(([^)\s#]+)(?:#[^)]*)?\)")
SCRIPT_PATH = re.compile(r"`(?:\./)?(scripts/[\w./*-]+)")
FENCE = re.compile(r"^\s*(```|~~~)")
CARGO_TEST = re.compile(r"\bcargo test\b(?!\s+(?:--workspace\s+)?(?:--locked\s+)?--doc)")


def frontmatter(text: str) -> dict[str, str]:
    if not text.startswith("---\n"):
        return {}
    end = text.find("\n---", 4)
    fields: dict[str, str] = {}
    for line in text[4:end].splitlines():
        key, sep, value = line.partition(":")
        if sep and not line.startswith((" ", "\t")):
            fields[key.strip()] = value.strip().strip("\"'")
    return fields


def prose_lines(text: str):
    """Yield (line_no, line) outside fenced code blocks."""
    in_fence = False
    for number, line in enumerate(text.splitlines(), 1):
        if FENCE.match(line):
            in_fence = not in_fence
            continue
        if not in_fence:
            yield number, line


def registered_slash_names(root: Path) -> set[str]:
    source = (root / COMMAND_SPECS).read_text(encoding="utf-8")
    specs = source.split("#[cfg(test)]", 1)[0]
    names = set(re.findall(r'(?:built_in_command_spec|traditional_command_spec)!\(\s*"([\w-]+)"', specs))
    names |= set(re.findall(r'slash_name:\s*"([\w-]+)"', specs))
    return names


def lint(root: Path) -> list[str]:
    skills_dir = root / ".agents/skills"
    problems: list[str] = []
    registered = registered_slash_names(root)
    embedded = {path.name for path in (root / EMBEDDED_SKILLS).iterdir() if path.is_dir()}

    for skill in sorted(path for path in skills_dir.iterdir() if path.is_dir()):
        rel = skill.relative_to(root)
        manifest = skill / "SKILL.md"
        if not manifest.is_file():
            problems.append(f"{rel}: no SKILL.md (empty or abandoned skill directory)")
            continue
        text = manifest.read_text(encoding="utf-8")
        fields = frontmatter(text)
        if fields.get("name") != skill.name:
            problems.append(f"{rel}/SKILL.md: frontmatter name {fields.get('name')!r} != directory {skill.name!r}")
        if not fields.get("description"):
            problems.append(f"{rel}/SKILL.md: missing description")
        if skill.name.startswith("cmd-") and skill.name[4:] not in registered:
            problems.append(f"{rel}: /{skill.name[4:]} is not a registered VT Code command (removed?)")
        if skill.name in embedded:
            problems.append(f"{rel}: shadows the embedded system skill {EMBEDDED_SKILLS / skill.name}")

        for doc in [manifest, *sorted((skill / "references").glob("*.md"))]:
            doc_rel = doc.relative_to(root)
            doc_text = doc.read_text(encoding="utf-8")
            for number, line in prose_lines(doc_text):
                for target in LINK.findall(line):
                    if "://" in target or target.startswith("mailto:"):
                        continue
                    if not (doc.parent / target).exists():
                        problems.append(f"{doc_rel}:{number}: broken link {target}")
                for target in SCRIPT_PATH.findall(line):
                    if "*" in target:
                        continue  # a glob names a family of scripts, not one path
                    if not (root / target.rstrip(".,;:")).exists():
                        problems.append(f"{doc_rel}:{number}: missing path {target}")
                if doc == manifest and CARGO_TEST.search(line) and "nextest" not in line:
                    problems.append(f"{doc_rel}:{number}: uses `cargo test`; use `cargo nextest run`")
    return problems


def main(argv: list[str]) -> int:
    root = Path(argv[1]).resolve() if len(argv) > 1 else Path.cwd()
    problems = lint(root)
    for problem in problems:
        print(problem, file=sys.stderr)
    print(f"skill lint: {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
