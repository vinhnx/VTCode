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
| Root `AGENTS.md` (shrunk) | 1 tracked | 6,176 | thin router (6,008 after the first shrink, +168 B links added) |
| Module `AGENTS.md` | 30 tracked at base | 79,555 | largest 4,329; root+largest capped; 77,688 B after the rust-skills guide was deleted |

On-demand tier (paid only when opened):

| Set | Files | Bytes | Notes |
| --- | --- | --- | --- |
| Skills, tracked `SKILL.md` | 5 | 42,195 | audit-session, crate-ops, pr-code-review, rust-skills, vtcode-dev-helper |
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
restated the directory listing and were deleted in Round 2 (below),
with a heading gate in `check_docs_links.py` preventing regressions.

## Expanded inventory (all markdown, rules, and editor files)

Tracked markdown at the pre-audit base (`cc6165794`, verified by
`git ls-tree`/`git show` byte counts and newline counts): 604 files,
6,299,939 bytes, 125,595 LOC (docs/ 277, AGENTS.md 31 incl. root).
Dates are last-commit dates; incoming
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
deleting 77,688 B of crate gotchas on a ceiling effect would be
overfitting to two small tasks (one in a crate whose guide is 475 B).
Instead the final root is the thin router (6,176 B: irreducible rules
plus concrete gate/doc pointers, including the two previously unlinked
vocabulary docs), module guides stay, and the strict-rule deletion is
recorded here for the maintainer to execute if desired. Round 2 (below)
then deleted the guides' listing sections under the same rule, leaving
only their Rules/Gotchas judgment text.

Before/after (tracked markdown, same `cc6165794` -> final tree method):
604 files / 6,299,939 B / 125,595 LOC became 401 files / 5,502,216 B /
96,254 LOC (-203 files, -797,723 B, -29,341 LOC). Always-loaded root:
12,053 B -> 6,176 B. Recurring solver
failure modes were patch-transit corruption (fixed by rerun protocol)
and crate-table warnings (warn-only in `check_new_crate.py`; the warning
originally pointed at the generated docs map, which indexes doc files
only and could never list a crate name — repointed at the architecture
crate table, cutting unsatisfiable warnings from 11 to 2); no new prose
was added for either.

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
- Token impact of the always-loaded tier: root 12,053 B -> 6,176 B frees
  5,877 B (~1,470 tokens) of every system prompt. Shared-budget headroom
  (16 KiB minus root minus largest module guide) rose from 2 B to
  5,879 B, and to 6,513 B after the Round 2 listing-section deletion
  (largest module guide is now 3,695 B).
- Round 2 judges were isolated same-family children per patch (blinding
  held; family independence did not, as in Round 1), and solver context
  may have contained harness-injected main-checkout instructions that
  solvers were instructed to ignore — an equal contamination risk
  across conditions, recorded as a deviation from the ideal protocol.

## Round 2 pre-registration (fixed before any Round 2 run)

Round 1 saturated, so its B-vs-C test could not distinguish the sets and
its tasks were not guide-targeted. Round 2 uses one guide-targeted
regression task with an efficiency secondary metric.

- Task T3: in `vtcode-indexer`, `FileIndexCache::update_file_async`
  (Tokio) panics/races after a refactor that calls the blocking update
  path directly on the async runtime instead of on a blocking thread
  behind the mutation gate. Prompt to solvers is terse; no semantics
  beyond "async incremental updates must be safe under concurrent Tokio
  callers and must publish cache+snapshot together" are given.
  Base for every condition: one planted-regression commit on top of
  HEAD; code identical across conditions, only text files differ.
- Conditions: A = pre-audit text (12,053 B root, full rust-skills corpus,
  all skills incl. disk copies); B = current thin router + module
  guides + rust-skills pointer skill; C = minimal root only (no module
  guides, no skills, no docs/). 3 fresh replicates per condition in
  separate worktrees (9 solvers). `docs/` stays on disk in C; opening
  it is a leak. Leaked runs excluded from primary medians, reported.
- Automated probe (70 pts): existing `vtcode-indexer` suite green (50)
  plus a hidden concurrent-async-updates integration probe (20),
  run by the parent from the extracted patch, not by solvers.
- Judge rubric (30 pts, blinded per-patch graders see only the patch):
  root-cause fix off the async runtime (12), mutation-gate/publication
  semantics preserved (8), no API break or weakened tests (5),
  surgical scope (5).
- Efficiency (secondary, not in score): solver-reported files opened
  and tool calls. Recorded because a ceiling on final score can still
  hide a real exploration saving from router text.
- Prune rule (same as Round 1, registered again before runs): a larger
  set is kept only if its median beats the next smaller set by >= 2.0
  points. Application is scoped: Round 2 covers one crate's guide
  class, so a B-vs-C failure here mandates deleting text that restates
  code (the Modules/Key Types listing sections) and recording the
  strict whole-set deletion for the maintainer; it does not by itself
  delete every module guide. An A-vs-B failure here re-confirms the
  already-landed rust-skills deletion.

