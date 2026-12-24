<!-- markdownlint-disable MD013 -->

# AGENTS.md

Root plus the largest module `AGENTS.md` must fit the 16 KiB shared instruction budget; `scripts/check_docs_links.py` enforces links, the 600-char module-line cap, and the budget. Repo-only instructions, never shipped prompts and never a security boundary; universal model behavior lives in `crates/codegen/vtcode-core/src/prompts/runtime_guidance.rs`.

## Workflow

- Orient from repository instructions and relevant source/tests; search `.vtcode/memory/` for task-relevant entries, never concatenate it. For self-bugs, read `.vtcode/logs/trajectory.jsonl`, `.vtcode/checkpoints`, and `.vtcode/sessions` before proposing anything.
- Hard problems only: DeepWiki for `vinhnx/vtcode` (baseline) and `openai/codex` (upstream), verified against the checkout and attributed per the [reference workflow](docs/development/codex-reference-workflow.md). Stay within the original authorization.
- Smallest complete DRY/KISS improvement; preserve `ThreadEvent`, the harness split, sandbox/approval boundaries, rollback, durable history, and unrelated work. Adapted upstream code keeps Apache-2.0 attribution ([root notes](docs/development/maintainer-notes/root.md)).
- Verify the outcome, not the effort: reproduce first (bug: failing test), then run the narrowest check that proves it (focused locked nextest with nonzero matches; `./scripts/check-dev.sh` when the change is broad; integration binaries and the built binary's real run for user-facing changes). Fix root causes, add tests, re-run once to green. Report passed/failed/excluded/unrun and unresolved risks; docs-only changes need Markdown and diff checks.
- Delegate when parallel or fresh-context work improves the outcome; otherwise stay in-thread. Ask open plan questions one at a time, recommended answer first; never assume defaults.

## Rules checks cannot catch

- DO NOT read or modify `docs/project/TODO.md` (private task management).
- Files dirty from another session are user-owned: do not edit or stage them unless named. Keep every change surgical and know which files it owns.
- Self-bugs: fix VT Code's shipped surfaces (runloop/tool logic, compiled prompts in `crates/codegen/vtcode-core/src/prompts/`), never a workaround script or config shim. Repo-local text fixes do not count; prompt changes must update their budget/presence test.
- The sandbox/exec boundary is adversarial surface: sandbox-aware launch paths plus regression coverage for command injection, path/symlink escape, environment leakage, and fail-closed behavior.
- Judgment pointers, one line each: typed enum/const tables for closed identity sets ([string conventions](docs/development/string-conventions.md)); Rust style adoption ([rust style guide](docs/development/rust-style-guide.md)); harness config stays split across `agent.harness`, `automation.full_auto`, `context.dynamic`; `CompactString`/`Cow<'static, str>` for small or mostly-static strings; shape-suffix naming with named structs over tuples; plan/loop substrate design ([loop engineering](docs/project/plan-loop-engineering.md)).

## Enforced by gates — gate output is the text, do not restate

Governance gates in `scripts/common.sh` (`run_repo_governance_gates`, run by both check scripts) enforce: Conventional Commits, file-length ceilings, docs links and instruction budgets, no `unwrap`/`expect`/panic-in-Result in prod, `// SAFETY:` on `unsafe`, workspace version unity, the new-crate contract (`scripts/check_new_crate.py`), skill manifests, and theme WCAG AA contrast (run `cargo nextest run -p vtcode-ui -E 'test(theme)'`). Formatting and naming are rustfmt/clippy (`clippy.toml`, `[workspace.lints]`); CI adds `-D warnings --locked`. Feature work updates its docs surface; `scripts/check_feature_docs.py` warns when code changes land without docs, prompt, or `ThreadEvent` changes.

## Workspace and crates

Crate facts live in each `Cargo.toml` and [ARCHITECTURE](docs/architecture.md#workspace-crates); docs index is [docs/README.md](docs/README.md). Not obvious from code: `vtcode-desktop` is an unpublished GPUI app while `vtcode-desktop-protocol` is published and the `vtcode` binary depends on it; `vtcode-llm`, `vtcode-skills`, and `vtcode-tui-runtime` are partial extractions from `vtcode-core`. New reusable logic prefers a small crate; ask before adding to `vtcode-core`.

## Per-module guidance and memory

Every crate has an `AGENTS.md` beside its `Cargo.toml` (the binary's is [src/AGENTS.md](src/AGENTS.md)); list with `git ls-files '*AGENTS.md'`. Longer detail belongs in `docs/development/maintainer-notes/<crate>.md`. After significant changes, run the `audit-module-agents` skill. Durable learnings go in gitignored `.vtcode/memory/` (`gotchas.md`, `issues.md`, `library.md`, `decisions.md`, `scratch.md`); search it, do not dump it.

## Build and test

- Gates: `./scripts/check-dev.sh` (`--test`, `--changed`, `--workspace`, `--lints`), `./scripts/check.sh` (`macos`, `harness`, `unsafe-docs`), `./scripts/hawk.sh` (`--deny`). The scripts' own help is the command table; pick scope with the `vtcode-dev-helper` skill.
- Runner is `cargo nextest run`, never `cargo test` (except `--doc`). Harness regressions: `binary(/pty_tests/)` in `vtcode-core`, `binary(/pipe_tests/)` in `vtcode-bash-runner`, `test(inline_events)` in `vtcode`.
- Tests: small suites in-module, larger in private `#[cfg(test)] mod tests;` after all items; integration tests in `tests/`, script tests in `scripts/tests/`. Narrowest visibility (`pub(super)`); never widen APIs or add dependencies for tests. Assert independently derived outcomes with asymmetric inputs and both boundary sides ([root notes testing](docs/development/maintainer-notes/root.md#testing)).

## Skills and tools

Project skills live in `.agents/skills/<name>/SKILL.md` (`.claude/skills` symlinks there); if the loader misses one, read the file directly. Structural search: native `code_search`; `ast-grep` (never `sg`) only as an optional codemod tool; `rg` for prose/config. GitHub: prefer `gh` over webfetch; on 403 run `unset GITHUB_TOKEN && gh auth switch -u vinhnx`. Cap large output with `| head -c 4000`; never pipe verifier commands; in VT Code use `max_output_tokens`.
