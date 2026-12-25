---
name: agentic-testing
description: Risk-first testing nudge for agentic coding. Use when writing or reviewing tests to avoid panic-only and identical-fixture traps.
---

# SKILL.md - agentic-testing

Small behavior nudge (Dan Luu `agentic-testing`). Prefer this over naming a technique (`Use TDD`, `Use QuickCheck`) or
loading large tutorial skills.

## When to Use

- Writing new tests, reviewing agent-written tests, or triaging a bug-prone area.
- Property-based / fuzz tests that only hit rejection paths or check `no-panic`.

## Instructions

1. Before implementing, list risky areas + likely mistakes + alternative interpretations. For each, design a check
   where results differ — prefer asymmetric / boundary examples on both sides (e.g. `[a,b]` vs `[b,a]`, not `[a,a]` vs
   `[a,a]`).
2. After implementing, re-derive high-risk results in a fresh context without reusing production helpers. Compare independently.
3. When randomizing, use structured inputs that reach interesting paths (`prop_oneof`, `prop_compose`, `Just`).
   Minimize `no-panic` / `no-crash` only tests.
4. Every test needs an oracle: `assert*`, `prop_assert*`, or `insta::*`. A test with no oracle is a smell.
5. Do not do red-green TDD loops that encode current output as expected. White-box the code, then target what looks
   trivially correct vs. hard.
6. For env/subprocess forwarding, clear the forwarded variable in the test process first and use asymmetric values for
   the resolution input versus any command override; then assert the final value, not just key presence. Otherwise the
   child inherits the expected value and the test passes with forwarding removed. In this repo, mutate env only
   through `vtcode_commons::env_lock::EnvGuard` with `#[serial_test::serial]`.
7. For layout-risky TUI changes, add a named `insta` snapshot of the rendered buffer text beside the render test and
   commit the `.snap` file (in vtcode-ui session tests, `assert_frame_snapshot` in `session/tests/helpers.rs`).
   Snapshot real content only — never `Debug` output or a blank terminal — and keep targeted assertions for state and
   interaction. Bless with `INSTA_UPDATE=always cargo nextest run --locked -p <crate> -E 'test(<name>)'`, review the
   `.snap` diff, and commit it with the test; check-dev test modes, `check.sh`, and CI run `INSTA_UPDATE=no`.

## Anti-patterns

- Four identical streams / palindromic inputs for order-sensitive code.
- Fully random bytes for structured parsers (hits only invalid-input paths).
- Proving irrelevant properties (`A => A`), snapshot-testing normal unit tests, or snapshotting `Debug` dumps and
  blank frames.
- Reusing the same buggy helper in both implementation and test oracle.

## Verify

- `cargo nextest run -p <crate>`
- Optional quality triage: `TestQualitySummary::meets_agentic_testing_bar` in `vtcode-eval` (panic-only <=50%,
  asymmetric >=20%).

## Trigger Phrases

- "Write high-value tests"
- "Review test quality"
- "Add asymmetric tests"
- "Harden property tests"
