#!/usr/bin/env python3
"""Warn or enforce against unwrap/expect usage in non-test Rust code."""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from dataclasses import dataclass
from fnmatch import fnmatch
from pathlib import Path


REPO_ROOT = Path(__file__).resolve().parent.parent
# Option/Result `expect` takes a message, so a bare `.expect()` is some other
# method. A call whose message starts on the next line still counts.
UNWRAP_EXPECT_RE = re.compile(r"\.(?:unwrap\s*\(|expect\s*\((?!\s*\)))")


@dataclass
class AllowRule:
    pattern: str
    line: int | None = None
    # Set when the rule suppresses a finding in either Zen scan;
    # check_zen_allowlist.py reports rules that never do.
    used: bool = False

    def describe(self) -> str:
        return self.pattern if self.line is None else f"{self.pattern}:{self.line}"


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Validate production Rust code does not use unwrap()/expect().",
    )
    parser.add_argument(
        "--mode",
        choices=("warn", "enforce"),
        default="warn",
        help="warn: report only; enforce: fail on findings.",
    )
    parser.add_argument(
        "--allowlist",
        type=Path,
        default=Path("scripts/zen_allowlist.txt"),
        help="Allowlist file with path or path:line patterns (default: scripts/zen_allowlist.txt).",
    )
    parser.add_argument(
        "--max-findings",
        type=int,
        default=200,
        help="Maximum number of findings to print (default: 200).",
    )
    return parser.parse_args()


def list_tracked_rust_files() -> list[Path]:
    proc = subprocess.run(
        ["git", "ls-files", "-z", "*.rs"],
        cwd=REPO_ROOT,
        check=True,
        capture_output=True,
    )
    raw = proc.stdout.decode("utf-8", errors="ignore")
    return [REPO_ROOT / Path(rel) for rel in raw.split("\0") if rel]


def is_test_path(path: Path) -> bool:
    rel = path.relative_to(REPO_ROOT).as_posix()
    # Vendored third-party trees and generated output are not governed here
    # (same exclusion policy as the tiered length gate); they would only
    # pollute the findings with upstream code by design.
    if rel.startswith("patches/"):
        return True
    if rel.endswith("/generated.rs") or rel.endswith(".generated.rs"):
        return True
    return (
        rel.startswith("fuzz/")
        or rel.startswith("target/")
        or rel.startswith("tests/")
        or "/tests/" in rel
        or "/benches/" in rel
        or "/examples/" in rel
        or rel.endswith("/tests.rs")
        or rel.endswith("tests.rs")
        or rel.endswith("_test.rs")
        or rel.endswith("_tests.rs")
        # cfg(test) module conventions (see the tiered length gate's tiers):
        # `mod tests_plugin;` loads `tests_plugin.rs`, `mod X_tests;` loads
        # the `X_tests/` directory, and `test_support.rs` files are
        # test-only helpers by name.
        or Path(rel).name.startswith("tests_")
        or "_tests/" in rel
        or Path(rel).name == "test_support.rs"
    )


def parse_allow_rules(path: Path) -> list[AllowRule]:
    if not path.is_absolute():
        path = REPO_ROOT / path
    if not path.exists():
        return []

    rules: list[AllowRule] = []
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue

        token = line.split("|", 1)[0].strip()
        if not token:
            continue

        if ":" in token:
            prefix, _, suffix = token.rpartition(":")
            if suffix.isdigit() and prefix:
                rules.append(AllowRule(pattern=prefix, line=int(suffix)))
                continue

        rules.append(AllowRule(pattern=token, line=None))

    return rules


def is_allowlisted(rel_path: str, line_no: int, rules: list[AllowRule]) -> bool:
    # The allowlist was authored against the pre-restructure short form
    # (e.g. "vtcode-core/src/..."); match both it and the current
    # "crates/codegen|common/..." form so entries do not go stale when the
    # workspace layout changes.
    candidates = {rel_path}
    if rel_path.startswith("crates/"):
        parts = rel_path.split("/", 2)
        if len(parts) > 2:
            candidates.add(parts[2])
    for rule in rules:
        for candidate in candidates:
            if not fnmatch(candidate, rule.pattern):
                continue
            if rule.line is None or rule.line == line_no:
                rule.used = True
                return True
    return False


