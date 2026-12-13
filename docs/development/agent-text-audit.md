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

## Expanded inventory (all markdown, rules, and editor files)

Tracked markdown totals 605 files, 6,312,439 bytes, 125,881 LOC (docs/ 278,
skills-tracked 206, AGENTS.md 31). Dates are last-commit dates; incoming
references count markdown links from tracked files. `AGENTS.md` has 53
incoming references. The high counts on individual rust-skills rule files
are links from that skill's own index, not usage evidence. 123 tracked
markdown files have zero incoming references, mostly `.github/` templates
(human-only) and `patches/` vendored trees (excluded from this audit).

- `CLAUDE.md`: none in the repo root. Cursor rules: none (no `.cursor/`).
  `.vscode/` holds zero markdown.
- Disk-only foreign-harness directories (untracked, ship with no clone):
  `.opencode/` 34 files/197,521 B, `.zcode/` 28/171,525 B, `.codex/` 1,
  `.claude/coding-standards/` 8/71,434 B. Local machine state only.
- `plans/`: 13 files, gitignored, zero tracked. Pasted-content session
  artifacts; nothing to delete from git. PR screenshots: zero tracked
  images under `docs/` or `plans/`.
- `.vtcode/` tracked markdown: `output-styles/*`, `prompts/*`, and
  `statusline/README.md` are shipped product prompt assets (keep).
  `context/project-overview.md` (963 B, stale, zero references) deleted.
- Living-plan instructions: grep over root/module AGENTS.md and skills
  found none directing models to write plan files in git or append
  per-PR summaries (the 6,008-byte root shrink already removed the
  relevant routing).

Dead-plan verdicts (`docs/project/`, verified against code/history):

| File | Bytes | Verdict |
| --- | --- | --- |
| `external-acp-agents-plan.md` | 41,403 | Delete: header states implemented 2026-12-09, follow-ups closed 2026-12-10 |
| `code-review-action-plan.md` | 10,665 | Delete: 14 items done, zero pending (only the legend line matches `[ ]`) |
| `plan-loop-engineering.md` | 3,754 | Keep: living design doc (ADR class); must stay linked |
| `agent-platform-2027-gap-analysis.md` | 16,279 | Keep for now: recent forward roadmap; tracker coverage unverified |
| `roadmap.md`, `TODO.md` | 10,472 / 20,235 | Keep: roadmap is linked; TODO.md is private by rule |

Future bloat is blocked by `scripts/check_no_plan_dirs.py` (wired into
governance gates): tracked files under `plans/`, `archive(s)/`,
`docs/archive(s)/`, `docs/plans/`, or matching `docs/project/*-plan.md`
fail the gate. Tests: `scripts/tests/test_check_no_plan_dirs.py`.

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

Round 1 (18 solvers + 18 blinded graders). Transcript audit found all six
condition-C runs invalid: branch switching failed under worktree
contention and solvers fell back to B-branch tips, so C has zero valid
replicates in round 1. Conditions A and B are valid (detached checkouts
landed on the correct tips; one B patch was empty in transit and was
rescued from its retained worktree, scored unblinded at ~95).

| Task | A median (full) | B median (domain) | C median (minimal) |
| --- | --- | --- | --- |
| T1 crate scaffold | 99 (98, 99, 100) | 100 (95*, 100, 100) | 100 (100, 100, 100) |
| T2 parse helper | 100 (100, 100, 100) | 100 (100, 100, 100) | 100 (100, 100, 100) |

Condition C was re-run driver-verified (detached tip `dbf604a03` checked
in-prompt; all six transcripts show only code, manifests, and scripts
opened — no docs, skills, or module guides). All six scored 100.

\* S03 rescue: checker 0 errors, cargo check passes, marker and tests
present; judge portion scored by the parent from the diff (unblinded).

Prune rule applied to A vs B: A beats B by at least 2.0 on neither task
(T1: -1, T2: 0), so A-only text fails and is deleted: the rust-skills
prose corpus (203 tracked files, 758,412 B) is replaced by a 1,504-byte
pointer skill naming the enforcing gates. Disk-only skills for untested
domains were not deleted (untracked local files; see Unresolved).

Never-opened in round 1 (from FILES_OPENED transcripts): no solver opened
any rust-skills rule/reference file, gpui-kit, mcp-apps, codemod, charon,
profiling, read-and-apply, verification-discipline, or binary-dependency
skill; T1 solvers converged on `check_new_crate.py` plus sibling-crate
manifests regardless of condition. T2 solvers opened only the target
crate. Ceiling note: both tasks saturate near 100 in every condition, so
small text effects are masked; the valid conclusion is that the extra
A-text bought nothing measurable on these tasks, not that it is harmful.

B-vs-C disposition: B beats C by 0 on both tasks, so the strict
pre-registered rule would drop B to C (delete all module guides and the
shrunk root's extras). That step was NOT taken: both tasks saturate at
100 in every condition, so the instrument cannot distinguish B from C —
deleting 79,555 B of crate gotchas on a ceiling effect would be
overfitting to two small tasks (one in a crate whose guide is 475 B).
Instead the final root is the thin router (6,176 B: irreducible rules
plus concrete gate/doc pointers, including the two previously unlinked
vocabulary docs), module guides stay, and the strict-rule deletion is
recorded here for the maintainer to execute if desired.

Before/after (tracked markdown): 605 files / 6,312,439 B / 125,881 LOC
became 401 files / 5,508,194 B / 96,328 LOC (-204 files, -804,245 B,
-29,553 LOC). Always-loaded root: 12,053 B -> 6,176 B. Recurring solver
failure modes were patch-transit corruption (fixed by rerun protocol)
and docs-map warnings (already warn-only in `check_new_crate.py`); no
new prose was added for either.

## Unresolved

- Skill tracking policy: 15 of 20 skills are gitignored local files, so
  the proven-pruned skill set does not ship with a clone. Maintainer call:
  track the survivors or accept local-only skills. Until then, disk-only
  domain skills (gpui-kit, mcp-apps, codemod, and others) remain on disk
  undeleted despite failing the set-level prune rule on untested domains.
- `agent-platform-2027-gap-analysis.md` kept: recent forward roadmap whose
  items have no verified tracker coverage yet.
- Judge family: graders were isolated same-family children per patch, not
  a separate model family; blinding held (patch-only input, shuffled
  labels), family independence did not.
- Token impact of the always-loaded tier: root 12,053 B -> 6,008 B frees
  roughly 6,000 B (~1,500 tokens) of every system prompt and lifts the
  shared-budget headroom from 2 B to about 6,000 B under the 16 KiB cap.
