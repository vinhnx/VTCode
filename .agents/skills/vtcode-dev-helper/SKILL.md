---
name: vtcode-dev-helper
description: Pick and run the right VT Code verification command (fast gate, clippy, nextest, full gate, hawk) and report results faithfully. Use whenever you are about to check, lint, test, or verify a change in the vtcode repository, or the user asks "run the checks", "run clippy", "run the tests", "is the build healthy", or "verify my changes", even if they don't name a script.
---

# VT Code verification

The command table in the root [`AGENTS.md`](../../../AGENTS.md) ("Build & Verification" and "Testing") is the single
source of truth. Read it rather than relying on memory: scripts and profiles change, and a copied command list here
would drift (the four skills this one replaced all did).

## Choosing a scope

Verify narrowest-first, then broaden by risk. Wide gates are slow, and a focused failure is easier to read.

1. Focused tests for what you touched: `cargo nextest run --locked -p <crate> -E 'test(<name>)'`. Confirm a
   nonzero match count; a filter that runs zero tests proves nothing.
2. Lints for touched crates: `cargo clippy --locked -p <crate> --all-targets -- -D warnings` (CI uses `-D warnings`).
3. Fast gate: `./scripts/check-dev.sh` (add `--test`, `--changed`, `--workspace`, or `--lints` as the change needs).
4. Full gate before a release or PR: `./scripts/check.sh`.

After adding, editing, or removing anything under `.agents/skills/`, run
`python3 .agents/skills/vtcode-dev-helper/scripts/lint_skills.py`. It catches broken links and paths, skills for slash
commands VT Code no longer registers, copies that shadow embedded system skills, and direct Cargo test invocations in a
`SKILL.md` (the repo runner is nextest).

## Running verifiers

- Run each verifier standalone or as a pure `&&` chain. Piping through `head`/`tail`, or joining with `;`/`||`, hides
  the exit status, and VT Code's anti-blind-editing gate only clears on an unpiped exit 0. Cap long output with
  `max_output_tokens` instead.
- If a gate fails in a file you did not change (someone else's in-progress work), do not fix or reformat it: say so,
  and verify your own change in isolation (a focused `-p` run, or a temporary `git worktree` of `HEAD` plus your diff).

## Reporting

Report what ran, what passed, what failed (with the failing output), and what you excluded. "Should pass" is not a
result.

## Project rules that affect fixes

- Errors: `anyhow::Result` with `.context()`/`.with_context()`; `unwrap`/`expect`/`panic` only in tests.
- `unsafe`: avoid; where unavoidable, keep the block minimal with a `// SAFETY:` comment.
- New slash commands register in `src/agent/runloop/slash_commands.rs` (`SLASH_COMMANDS`) and its submodules.
- Self-bug fixes must land in shipped surfaces (runloop/tool logic, compiled prompts in
  `crates/codegen/vtcode-core/src/prompts/`) and update their budget/presence tests.