def scan_file(path: Path, rules: list[AllowRule]) -> list[tuple[str, int, str]]:
    rel_path = path.relative_to(REPO_ROOT).as_posix()
    findings: list[tuple[str, int, str]] = []

    pending_cfg_test = False

    in_test_fn = False
    test_fn_depth = 0
    pending_test_fn = False

    lines = path.read_text(encoding="utf-8", errors="ignore").splitlines()
    for idx, raw_line in enumerate(lines, start=1):
        line = raw_line

        if re.search(r"#\s*\[\s*cfg\s*\((?!not\s*\()[^]]*test", line):
            pending_cfg_test = True

        if pending_cfg_test:
            if re.search(r"\bmod\s+\w+\s*\{", line):
                break
            # A test-gated fn, or a test-gated impl block of test helpers.
            if re.search(r"\bfn\s+\w+\s*\([^)]*\)\s*\{|^\s*impl\b.*\{", line):
                in_test_fn = True
                test_fn_depth = line.count("{") - line.count("}")
                pending_cfg_test = False
                continue
            if not re.search(r"#\s*\[", line):
                # cfg(test) on a non-mod/non-fn item (const, struct, ...);
                # its initializer may still contain unwraps, so just stop
                # treating the following lines as test-gated.
                pending_cfg_test = False

        if re.search(r"\bmod\s+\w*tests\w*\s*\{", line):
            break

        if re.search(r"#\s*\[\s*(?:[a-zA-Z_]\w*(?:::[a-zA-Z_]\w*)*::)?test\s*\]", line):
            pending_test_fn = True

        if pending_test_fn and re.search(r"\bfn\s+\w+\s*\([^)]*\)\s*\{", line):
            in_test_fn = True
            test_fn_depth = line.count("{") - line.count("}")
            pending_test_fn = False
            continue

        if in_test_fn:
            test_fn_depth += line.count("{") - line.count("}")
            if test_fn_depth <= 0:
                in_test_fn = False
            continue

        code_only = line.split("//", 1)[0]
        if not UNWRAP_EXPECT_RE.search(code_only):
            continue

        if is_allowlisted(rel_path, idx, rules):
            continue

        findings.append((rel_path, idx, raw_line.strip()))

    return findings


def main() -> int:
    args = parse_args()
    allow_rules = parse_allow_rules(args.allowlist)

    findings: list[tuple[str, int, str]] = []
    files = list_tracked_rust_files()

    scanned = 0
    skipped_missing = 0
    for path in files:
        if is_test_path(path):
            continue
        try:
            findings.extend(scan_file(path, allow_rules))
        except OSError:
            # File removed since the ls-files snapshot; ignore.
            skipped_missing += 1
            continue
        scanned += 1

    print(
        f"unwrap/expect scan summary: scanned_files={scanned}, findings={len(findings)}, "
        f"skipped_missing={skipped_missing}, mode={args.mode}"
    )

    if findings:
        print("\nFindings (path:line | source):")
        for rel_path, line_no, source in findings[: args.max_findings]:
            print(f"- {rel_path}:{line_no} | {source}")

        if len(findings) > args.max_findings:
            remaining = len(findings) - args.max_findings
            print(f"- ... {remaining} additional finding(s) not shown")

    if args.mode == "enforce" and findings:
        print(
            "\nunwrap/expect enforcement failed.\n\n"
            "Remediation:\n"
            "1. Replace unwrap()/expect() with anyhow::Result + with_context() in production code.\n"
            "2. If an exception is intentional, add a scoped entry to scripts/zen_allowlist.txt with rationale.\n"
            "3. Re-run: python3 scripts/check_no_unwrap_expect_prod.py --mode enforce --allowlist scripts/zen_allowlist.txt",
            file=sys.stderr,
        )
        return 1

    if args.mode == "warn" and findings:
        print(
            "\nWarning mode: findings reported but not blocking. "
            "Promote to --mode enforce after cleanup/allowlisting."
        )

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
