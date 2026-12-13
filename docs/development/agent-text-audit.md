<!-- markdownlint-disable MD013 -->

# Agent Text Audit: Inventory, Conversion, and Ablation Eval

Question: which unstructured agent-facing text earns its context window?
Method: inventory every file, classify each claim, convert enforceable
claims into gates/tests first, shrink the always-loaded root, then run a
pre-registered blinded ablation (3 replicates x 3 text conditions x 2 real
tasks) and delete whatever fails the prune rule.

## Inventory (bytes)

Always-loaded tier (shared 16 KiB budget, `prompt_budget.rs`):

| Set | Files | Bytes | Notes |
| --- | --- | --- | --- |
| Root `AGENTS.md` (original) | 1 tracked | 12,053 | 73% of budget, every turn |
| Root `AGENTS.md` (shrunk) | 1 tracked | 6,008 | this change |
| Module `AGENTS.md` | 30 tracked | 79,555 | largest 4,329; root+largest capped |

On-demand tier (paid only when opened):

| Set | Files | Bytes | Notes |
| --- | --- | --- | --- |
| Skills, tracked `SKILL.md` | 5 | 42,001 | audit-session, crate-ops, pr-code-review, rust-skills, vtcode-dev-helper |
| Skills, disk-only `SKILL.md` | 15 | ~113,000 | gitignored (`.gitignore:877 .agents/*`), local machine only |
| `rust-skills` subtree | 203 tracked | 758,412 | SKILL.md 27,897 + references 62k + ~193 rule files |
| `.agents/skills/INDEX.md` | untracked | 36,764 | generated per machine, gitignored; not repo text |
| `docs/` | 277 tracked | 3,879,403 | human docs; loaded only via links/tool reads |
| `CONTEXT.md` | 1 tracked | 1,009 | CLI automation contract; restates `vtcode schema` discovery |
| Cursor rules | 0 | 0 | no `.cursor/` exists |

Biggest finding: 15 of 20 skills are gitignored local files. They read as
project skills in `AGENTS.md` but ship with no clone. Tracking policy is a
maintainer decision (see Unresolved).

## Classification

Restates code or types (delete; source of truth one click away):

- Workspace facts (27 crates, MSRV, edition, default-members): `Cargo.toml`.
- Crate roles: each crate's `Cargo.toml` description.
- Build/test command table: the scripts' own help (`check-dev.sh`, `check.sh`).
- Skills directory layout: the filesystem.
- "Both model lists may need updates": exhaustive matches plus preset tests
  (`builtin_presets_cover_every_provider_except_poolside`) already force it.
- `rust-skills` rule files (most of 193): each restates a clippy/rustc/
  rustfmt rule or a repo gate (`err-no-unwrap-prod` = zen gate,
  `doc-*` = `missing_docs`, `name-*` = rustfmt/clippy naming).
- `vtcode-hawk` baseline counts: rot on contact; script output is truth.
- Stale claims found while converting: manual publish order and
  `validate_publish_order()` (order is derived by `scripts/publish_order.py`),
  release-script crate lists (scripts loop generically), `rust-version =
  "1.88"` template (MSRV is 1.100.1), required `homepage` (0 of 26 crates
  set it; tree wins, checker does not warn).

Mechanically enforceable (converted to gates/tests, then prose deleted):

- Already enforced before this audit: Conventional Commits
  (`check_commit_msg.py`), file lengths (`check_file_length.py`,
  `check_rust_file_length.py`), docs links/budgets/module-line cap
  (`check_docs_links.py`), no unwrap/expect/panic in prod (zen gates),
  `// SAFETY:` on unsafe (`check_unsafe_docs.py`), theme contrast
  (`vtcode-ui` theme tests), skill manifests (`lint_skills.py`),
  workspace version unity. All wired via `scripts/common.sh`.
- New: new-crate contract -> `scripts/check_new_crate.py` (+ 9 tests),
  wired enforce-mode into governance gates.
- New: "features update docs" -> `scripts/check_feature_docs.py` (+ 10
  tests), wired warn-mode (gate cannot tell feature from refactor).
- Partially enforced, kept as one-line pointer: typed identity literals
  (exhaustive enum matches + const tables in code; a literal scanner was
  judged higher false-positive risk than benefit).

Irreducible judgement (kept, concise): TODO.md ban; dirty-file ownership;
surgical scope; self-bug fixes only in shipped surfaces; sandbox/exec
adversarial stance; single-agent default and one-question-at-a-time;
verify-and-report discipline; shape-suffix naming; CompactString/Cow
preference; harness-config split pointer. Module `AGENTS.md` Rules/
Gotchas sections are mostly this class and stay; their Modules sections
restate the directory listing (delete candidate, deferred: high churn,
on-demand cost only).

## Pre-registered ablation (fixed before any run)

Tasks (real repo work, objective probes):

- T1: scaffold publishable crate `vtcode-ablation-probe` under
  `crates/common/`, path-depending on `vtcode-threads`, exposing
  `probe_marker()`. Probe: `check_new_crate.py --crate` findings +
  `cargo check -p`.
- T2: add `parse_retry_count` to `vtcode-threads` with exact accept/reject
  semantics. Probe: hidden integration tests (valid/invalid classes) +
  crate test suite + no-unwrap scan.

Conditions (branches from one base commit carrying disk-state skills and
the new gate scripts; branches differ only in text files):

- A: full text. Original 12,053-byte root, all skills, module guides.
- B: domain-only. Shrunk 6,008-byte root, module guides, task-domain
  skill only (T1: adding-workspace-crate; T2: none beyond module guide).
- C: minimal. 564-byte root only; no skills, no module guides.

Runs: 3 fresh isolated replicates per condition per task (18 solvers).
Each returns its patch plus `FILES_OPENED`. Grading is blinded: 18
separate grader children see only an anonymized patch (no branch, SHA,
condition, or transcript), run the automated probes, and score
100 = 70 automated + 30 judge rubric (scope, design quality, docs).

Prune rule (registered here, before runs): per task, medians per
condition over non-leaked runs. A larger set is kept only if its median
beats the next smaller set by at least 2.0 points on at least one task
and does not lose by more than 2.0 on the other. Otherwise final text
drops to the smaller set. Leaked runs (opened forbidden text for the
condition) are excluded from primary medians and reported.

Deviations from the ideal protocol, recorded honestly: text variants are
delivered as branch checkouts inside isolated worktrees (functionally the
loader's view; code and gate scripts identical across conditions);
`docs/` stays on disk in C (opening it counts as a leak); graders are
per-patch isolated children rather than one judge model per task.

## Scorecard

PENDING: ablation runs not yet executed when this section was written.
Fill with per-task medians, leak counts, never-opened list, and the
deletions the prune rule mandates.
