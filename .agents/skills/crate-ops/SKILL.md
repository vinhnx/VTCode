---
name: crate-ops
description: Perform and verify module/crate operations with mandatory verification gates. Use when changing Cargo.toml features or dependencies, gating modules behind features, moving code between crates, or fixing failures where a crate compiles in the workspace but fails alone, in CI, or during `cargo publish` verification.
---

# Crate Ops

Outcome: the affected crates pass their isolated checks below — the same
commands CI and crates.io run — with the manifest change in place. Any
harness (Muse, Claude Code, Codex, VT Code, human) can produce that
outcome; a Muse executable version lives at `.agents/workflows/crate-ops.js`,
but this file defines the outcome and is the source of truth.

## The core trap: feature-unification masking

A workspace-wide build (`cargo check`, `./scripts/check-dev.sh`) unifies features across all default members.
A crate can compile there while its own manifest is broken: a missing `features = ["..."]` declaration
only surfaces when the crate builds alone (`cargo check -p <crate>`), in a restricted CI command, or during
`cargo publish` verification (which rebuilds the packaged tarball).
Real case: `vtcode` depended on `vtcode-core` with `default-features = false` and no explicit `tui`, so the
binary failed with 145 errors everywhere except the default workspace build.
That is why the acceptance gates are per-crate and isolated: a workspace-wide
pass cannot distinguish a masking build from a real fix.

## Constraints on the fix

- Surgical: only files the change owns. Read the root and touched crates'
  `AGENTS.md`, the touched manifests, every dependent's declaration of the
  changed crate (`grep -rn '<crate-name>' --include=Cargo.toml crates/ Cargo.toml`,
  excluding `target/`), and `git log` on the manifests for intent behind
  `default-features = false` or version pins.
- Baseline first: `cargo check --locked -p <crate>` alone (never only a
  workspace-wide build) reproduces the reported failure — same crate, same
  error class/count — before anything changes.
- Declare optional dependency features explicitly on the edge that needs
  them; keep path+version on workspace path dependencies; never rely on
  unification from other members. Precedent (`fuzz/Cargo.toml`, root `Cargo.toml`):
  `vtcode-core = { path = "...", version = "...", default-features = false, features = ["schema"] }`
- Repo rules apply (`anyhow::Result` with context, no `unwrap`/`expect`/`panic`
  in production code, workspace lints). Do not commit unless asked.

## Acceptance criteria

Each gate below passes only on an unpiped exit 0 (piping through `head`/`tail`
or joining with `;`/`||` hides the exit status). Run the isolated check first.

| Gate | Command | Pass when |
| --- | --- | --- |
| Isolated check (per affected crate) | `cargo check --locked -p <crate>` | exit 0 |
| Lints (per affected crate) | `cargo clippy --locked -p <crate> --all-targets -- -D warnings` | exit 0 |
| Headless contract | `cargo check --locked -p vtcode-acp`, then `cargo tree --locked -p vtcode-acp --prefix none \| grep -cE '^(vtcode-ui\|ratatui) '` | check passes and count is `0` (grep exits 1 on zero matches: that is the pass case, report the count) |
| Packaging (per affected crate) | `cargo publish --dry-run -p <crate>` (add `--allow-dirty` only when the tree holds the uncommitted fix) | verification build succeeds |
| Desktop gate (slow, optional locally; CI runs it) | `cargo check --locked -p vtcode-desktop -p vtcode-desktop-protocol -p vtcode` | exit 0 |

Skip a gate only with a stated reason (e.g. desktop gate when no TUI/desktop surface changed
and CI covers it). A skipped gate is reported as skipped, never as passed.

## Report

Per gate: what ran, exit status, and error count. Every modified file with one
line on what changed. If the implementation did not complete, say verification
was skipped so no gate can give a false pass on unchanged code.
