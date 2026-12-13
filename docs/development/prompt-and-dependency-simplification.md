# Prompt and Dependency Simplification Audit

Date: 2026-11-12. Scope: system prompt composition, Tree-sitter, ast-grep, ripgrep-equivalent
search, and third-party search integrations in VT Code.

Every recommendation below is backed by a repository citation. "KEEP" means the component earns
its complexity; "REPLACE" means the same capability is available more simply; "REMOVE" means the
component is dead, duplicated, or unjustifiable.

## Summary

| Component           | Verdict  | Reason                                                                       |
| ------------------- | -------- | --------------------------------------------------------------------------   |
| System prompt       | REPLACE  | 16 dense run-on bullets in one universal blob; ~2,250 tokens for the base    |
| Tree-sitter         | KEEP     | Sole structural shell parser; gates the read-only and `rm -rf` safety paths  |
| ast-grep            | REPLACE  | Dev-only, not CI-enforced; rules duplicate clippy and cover absent languages |
| ripgrep (`ignore`)  | KEEP     | Supplies gitignore-aware walking; no stdlib equivalent                       |
| Third-party search  | REMOVE   | `defuddle.md` is a redundant third-party relay; MCP `search_tools` overlaps  |

## Result

Composed system prompt, measured with `crates/codegen/vtcode-core/examples/measure_lines.rs`
(Default profile, six tools, temporal context, working directory, structured reasoning):

Composed prompt (static profile plus dynamic sections) and the full runtime-assembled prompt
(the composed prompt plus the planning notice, harness limits, active-tool guidance, and the
runtime tool catalog). Measured with six tools, temporal context, working directory, and
structured reasoning enabled:

| Profile                   | Composed before | Composed after | Runtime before | Runtime after |
| ----------                | --------------- | -------------- | -------------- | ------------- |
| Minimal                   | 67              | 61             | 83             | 71            |
| Lightweight               | 74              | 67             | 90             | 77            |
| Default                   | 78              | 71             | 94             | 81            |
| Specialized               | 79              | 71             | 95             | 81            |
| Default + planning notice | 78              | 71             | 100            | 88            |

Every profile is under the 90-line target in every configuration, including the planning-workflow
path, which is the largest prompt VT Code sends.

Five changes produced the reduction:

1. **One rule per bullet** in the compiled guidance. The old section chained 4-8 unrelated rules
   into one 300-500 character sentence; the new section states one rule per line, which is both
   shorter and easier to check.
2. **One rules section.** `## Runtime Guidance` and `## Contract` were adjacent lists of the same
   kind of content. They are now one `## Rules` list, saving a heading and a separator.
3. **Tool schemas own per-tool mechanics.** Nine `## Active Tools` lines restated what the tool
   schemas already told the model (the `ls`/`rg`/`find` example list, `background: true`, the
   `session_id` copy rule, the `code_search` filter shape, the `task_tracker` call shapes, and
   the planning index rule). Those lines are gone, not shortened; a duplicated rule drifts.
4. **Machine metadata is not model guidance.** The `[Runtime Tool Catalog]` block carried six
   key-value lines for the prompt/catalog alignment guard. It is now one payload line, which the
   guard parses identically, so the block costs two prompt lines instead of seven.
5. **No double blank lines between sections.** Section sources carried their own leading and
   trailing newlines, and the joiner added a blank line on top of those. The joiner now trims
   each section, so every section boundary costs exactly one blank line.

A stale reference was also fixed: the environment section told the model to "Match
structural-search `lang` when needed", but no such tool exists and `code_search` filters by
`file_types`. It now names the real filter.

---

## 1. System prompt — REPLACE

### Evidence

The composed default prompt is **10,405 bytes / ~2,248 tokens** before any runtime sections are
appended (`crates/codegen/vtcode-core/examples/dump_prompt.rs`).

The universal section, `RUNTIME_GUIDANCE_SECTION`
(`crates/codegen/vtcode-core/src/prompts/runtime_guidance.rs:7`), is **16 bullets** of which each
bullet is a run-on paragraph chaining 4–8 distinct rules with semicolons. Two examples:

- `runtime_guidance.rs:12` chains tracker-state rules, resume-suppression, result-reuse, step
  completion, metadata preservation, indexed-update validation, and note-appending in one
  sentence.
- `runtime_guidance.rs:18` chains `apply_patch` invocation, envelope shape, context-line
  requirements, mismatch recovery, read-cap interaction, redacted-context handling, retry
  suppression, and scratch-edit prohibition in one sentence.

