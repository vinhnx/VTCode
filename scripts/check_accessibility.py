#!/usr/bin/env python3
"""Fail when the documented accessibility contract drifts across surfaces.

Accessibility switches are a two-way contract: a config key must exist in the
generated field reference, and be described in the accessibility statement. These are cheap to
check deterministically and expensive to discover in review.

Scope is deliberately narrow. This is not an accessibility auditor; it guards
the specific invariants this project has already committed to:

- the shared `[ui]` accessibility switches stay documented in the generated
  config field reference and in `.github/ACCESSIBILITY.md`
- the new high-contrast switch is exposed in both the config example and the
  generated reference
- the statement's reporting path points at a template that requests the
  `accessibility` label and still contains the required sections

Usage: python3 scripts/check_accessibility.py [--root PATH]
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path


REPO_ROOT = Path(__file__).resolve().parent.parent

SWITCHES = (
    "ui.high_contrast_mode",
    "ui.minimum_contrast",
    "ui.screen_reader_mode",
    "ui.reduce_motion_mode",
    "ui.safe_colors_only",
    "ui.bold_is_bright",
)

REMEDIATION = (
    "Remediation:\n"
    "1. Regenerate docs/config/config_field_reference.md with\n"
    "   python3 scripts/generate_config_field_reference.py.\n"
    "2. Update .github/ACCESSIBILITY.md when user-facing behavior changes.\n"
    "3. Keep .github/ISSUE_TEMPLATE/accessibility_report.yml and its link in sync with the statement."
)

ACCESSIBILITY_TEMPLATE = ".github/ISSUE_TEMPLATE/accessibility_report.yml"
REPORTING_SECTIONS = (
    "## Reporting accessibility issues",
    "## How we respond",
    "## Contributor expectations",
    "## Known limitations",
    "## Maintenance",
)


def check_documented_switches(root: Path) -> list[str]:
    errors: list[str] = []
    reference = (root / "docs/config/config_field_reference.md").read_text(
        encoding="utf-8"
    )
    statement = (root / ".github/ACCESSIBILITY.md").read_text(encoding="utf-8")
    example = (root / "vtcode.toml.example").read_text(encoding="utf-8")
    for switch in SWITCHES:
        if f"`{switch}`" not in reference:
            errors.append(f"config field reference is missing {switch}")
        if switch not in statement:
            errors.append(f"accessibility statement is missing {switch}")
    if "high_contrast_mode" not in example:
        errors.append("vtcode.toml.example does not document high_contrast_mode")
    return errors


def check_reporting_contract(root: Path) -> list[str]:
    """Keep the statement's reporting path and its issue template in sync."""
    errors: list[str] = []
    statement_path = root / ".github/ACCESSIBILITY.md"
    if not statement_path.is_file():
        return ["accessibility statement is missing"]
    statement = statement_path.read_text(encoding="utf-8")
    if "template=accessibility_report.yml" not in statement:
        errors.append(
            "accessibility statement does not link to the accessibility issue template"
        )
    for section in REPORTING_SECTIONS:
        if section not in statement:
            errors.append(f"accessibility statement is missing section: {section}")
    template_path = root / ACCESSIBILITY_TEMPLATE
    if not template_path.is_file():
        errors.append(f"missing {ACCESSIBILITY_TEMPLATE}")
        return errors
    template = template_path.read_text(encoding="utf-8")
    if not re.search(r"^labels:.*\baccessibility\b", template, re.MULTILINE):
        errors.append(
            "accessibility issue template does not request the accessibility label"
        )
    if "disability" not in template or "optional" not in template:
        errors.append(
            "accessibility issue template must make media optional and avoid disability disclosure"
        )
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=REPO_ROOT, help="repository root")
    args = parser.parse_args()

    errors = (
        check_documented_switches(args.root)
        + check_reporting_contract(args.root)
    )
    if errors:
        print("Accessibility contract drift detected:", file=sys.stderr)
        for error in errors:
            print(f"  - {error}", file=sys.stderr)
        print(REMEDIATION, file=sys.stderr)
        return 1
    print("Accessibility contract is consistent.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