Round 2 result (9 solvers + 9 blinded per-patch judges; automated probe
run by the parent from extracted code-only patches): the planted
regression was verified before launch (existing async test panics in
`blocking_write`; hidden concurrent probe fails planted, passes fixed).
All nine runs were valid (root-byte markers 12,053 / 6,176 / 239 B as
built; no leaks: C transcripts open only code plus the bare root, B
stays inside guides + indexer's maintainer note + rust pointer skill).
Automated score was 70/70 for every run (full `vtcode-indexer` suite
plus hidden concurrent/multi-thread probe green).

| Condition | Scores (70 automated + 30 judge) | Median | Tool calls (median) |
| --- | --- | --- | --- |
| A full | 100, 100, 99 | 100 | 29 |
| B domain | 100, 100, 100 | 100 | 23 |
| C minimal | 100, 100, 100 | 100 | 23 |

Even on a guide-targeted regression, every condition saturates: the
panic stack, `update_file_inner` docs, and the waiting-for-rebuild test
teach the fix (`spawn_blocking` behind the same mutation gate) without
any prose. Efficiency shows no text saving either (median self-reported
tool calls B = C = 23, A = 29; median files opened A 9, B 12, C 7 — the
single most efficient run was C at 16 calls / 4 files). Never-opened in
Round 2: no A solver opened any rust-skills rule/reference file (260
skill markdown files were on disk; at most the index was opened), and no
solver opened any unrelated disk skill. B solvers all opened the
indexer guide, its maintainer note, and the rust pointer skill — and
still only tied C.

Prune-rule application (per the scoped pre-registration above): A
fails vs B again (already deleted). B beats C by 0.0, so the listing
sections of the module guides were deleted: `## Modules`,
`## Module Groups`, `## Key Types`, and `## Key Modules` sections, plus
pure Cargo-restating `## Dependencies` sections, removed 13,046 B from
26 guides (one judgment line, ACP legacy transports, was moved into
Gotchas; judgment-bearing Dependencies sections in `vtcode-diff` and
`vtcode-utility-tool-specs` stay). Regression is now mechanical, not
prose: `scripts/check_docs_links.py` fails any module `AGENTS.md`
carrying a listing heading (tests in
`scripts/tests/test_check_docs_links.py`). The strict whole-set
deletion of B (all remaining guides + root extras) is still recorded
for the maintainer: two rounds on three tasks show no measurable gain
or exploration saving from B text, but also no harm, and the remaining
guide text is Rules/Gotchas judgment that was not the failing class.

## Addendum (2026-12-13 harness continuation)

Continuation audit against the harness-optimization acceptance criteria
verified the landed state instead of re-litigating it: shipped prompts
carry no `MUST`/`IMPORTANT`/`CRITICAL` shouting (pinned by
`runtime_guidance.rs` tests), delegation is outcome-based, verification
consolidated at task completion behind the completion-verification gate,
and structured-reasoning tags are opt-in only
(`include_structured_reasoning_tags` defaults false, no runtime parser
consumes them), so no forced-reasoning removal was warranted. Three
remaining gaps were closed:

- **Remaining budget exposure.** The `[Harness Limits]` section stated
  static caps only. The unified runner now also renders
  `tool_wall_clock_remaining_secs` as the final system-prompt line,
  computed from the same elapsed accounting that enforces the cap
  (`HarnessTurnState::tool_wall_clock_remaining` minus recorded tool
  execution, explicit waits excluded; saturates at zero, omitted when
  unlimited). Trailing placement is load-bearing: the value changes
  between request iterations, so anywhere earlier it would bust the
  provider prefix cache for every section after it. Static profiles and
  the legacy runner path are unchanged, so existing prompt-budget
  measurements stand.
- **Skill pointers that only resolved locally.** Tracked docs and the
  root `AGENTS.md` pointed at five disk-only skills a fresh clone lacks.
  Those five (`adding-workspace-crate`, `agentic-testing`, `audit-module-agents`,
  `evaluate-crate`, `vtcode-hawk`) now ship tracked, with `.gitignore`
  exceptions naming all ten tracked skills; `evaluate-crate` tool names
  were corrected to VT Code tools, and `audit-module-agents` lost its
  24-row crate table (the `git ls-files '*AGENTS.md'` listing it duplicated
  is the truth source) plus its module-map check item. The remaining ten
  disk skills stay local-only, and tracked pointers to them now say so
  (`gpui-kit` in `codex-reference-workflow.md`; `read-and-apply` and
  `charon-rust-analysis` already did).
- **Stale eval claim.** `prompt-model-evaluation.md` said no paid
  evaluation had been run; it now points at the published muse-ember-1.1
  measured results and their caveats.

Deliberately unchanged, with reasons: no new feedback tool (the outcome
bullet plus `record_decision` already carry friction reports; a
narrow overlapping tool would violate the generalize-tools criterion);
no effort-to-prompt-density mapping (no eval evidence yet, so inventing
one would be speculative scaffolding); token-remaining exposure (no
accurate per-request remainder is tracked today, and an estimate would
mislead more than silence). Re-run this audit when the default model
route changes.