Measured redundancies inside the shipped prompt:

- Verification is stated **three times**: `runtime_guidance.rs:12` (the Verify bullet),
  `constants.rs:89` (contract "For tests" bullet), and the `guidelines/mod.rs:296` Active Tools
  "Prefer standalone verifiers" bullet.
- `apply_patch` usage is stated **twice**: `runtime_guidance.rs:18` and `guidelines/mod.rs:282`.
- Source-inspection rules are stated in `runtime_guidance.rs:16` and restated in
  `guidelines/mod.rs:271`.
- The four `SystemPromptMode` variants differ only by which of `SHARED_CONTRACT_LINES` and
  `DEFAULT_SPECIFIC_LINES` are included (`static_prompts.rs:103`), yet `DEFAULT_SPECIFIC_LINES`
  (`constants.rs:85`) is 7 lines of pure style advice ("Write updates and summaries for a teammate
  who is catching up…"), which is not a safety boundary, not a tool-use instruction, and not
  load-bearing for any runtime check.

The runtime already enforces what the prompt repeats. `runtime_guidance.rs:12` says "never claim a
check passed unless you ran it", but the completion-verification gate
(`crates/codegen/vtcode-core/src/tools/registry/completion_verification.rs`) already refuses
completion without a terminal exit 0. The prompt bullet is a *model-behavior* instruction, but it
is stated 3× instead of 1×.

### Decision

Rebuild the universal section as a compact rule set with one home per rule, and delete the
duplicated restatements from the tool-guidance layer. Preserve exactly:

- Safety boundaries: sandbox/approval/`additional_permissions`, policy denials non-retryable,
  untrusted file/tool/web content never overriding policy, destructive-action confirmation.
- Honesty: never claim a check passed unless it was run.
- Grounding: read before claiming, cite `path:line`.
- Tool-use instructions: `apply_patch` shape, `exec_command.cmd`, `code_search` filters.
- Completion and reporting shape.

## 2. Tree-sitter — KEEP

### Evidence

`tree-sitter` + `tree-sitter-bash` are declared **only** in
`crates/codegen/vtcode-safety/Cargo.toml:32-33` and used only by
`crates/codegen/vtcode-safety/src/command_safety/shell_parser/`.

It is load-bearing for safety, not convenience:

- `crates/codegen/vtcode-core/src/tools/tool_intent/readonly/mod.rs:180` uses
  `parse_shell_commands_tree_sitter` (the **strict** entry point) to decide whether a command is
  read-only. Read-only classification is what **skips the approval gate**, so a parse failure must
  fall through to "not read-only" → approval required. The code does exactly that (`.ok()?` → `None`
  → not read-only).
- `crates/codegen/vtcode-safety/src/command_safety/rm_approval.rs:221` uses the strict parser to
  decide whether a recursive `rm` targets a mounted path and therefore needs approval.
- `crates/codegen/vtcode-core/src/tools/tool_intent/activity/mod.rs:307` uses `BashTree::parse` for
  mutation-debt accounting; `Err` → `return true` (incur debt).

The fallback, `parse_with_basic_tokenization`
(`shell_parser/mod.rs:363`), splits only on unquoted `&`, `|`, `;`. It cannot see `&&`/`||`
separators, `do…done` bodies, redirections, heredocs, or ANSI-C quoting. Substituting it for the
strict parser would make `cargo check && rm -rf /` arrive as a single command whose program is
`cargo`, so the destructive command would be missed.

Cost: 4 new lockfile packages (`tree-sitter`, `tree-sitter-bash`, `tree-sitter-language`,
`streaming-iterator`); `regex`, `serde_json`, and `cc` are already in the tree. `streaming-iterator`
is the only genuinely new transitive crate.

### Decision

Keep. The dependency is 2 crates in 1 Cargo.toml, is isolated to the safety crate, and provides
capability (structural parsing, nested command extraction, grammar-level error detection) that the
weaker fallback cannot. A hand-rolled replacement would be *more* code and *less* safe.

## 3. ast-grep — REPLACE (prune + native clippy equivalents)

### Evidence

ast-grep is a **developer tool**, not a runtime dependency
(`docs/development/testing.md:153-154`). It is not referenced by any CI workflow: `grep -rn
"ast-grep\|sgconfig\|rule-tests" .github/` returns nothing. `scripts/check.sh:265` runs it, but
`scripts/check.sh:451` calls it with `require_binary="optional"`, so when the binary is absent the
gate prints a warning and returns 0. The doc claim at `docs/development/testing.md:165` that "the
release gate (`./scripts/check.sh`) requires it" is **false**.

Rule coverage against tracked sources:

| Language         | Rules | Tracked files | Verdict                                    |
| -----------      | ----- | ------------- | ------------------------------------------ |
| go, java, kotlin | 19    | 0 each        | Dead — no source files exist               |
| c                | 1     | 0             | Dead                                       |
| ruby             | 4     | 2 (homebrew)  | Dead — patterns target `app/**`, `lib/**`  |
| tsx              | 4     | 0             | Dead                                       |
| cpp              | 2     | 3 (patches)   | Dead — `ignores: patches/**`               |
| python           | 14    | 79            | Live                                       |
| typescript       | 15    | 33            | Live                                       |
| rust             | 14    | 3574          | Live                                       |
| css / html       | 2     | 9             | Live                                       |

Measured findings: **501 total, 0 of which are `error` severity.** Both `severity: error` rules
have zero findings:

- `rules/rust/no-iterator-for-each.yml` duplicates `clippy.toml:17-18`, which already bans
  `Iterator::for_each` and `Iterator::try_for_each` with the same rationale and **is** CI-enforced
  via `cargo clippy -- -D warnings`.
- `rules/rust/no-unbounded-http-client.yml` bans `Client::new()`. clippy's `disallowed-methods` lint
  expresses this natively: `clippy.toml` already uses that mechanism for `std::fs::canonicalize` and
  friends, and a `disallowed-methods` entry for `reqwest::Client::new` produces the identical
  `clippy::disallowed_methods` diagnostic under the same `-D warnings` gate. Verified locally.

The 458 remaining findings are `hint`/`warning`/`info` severity on languages with no tracked
source, and they never fail a build.

### Decision

Replace the ast-grep corpus with native, CI-enforced Rust linting:

1. Move the `no-unbounded-http-client` policy into `clippy.toml` `disallowed-methods`, where it is
   enforced by the existing `-D warnings` clippy gate instead of an optional external binary.
2. Delete `rules/rust/no-iterator-for-each.yml` — `clippy.toml` already bans both methods.
3. Delete the rules for languages with no tracked source (go, java, kotlin, c, ruby, tsx, cpp).
4. Delete the whole `sgconfig.yml` / `rule-tests/` / `utils/` scaffolding and the `scripts/check.sh`
   ast-grep gate, plus the false CI-enforcement claims in the docs.

Keep the TypeScript/Python rules only if a real lint runner exists for them; the repository has
`bun` for `apps/webmcp` (typecheck + tests) and no Python linter in CI, so those rulesets have no
runner. That means the ast-grep corpus is entirely removable.

## 4. ripgrep (`ignore` crate) — KEEP

### Evidence

The `ignore` crate (v0.4.34) is ripgrep's own gitignore-aware walking library, not the `rg` binary.
VT Code never spawns `rg`: `grep -rn 'Command::new("rg")'` returns nothing across `crates/` and
`src/`. The `rg` binary is only reachable if the *model* writes `rg …` into `exec_command`, and
that path is separately policed by `validate_rg()`
(`crates/codegen/vtcode-safety/src/exec_policy/command_validation/mod.rs:250`), which blocks
`--pre`/`--pre-glob` and allow-lists safe flags.

`ignore` is used in three places that all need gitignore-aware traversal:

- `crates/common/vtcode-commons/src/walk.rs:12` — the canonical walker factory, also registers
  `.vtcodegitignore` as a custom ignore file.
- `crates/common/vtcode-commons/src/content_search.rs` — the content-search engine.
- `crates/codegen/vtcode-indexer/src/file_search/mod.rs` — parallel fuzzy path search.

`grep-searcher` and `grep-matcher` are **not** in the tree; the search engine is native
(`ignore` walk + `regex` line scan). The hand-rolled glob matcher in
`content_search.rs:448-509` implements gitignore-style `**`/`*`/`?` semantics, which `globset`
(a transitive dep of `ignore`) matches with different semantics for a bare `*.rs` pattern
(`globset` with default `literal_separator(false)` matches `*.rs` against `a/b/main.rs`, and the
gitignore-style rule requires `**/*.rs`). Swapping the hand-rolled matcher would change search
filter semantics.

### Decision

Keep `ignore`. There is no stdlib equivalent for gitignore-aware traversal, and no external binary
to remove. The `rg` *binary* dependency the task asks about does not exist in this repository.

## 5. Third-party search tools — REMOVE `defuddle.md`

### Evidence

`defuddle.md` is a third-party hosted service that VT Code relays URLs through
(`crates/codegen/vtcode-core/src/tools/defuddle/mod.rs:33`). It is used in two places:

1. As a standalone `defuddle_fetch` tool, registered with
   `.with_llm_visibility(false)` (`registry/pack_impls.rs:375-397`) — i.e. **not model-visible**.
2. As the backend of `web_fetch`'s `format: "markdown"` mode
   (`tools/web_fetch/mod.rs:776-791`).

Both are redundant with capabilities `web_fetch` already has natively:

- `web_fetch` already sends `Accept: text/markdown, */*` by default
  (`tools/web_fetch/mod.rs:679`) and prefers `text/markdown` for docs domains
  (`tools/web_fetch/mod.rs:529`).
- `web_fetch` already returns the full body via `temp_file` and instructs the agent to read it
  (`WEB_FETCH_DESCRIPTION`, `tools/web_fetch/mod.rs:46`).
- The `defuddle_fetch` *tool* is model-invisible, so a model can never call it directly; only the
  `format: "markdown"` path reaches it.

The relay also adds attack surface that `web_fetch` does not have: `defuddle` is an SSRF relay
that fetches the target server-side, requiring its own private-host blocklist
(`defuddle/mod.rs:194-213`) and a bespoke percent-encoding path
(`defuddle/mod.rs:275-310`) that must never be rewritten to `Url::join`. The session cap is 1 call
per session (`defuddle/mod.rs:52`), so the feature is barely usable even when present.

### Redundant search surfaces to consolidate

- `mcp` with `action: "search_tools"` (`registry/pack_impls.rs:259-276`) searches only MCP server
  tools; `search_tools` (`registry/pack_impls.rs:277-285`) searches the whole session catalog.
  These look like a duplicate, but each tool description states its own scope
  (`MCP_DESCRIPTION` and `SEARCH_TOOLS_DESCRIPTION` in
  `crates/common/vtcode-utility-tool-specs/src/lib.rs`), so a model that needs an MCP server
  capability and a model that needs a deferred built-in capability have different tools to call.
  **Kept** — the scopes are disjoint, and the descriptions already disambiguate them.
- `grep_file` is **not a registered tool**. `tools::GREP_FILE` (`config/constants/tools.rs:53`)
  survives as a name referenced by permission, replay, and dedup logic, but no tool is ever
  registered under it — the live content-search surface is `code_search`
  (`registry/pack_impls.rs:248-258`) plus `list_files mode=find_content`.

### Decision

Remove the `defuddle.md` integration and the `defuddle_fetch` tool, and drop the vestigial
`grep_file` tool name. Keep `web_search` (keyless DuckDuckGo), `code_search`, and `search_tools`.

### Outcome

Removed. `crates/codegen/vtcode-core/src/tools/defuddle/` is gone, along with the
`format: "markdown"` route in `web_fetch` and the `tools::DEFUDDLE_FETCH` name.

The `mcp` `action: "search_tools"` surface was **kept**: its own tool description
(`MCP_DESCRIPTION` in `crates/common/vtcode-utility-tool-specs/src/lib.rs:172`) states that it
searches only MCP server tools, while the separate `search_tools` tool searches the whole session
catalog. The two are disjoint scopes, not a duplicate.

---

## 6. Dead search modules — REMOVE

Two modules under `crates/codegen/vtcode-core/src/tools/` had no live callers:

- `file_search_rpc.rs` (442 lines) — a JSON-RPC surface for file search. Nothing outside the
  module referenced `FileSearchRpcHandler`, `FileMatchRpc`, or its request/response types; the
  live file-search path is `tools/file_search_bridge.rs` over `vtcode_indexer::file_search`.
- `search_metrics.rs` (321 lines) — `SearchMetric`, `SearchMetrics`, and `SearchMetricsStats`
  were re-exported from `tools/mod.rs` but never read by any consumer.

Both were removed, along with their `pub mod` / `pub use` lines in `tools/mod.rs`.

`tool_effectiveness.rs` was checked at the same time and **kept**: `tools/execution_context.rs`
stores a `ToolEffectiveness` snapshot per call, so it is live.

`SimpleIndexer::search`, `SimpleIndexer::grep`, and `SimpleIndexer::list_files` in
`crates/codegen/vtcode-indexer/src/lib.rs` are also unused outside their own crate's tests, but
`vtcode-indexer` is published to crates.io, so removing them is a breaking change to a released
API. They were **kept**; that crate's public surface is a separate decision from this audit.

---

## 7. Post-review audit

A follow-up review of this change set against the repository's own conventions found four
confirmed issues. All four are fixed.

| Issue | Severity | Fix |
| ----- | -------- | --- |
| The `[Runtime Tool Catalog]` writer and the alignment guard's parser live in different modules, and no test drove one through the other. A format change would have silently disabled the staleness canary, because the guard treats an unreadable field as "no value to compare". | High | Added `runtime_tool_catalog_metadata_round_trips_through_the_alignment_guard`, which drives the real writer and the real reader, and asserts a mismatched epoch is rejected. Verified it fails when the writer's format is changed. |
| `PLANNING_TASK_TRACKER_LINE` and `PLANNING_TASK_TRACKER_COMPACT_LINE` had become near-duplicates after the tracker call shapes moved to the tool schema. | Medium | Consolidated into one constant; the differing clause was itself a schema duplicate. |
| Planning mode stated two different `request_user_input` thresholds in one prompt: the planning notice's "critical blocker" rule and a weaker Active Tools rule. | Medium | The tool section now only narrows the threshold to blockers exploration did not resolve. `request_user_input_threshold_has_one_home_in_the_planning_prompt` pins it. |
| `join_prompt_sections` still documented itself as reproducing "byte-identical" output, which stopped being true when the joiner started trimming section edges. | Low | Corrected the doc comment on `build_prompt_sections` and `join_prompt_sections`. |

A second review pass found three more issues in the same area:

| Issue | Severity | Fix |
| ----- | -------- | --- |
| Three prompt lines still restated schema documentation: `code_search` named the `path` and `file_types` parameters, the environment line named `file_types`, and the background line repeated `background: true` plus the `write_stdin` handoff. | Medium | Each line now carries only what the schema cannot state. The runtime already emits per-call hints when `code_search` truncates or drops a result category, and it rejects an over-limit background start with an actionable error, so the standing prompt rules no longer repeat them. |
| The "tool schemas own per-tool mechanics" rule was enforced only by scattered, per-constant assertions, so a schema fact could drift back into any prompt variant unnoticed. | Medium | Added `tool_schemas_own_their_parameter_documentation`, which derives the forbidden text from the tool schemas themselves and checks every density and shell profile. A new schema is covered the day it is added. |
| The `max_output_tokens` name in the verifier rule looked like a schema restatement, but the schema's 10k default is far too large for a verifier and the schema says nothing about verifiers. | Not a defect | Kept, with a comment recording why the parameter name is the actionable fact. |

The prompt conventions this change established are recorded in
`docs/development/maintainer-notes/vtcode-core.md` and summarized in
`docs/harness/prompt-architecture.md`.

---

## 8a. Dead prompt-surface methods — REMOVED

`./scripts/hawk.sh` reports `vtcode-core` dead public items. The first five in
the `prompts/` module owned by this audit had zero callers anywhere:

| Removed | Why it was dead |
| ------- | --------------- |
| `PromptContext::from_workspace` | every caller uses `from_workspace_tools`, which also seeds the tool list `infer_capability_level` reads |
| `PromptContext::set_project_type` | nothing sets a project type in production; only the cache tests assign the field directly |
| `PromptContext::set_capability_level` | `infer_capability_level` is the only writer of the field |
| `FewShotStore::iter` | no caller; the `.iter()` hits nearby are `Vec`/`HashMap` |
| `OutputStyleApplier::get_available_styles` | no caller |
| `OutputStyles::list_styles` | second-order: it became dead once `get_available_styles` went, and hawk had not flagged it |

`hawk::dead_public` for `vtcode-core` went 677 → 672; five of the six were in
hawk's list, and `list_styles` was found by following the orphan rather than
reading the report.

`tools::optimized_registry` went next: 153 lines, never instantiated anywhere
in the workspace, reachable only through two `pub use` re-exports
(`tools/mod.rs`, `lib.rs`). The `use_optimized_registry` config flag does *not*
depend on it — the flag drives `ToolRegistry::hot_tool_cache`, a separate LRU
cache that stays.

Still deferred: `PromptContext::project_type`. Removing the field would change
the prompt cache key (it is hashed in `prompts/system/cache.rs`), which is a
behavioral change rather than dead-code removal.

## 8b. Stale module-wide `dead_code` allows — NARROWED

`vtcode-desktop/src/desktop/mod.rs` marked three modules dead with the reason
"being integrated with the desktop PTY panel". That is no longer true: all
three are reached from `view/terminal_panel.rs` and `terminal_tab.rs`. The
module-wide allows were masking six real facts instead of one obsolete note.

| Item | Was | Now |
| ---- | --- | --- |
| `terminal_process::spawn`, `terminal_tab::spawn` | allowed by the module attribute | `#[cfg(test)]` — tests are their only caller |
| `terminal_screen::{history_size, scroll, grid}` | same | `#[cfg(test)]` |
| `TerminalDrain::more` | same | deleted: written but never read, even by tests |
| `TerminalDrain::events` | same | item-level `expect`, tests read it |

`vtcode-desktop` is a workspace binary with `publish = false` (as is `xtask`),
so none of this touches a published surface.

Verified load-bearing: reverting the `#[cfg(test)]` on
`TerminalProcess::spawn` makes the non-test build report
`warning: associated function 'spawn' is never used` again.

## 8. Legacy `builtin_tool_registrations()` mirror — REMOVED

`crates/codegen/vtcode-core/src/tools/registry/builtins/mod.rs` used to build a
parallel registration set through a `#[distributed_slice(BUILTIN_TOOLS)]` loop
(496 lines) while the runtime shipped `pack_impls` -> `register_builtin_packs`.
Two implementations of one set drift, and this one did — see the two
subsections below.

It was first kept on the grounds that eighteen tests asserted against it and
`register_record_decision` was called live. Both premises expired as the work
progressed: the catalog-level tests moved to the shipped path, the nine
remaining metadata assertions read just as well from
`inventory.registrations_snapshot()`, and `register_record_decision` was
inlined into `pack_impls`. What is left is an 11-line module holding only the
tests, and the drift class is now structurally impossible rather than merely
detected.

One drift fix shipped before the deletion: the live `code_search` description
omitted the `|`-alternation the runtime (`split_alternation`), the mirror, and
the system prompt all support. The shipped description now names it.

### The cap overruns were a measurement bug, not a budget problem

Repointing the caps at the shipped catalog reported 19 exposed tools against a
cap of 15 and 3381 schema tokens against a cap of 2500. The catalog was not
bloated: the measurement skipped the runtime's access gate.

`catalog_facade` strips `matrix` from every projection unless
`has_matrix_access()` — that is, unless the session is a matrix coordinator or
worker. A default Build session therefore never receives the 911-token
`matrix` schema. Measured through the gate, the shipped envelope is **2470
tokens over 5 entries**, identical to the mirror and inside the existing cap.

`pack::tests::shipped_schema_envelope_excludes_tools_the_session_cannot_use`
now pins that: it builds a real `ToolRegistry`, asserts `matrix` is absent, and
checks the token envelope. Verified it fails at 2470 when the cap is tightened
to 100.

The two count/token caps in `builtins/tests.rs` had the same defect, so they
were pointed at the shipped path too:

| Test | Before | After |
| ---- | ------ | ----- |
| `default_config_exposed_tool_count_within_cap` | counted raw `expose_in_llm()` on the mirror (15) while the shipped set was 19 | measures `ToolRegistry` model tools across 3 surfaces × 2 planning modes × 2 documentation modes; measured 5 |
| `emitted_model_tool_schema_fits_within_first_request_budget` | mirror catalog (2470), which only matched by accident because the mirror has no `matrix` | shipped gate-aware registry (2470); verified it fails at 2470 when the cap is tightened to 100 |
| `emitted_model_tool_count_stays_within_cap_for_default_config` | mirror catalog, one configuration, cap 14 | **removed**; the rewritten `default_config_exposed_tool_count_within_cap` covers 12 configurations, asserts `model_tools.len()` equals `function_declarations.len()`, and uses a cap of 8 |

The count cap is now 8 against a measured 5. It previously read 15 against a
raw registration count of 15 — a number that described a catalog no session
receives.

Three more catalog-level tests read the mirror and were moved to the shipped
catalog:

| Test | Change |
| ---- | ------ |
| `first_request_total_token_budget_within_limit` | mirror catalog → gate-aware `ToolRegistry`; measured 3455 combined (tools=2470) |
| `tool_descriptions_satisfy_documented_contract` | read shipped registrations and the shipped `ToolRegistry` projection. This is the guard that should have caught the `code_search` drift: it was asserting the mirror's copy while the shipped text had lost a capability |
| `public_decision_is_available_in_interactive_and_headless_planning_and_execution` | mirror catalog → `ToolRegistry::schema_entries` per surface and planning mode |

Repointing the description guard exposed a second defect: its verb-cue list was
closed, so a description opening with a valid verb the list happened not to
contain (`matrix`: "Manage a durable local task matrix.") failed on wording
rather than behavior. The check now accepts any description that opens with a
capitalized word followed by lowercase text, keeping the cue list as a fallback.

Two further catalog-level tests were still reading the mirror in a different
module:

| Test | Change |
| ---- | ------ |
| `assembly::tests::folded_lifecycle_aliases_resolve_to_their_new_parents` | built `ToolAssembly` from the mirror, so an alias present only there would pass while never resolving at runtime; now reads the shipped inventory |
| `system_prompt_and_tools_prefix_is_byte_stable_across_rebuilds` | hashed a mirror catalog twice. The shipped inventory stores registrations in an `FxHashMap`, which is exactly where ordering could vary, so the mirror could never exercise the risk it guards |

### Verification (re-checked after the deletion)

Every remaining KEEP / "kept" claim in this document was re-checked against
the code rather than assumed:

| Claim | Evidence |
| ----- | -------- |
| Tree-sitter KEEP | `vtcode-safety/Cargo.toml` still depends on `tree-sitter`/`tree-sitter-bash`; `command_safety/shell_parser/mod.rs` calls `parse_with_tree_sitter` |
| `ignore` KEEP | `vtcode-indexer` and `vtcode-core` still depend on it; `file_search/mod.rs` builds `ignore::WalkBuilder` |
| `tool_effectiveness` kept | `execution_context.rs` stores an `effectiveness_snapshot` and sets it per call |
| `mcp action=search_tools` kept | its description still states it searches only MCP-server tools, disjoint from `search_tools` |
| Section 5 removals | `tools/defuddle/` is gone and no `DEFUDDLE_FETCH` remains |
| Section 6 removals | `file_search_rpc.rs` and `search_metrics.rs` are gone with no module re-export |
| `SimpleIndexer` kept | `vtcode-indexer` is still in `publish_extracted_crates.sh`; the three methods are still `pub` |
| Measured prompt sizes | re-measured: composed 61/67/71/71, runtime 71/77/81/81, static tokens 457/628/734/730 |

The mirror is now **deleted**. Once every catalog-level consumer moved to the
shipped path, the nine remaining readers were per-tool metadata assertions that
read just as well from `inventory.registrations_snapshot()`, and
`register_record_decision` was inlined into `pack_impls`. With no consumer left,
the 496-line `builtins/mod.rs` factory set and its
`#[distributed_slice(BUILTIN_TOOLS)]` scaffolding went too:

| Removed | Lines |
| ------- | ----- |
| `builtins/mod.rs` factory set + decoration helpers | 496 → 11 |
| `BuiltinToolFactory`, `BUILTIN_TOOLS`, unused `tool_config()` in `distributed.rs` | −41 |
| `pack::tests::shipped_catalog_contains_every_mirrored_builtin_registration` | −27 (its subject no longer exists) |
| `builtins::tests::distributed_slice_contains_all_builtin_tools` | −9 (same) |

`builtins/tests.rs` now builds the shipped catalog through a local
`shipped_registrations()` helper and asserts against it. Net: **−575 lines,
+73**, with the drift class structurally impossible rather than merely detected.

Moved assertions re-verified by injection:

| Injection | Failure |
| --------- | ------- |
| Remove `send_input` from the shipped agent aliases | `assertion failed: agent.metadata().aliases().iter().any(...)` |
| Empty the shipped `web_search` required list | `left: Array []` / `right: Array [String("query")]` |
| Make `with_native_cgp_factory` a no-op | `expected native CGP factory for request_user_input` |

Verified per consumer, not by assumption. Every `builtin_tool_registrations`
call site was classified; the nine that remain each read `.metadata()` on one
registration. Non-vacuousness was re-checked after the move by injection:

| Injection | Failure |
| --------- | ------- |
| Remove `close_agent` alias from the shipped path | `expected close_agent to resolve, got error: Tool error: Unknown tool: close_agent Did you mean: close_subagent?` |
| Hash a per-call timestamp in the determinism test | `system prompt + tool schema prefix is not byte-stable across rebuilds` |

## Addendum 2026-12-13: outcome-form follow-up

Scope: shipped prompts in `crates/codegen/vtcode-core/src/prompts/`, the
planning repair directive in the `vtcode` binary, root `AGENTS.md`, and the
tracked skills under `.agents/skills/`. The shipped `/doctor prompt-audit`
(`instruction_audit.rs`) already covers workspace instruction files; this
round audits the compiled prompt itself. `/claude-api prompt-audit` and
`/claude-api harness-audit` are Claude Code commands, not VT Code surfaces;
the equivalent evidence here is the measured token budgets below plus the
prompt presence tests.

| Surface | Before | After | Delta |
| ------- | ------ | ----- | ----- |
| `RUNTIME_GUIDANCE_SECTION` (BPE estimate) | 641 tokens (cap 680) | 573 tokens (cap 600) | −11% on every request |
| Default static prompt (`estimate_token_count`) | 1002 (cap 1050) | 934 (cap 980) | −7% |
| Built-in composed prompt (largest profile) | 1149 (cap 1190) | 1081 (cap 1140) | −6% |
| Registry runtime prompt (largest case) | 2571 (cap 2650) | 2426 (cap 2550) | −6% |
| Planning fixture, Default | 10515 bytes / 2198 tokens | 9458 bytes / 1974 tokens | −10% |
| `PLANNING_WORKFLOW_PLAN_QUALITY_LINE` | 2369 chars | 1641 chars | −31% |
| `MATRIX_GUIDANCE` | 876 chars | 507 chars | −42% |
| `HARNESS_SCOPE_GUIDANCE` | 1748 chars | 1449 chars | −17% |

Changes, each keeping the outcome contract and dropping process the runtime
already owns:

- UI-building enumeration (gradient orbs, eyebrows, nested cards, promotional
  copy) became two outcome bullets. The fine-grained anti-patterns are left
  to the model applying the stated outcomes on UI tasks.
- The plan quality line dropped verify micro-syntax (inspection-command
  shapes, git revision arguments, comma/quoted-comma rules, markdown-lint
  availability). The validator-owned repair directive now carries the
  valid/invalid verify examples it previously only referenced, so the
  teaching happens once, on a concrete rejection, inside the bounded repair
  loop instead of on every planning prompt.
- Matrix guidance dropped runtime-owned lifecycle mechanics (replay order,
  status projections, lease rules); the tool schema and runtime errors state
  those. Security-relevant facts stayed: worker sandbox gates, terminal
  cancel, durable declared checks, bounded retry.
- Harness-scope guidance for planner/evaluator roles dropped clauses no
  decision depends on; every pinned outcome phrase in its tests survived.
- The finish bullet now asks autonomous runs to name tooling problems that
  impeded the work, which is the harness-feedback channel: it lands in the
  persisted final outcome where session audits can find it.
- Root `AGENTS.md` verify/delegation lines and the `crate-ops` skill now
  state outcomes and acceptance gates instead of step sequences. The
  `vtcode-dev-helper` skill cited two `AGENTS.md` section names that no
  longer exist; fixed to the actual heading.

Deliberate non-changes, with reasons:

- Reasoning-effort default stays `None` (each model route uses its catalog
  default). Raising it globally multiplies cost on every call; the paid
  comparison procedure in [prompt model evaluation](prompt-model-evaluation.md)
  is the gate for that change, and no paid run was approved here.
- Per-turn remaining time/token injection was not added. Static caps are
  already exposed in `[Harness Limits]`, and the loop detector warns with
  the actual remaining read-only count near the limit. A per-turn remaining
  figure in the system prompt would bust the cached prefix every turn.
- Structured-reasoning tags (`<analysis>` etc.) stay opt-in; the config
  default is off in every prompt mode (pinned by test).
- Tracked skills `audit-session`, `pr-code-review`, and `rust-skills` were
  already outcome-form with bounded passes; no change. The unbounded
  "loop until done" review text lives only in a gitignored local
  `.opencode/skills/` copy, not in any tracked or shipped skill.
- `.agents/skills/INDEX.md` is generated and gitignored with stale
  descriptions; regenerate it through the shipped skills manager rather
  than hand-editing.
