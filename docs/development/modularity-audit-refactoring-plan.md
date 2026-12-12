# Modularity Audit and Phased Refactoring Plan

Audit date: 2026-12-11. Scope: all first-party Rust (`src/`, `crates/`, excluding vendored `patches/**`).
The audit itself changed no code. A review on the same date re-checked every claim against checkout
`b7497725c`; items marked **[review]** are corrections, and the phased plan below already includes them.
The Execution log section at the end records what has been implemented.

## Method and baseline measurements

Measurements come from the repository's own gates plus independent counts:

| Signal                                          | Value                                                                                                                         | Source                                                                   |
| ----------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ |
| Tracked first-party `.rs` files / lines         | 4,023 files / 1,149,952 lines (audit estimate: 31% test lines)                                                                | `git ls-files '*.rs'` excluding `patches/`                               |
| Rust file-length gate                           | total=4375, excluded=352, over_warn=612, src_over_budget=11, src_capped=71, past_cap=18, test_over_budget=0, stale_baseline=6 | `python3 scripts/check_rust_file_length.py --mode enforce` (**failing**) |
| Universal 1,000-line ceiling                    | passing (`>1000_unallowed=0`, `stale_allowlist=0`)                                                                            | `python3 scripts/check_file_length.py --mode enforce`                    |
| Production functions over 150 lines             | 251 of ~33,926 (brace-count approximation)                                                                                    | audit script, test files excluded                                        |
| Exact duplicated blocks (≥8 normalized lines)   | 50 groups, largest 27 lines                                                                                                   | token-normalized duplicate scan                                          |
| `#[expect(clippy::cognitive_complexity)]` sites | 19 (18 production items, 1 test function)                                                                                     | `grep -rn clippy::cognitive_complexity`                                  |

Tier budgets (see [rust-style-guide](rust-style-guide.md#file-length-budgets)): src warn 500 / enforce 800,
tests enforce 1000, caps in `scripts/rust_length_baseline.txt` ratchet down only.

**[review] Root cause of the ledger drift.** `check-dev.sh` runs the tiered gate in quiet warn mode
(`run_rust_length_report` in `scripts/common.sh`), so only the release gate and the opt-in pre-commit hook
block on it. 31 of the 71 covered files sit exactly at their cap, so any added line trips the gate, and
between the last green restore (2026-11-29) and the audit 29 files drifted unnoticed.

## Findings, prioritized

Priority key: **P0** = release gate already failing; **P1** = low-risk, high-clarity moves;
**P2** = high impact but behavior-critical surface; **P3** = opportunistic / long-horizon.

### F1 (P0) — Length-debt ledger is out of compliance

The enforce gate fails today on three independent counts (35 failures in total):

- 11 src-tier files over 800 with no baseline cover: `crates/common/vtcode-commons/src/content_search/mod.rs` (890),
  `src/agent/runloop/unified/overlay_prompt.rs` (871), `crates/codegen/vtcode-core/src/notifications/mod.rs` (842),
  `crates/codegen/vtcode-desktop/src/desktop/transcript/mod.rs` (832),
  `crates/codegen/vtcode-core/src/tools/registry/execution_kernel/mod.rs` (829),
  `crates/codegen/vtcode-llm/src/providers/gemini/wire/streaming/processor.rs` (821),
  `crates/codegen/vtcode-config/src/core/prompt_cache/mod.rs` (812),
  `crates/codegen/vtcode-ui/src/tui/core_tui/session/header.rs` (810),
  `src/agent/runloop/model_picker/mod.rs` (810), `crates/codegen/vtcode-core/src/prompts/guidelines/mod.rs` (801),
  `src/agent/runloop/unified/turn/session_loop_runner/orchestration/session_iteration/setup.rs` (801).
- 18 baselined files have grown past their caps, 204 excess lines in total. Largest excess **[review]**:
  `crates/codegen/vtcode-config/src/models/model_id/table/mod.rs` (977 vs cap 915, +62),
  `crates/codegen/vtcode-core/src/core/agent/runner/execute/mod.rs` (990 vs 946, +44),
  `crates/codegen/vtcode-core/src/tools/registry/execution_facade/mod.rs` (959 vs 934, +25);
  the other 15 are +1 to +18.
- 6 stale baseline entries **[review]**: three match no file (`crates/codegen/vtcode-auth/src/codex_auth_import.rs`,
  `crates/codegen/vtcode-skills/src/templates.rs`, and `crates/common/vtcode-commons/src/content_search.rs`, which
  became `content_search/mod.rs`), and three belong to files that shrank to 800 lines or fewer
  (`crates/codegen/vtcode-llm/src/providers/merge_gateway_contract.rs`,
  `src/agent/runloop/model_picker/state_machine.rs`, `src/cli/auth/mod.rs`).

**[review] The remedy is not a test extraction.** None of the 18 past-cap files has an inline test module
left (13 already declare `mod tests;` siblings), and 9 of the 11 uncovered files are in the same state.
Hoisting inline tests fixes three files (`content_search/mod.rs`, `overlay_prompt.rs`,
`widgets/transcript.rs`); the other 26 need production code moved.

### F2 (P1) — Monolithic functions behind `#[expect]` suppressions

The 19 `cognitive_complexity` suppressions each name the split already owed. Longest suppressed production
functions (approximate span): `execute_tool_ref_internal` (902) at
`crates/codegen/vtcode-core/src/tools/registry/execution_facade/mod.rs:57`;
`process_key_with_clipboard_readers` (867) at
`crates/codegen/vtcode-ui/src/tui/core_tui/app/session/events/mod.rs:81`;
`handle_request_inner` (770) at `src/cli/desktop_server/dispatch/mod.rs:23`;
`run_turn_loop` (748) at `src/agent/runloop/unified/turn/turn_loop.rs:148`.

**[review]** `execute_task` (909 lines, `crates/codegen/vtcode-core/src/core/agent/runner/execute/mod.rs:68`)
is long but not suppressed: it carries no `#[expect]`. Its prepare and collect phases are already extracted
(`prepare_task_execution` in `runner/task_setup.rs`, `finalize_task_execution` in `execute/finalize.rs`);
the monolith is the turn loop (lines 116–935).

### F3 (P1) — Monolithic logical modules hidden by file splits

Files obey the 1,000-line ceiling, but logical modules are far larger:

| Logical module                                           | Prod lines | Files |
| -------------------------------------------------------- | ---------: | ----: |
| `crates/codegen/vtcode-desktop/src/desktop/view/`        | 46,018     | 340   |
| `src/agent/runloop/unified/turn/session/slash_commands/` | 9,819      | —     |
| `crates/codegen/vtcode-core/src/tools/registry/`         | 18,015     | —     |
| `crates/codegen/vtcode-ui/src/tui/core_tui/session/`     | 14,137     | —     |
| `crates/codegen/vtcode-llm/src/providers/anthropic/`     | 7,422      | —     |

Extreme case: `crates/codegen/vtcode-indexer/src/lib.rs` (958 lines) still contains the whole
`SimpleIndexer` impl (lines 207–891) plus config/filter types, despite having `storage.rs`,
`snapshot.rs`, and `atomic_write.rs` siblings. **[review]** `FileIndex` and `SimpleIndexerConfig` have
private fields that `storage.rs` and `snapshot.rs` read directly, and `storage.rs` imports the private
`calculate_hash`; moving those types to sibling modules needs `pub(crate)` on exactly those items.

### F4 (P1) — Exact and near duplication is small but pointed

Exact duplication is low (50 groups ≥8 lines; largest is a 27-line test helper repeated 3×).
The actionable duplication is near-identical pairs (similarity ≥0.92), e.g.:

- `keyboard_protocol_to_flags_for_terminal` — prod copy at `crates/codegen/vtcode-ui/src/tui/config/mod.rs:23`,
  re-implemented in `crates/codegen/vtcode-tui-runtime/tests/keyboard_protocol.rs:5` (similarity 1.0).
  **[review]** `should_force_report_all_keys` (`config/mod.rs:73`, `keyboard_protocol.rs:55`) is a second
  duplicated pair. Both prod fns are private and `tui::config` is a private module, so the dedup needs a
  `pub use` in `tui/mod.rs`, not just `pub` on the fn.
- `parts_from_message_content` — `crates/codegen/vtcode-core/src/core/agent/conversation.rs:126` and
  `crates/codegen/vtcode-llm/src/providers/gemini/helpers/request.rs:214` (0.95). **[review]** `Part` is a
  Gemini wire type owned by `vtcode-llm`, and `vtcode-core` depends on `vtcode-llm`, so the single copy
  belongs next to the type in `providers/gemini/wire/`, not in the provider-neutral `provider/message/`.
- `append_output_item_text` — `crates/codegen/vtcode-llm/src/providers/openai/responses_api/mod.rs:228` and
  `crates/codegen/vtcode-llm/src/providers/shared/tool_output.rs:177` (0.96); a shared version already
  exists **[review]** but is private and unexported.
- Twin event modules in `vtcode-ui`: `tui/core_tui/session/events.rs` (856 lines) vs
  `tui/core_tui/app/session/events/mod.rs` (950), with near-identical `process_key`,
  `modal_visible_index_at`, and `handle_transcript_click`; same pattern for `impl_events.rs` (539 vs 972).
  **[review]** neither twin is dead. `session/events.rs` routes keys for the core `Session` and
  `app/session/events/mod.rs` for `AppSession`, which wraps it. `AppSession` is the production funnel
  (`spawn_session_with_options`); the core router is reached in production only through
  `spawn_core_session` (`tui/core.rs:68`), which has no callers in the workspace, and by the core
  `session/tests/` suites. The real duplication is five paste/submit helpers (`enqueue_tab_draft`,
  `take_submitted_input`, `clear_submitted_input`, `handle_paste`, `copy_selected_input_if_requested`)
  that `vtcode-ui/AGENTS.md` says belong in a shared core helper.
- Test helpers: **[review]** `debug_assert_nextest_profile` does not exist in the checkout (false positive).
  `test_primary_agent_spec` has three copies, not two, and they are deliberately different fixtures
  (different `tools` / `disallowed_tools`; one takes a prompt argument), so they stay as they are.

### F5 (P2) — Runloop turn/session orchestration is the complexity center

`src/agent/runloop/unified/` holds 15,305 prod lines in one directory, with the longest functions
concentrated in `turn/` (see F2) plus `session_loop_runner/orchestration/session_iteration/`
(4,133 lines), `tool_pipeline/` (5,195), and `tool_routing/mod.rs`
(`resolve_tool_permission_flow`, 499 lines at `src/agent/runloop/unified/tool_routing/mod.rs:314`).
This is also the sandbox/approval boundary surface, so it is sequenced after the mechanical-split
patterns are proven elsewhere. **[review]** `resolve_tool_permission_flow` carries no `#[expect]`; it is
long, not over the complexity threshold. The 2026-10-11 decision in `.vtcode/memory/decisions.md` keeps
`src/agent/runloop/unified` off-limits without a forcing bug, so Phase 2 needs an explicit maintainer
decision before it starts.

### F6 (P3) — Wide public surfaces and god config structs

- `vtcode_core::` is referenced from 651 files in root `src/`; `crates/codegen/vtcode-core/src/lib.rs`
  re-exports 113 items in 498 lines. `vtcode-commons` (used by 22 crates) re-exports 112 items from a
  158-line `lib.rs`. Flat barrels make every consumer depend on the whole surface.
- God structs: `Cli` (146 fields, `crates/codegen/vtcode-core/src/cli/args/cli.rs:8`),
  `AgentConfig` (102, `crates/codegen/vtcode-config/src/core/agent/mod.rs:44`),
  `UiConfig` (94, `crates/codegen/vtcode-config/src/root/mod.rs`),
  `Session` (93, `crates/codegen/vtcode-ui/src/tui/core_tui/session.rs:223`),
  `VTCodeConfig` (86, `crates/codegen/vtcode-config/src/loader/config.rs`).
  The config structs are serde/clap contracts — their fields must not be split; only surrounding
  logic (validation, merge, defaults) should move.

### F7 (P3) — Test-tier pressure at the ceiling

47 test files exceed 900 lines and 12 sit at 990–1000, so the next added test line fails the gate.
Largest: `src/agent/runloop/unified/turn/tool_outcomes/handlers/tests/runtime/read_reuse.rs` (1000),
`crates/codegen/vtcode-desktop/src/desktop/view/tests/sessions_startup.rs` (999),
`crates/codegen/vtcode-llm/src/open_responses/bridge/tests.rs` (999).

## Phased plan

Rules for every phase: behavior-preserving moves only (no logic changes bundled with a move);
public APIs preserved by re-exporting from the original `mod.rs`/`lib.rs`; tests move with the code
they cover; `ThreadEvent` and the harness config split (`agent.harness`, `automation.full_auto`,
`context.dynamic`) are untouched; no new crates (extract within the owning crate first).

### Phase 0 — Restore gate compliance (P0, days) — rewritten in review

1. Delete the 6 stale baseline entries from `scripts/rust_length_baseline.txt`.
2. `model_id/table/mod.rs` is one `model_id_table!` invocation holding 149 catalog rows; the macro emits
   an exhaustive `match` per accessor, which is what makes a missing row a compile error. It cannot be
   split without a macro redesign. It gets a documented one-off cap exception (915 → 977, rationale in
   the ledger header) and a follow-up: generate the table from model data the way OpenRouter variants
   already are, which lands it in the gate-exempt `*.generated.rs`. The exception buys about five models
   before the hard 1,000-line ceiling.
3. Harden the fast gate once the ledger is green: `check-dev.sh` enforces the tiered budgets instead of
   reporting them, so drift fails in the contributor's own session while the needed split is small.
4. Hoist inline tests, and move one cohesive unit out of every remaining file, in the order of the table
   below (lowest risk first). "One cohesive unit" means the smallest responsibility-cohesive group that
   clears the budget with real headroom; never a token line shift.

| #   | File (crate-relative)                                | Lines / budget | Change                                                                        |
| --- | ---------------------------------------------------- | -------------- | ----------------------------------------------------------------------------- |
| 1   | commons `content_search/mod.rs`                      | 890 / 800      | Hoist inline tests to `content_search/tests.rs`                               |
| 2   | indexer `lib.rs`                                     | 958 / 952      | `config.rs` and `types.rs`, re-exported from the root                         |
| 3   | memory `event_log/mod.rs`                            | 990 / 989      | One cohesive unit with real headroom                                          |
| 4   | tui-runtime `utils/ansi/sink.rs`                     | 846 / 837      | One cohesive unit                                                             |
| 5   | config `core/prompt_cache/mod.rs`                    | 812 / 800      | One cohesive unit                                                             |
| 6   | config `model_id/table/mod.rs`                       | 977 / 915      | No code change; documented cap exception to 977                               |
| 7   | llm `gemini/wire/streaming/processor.rs`             | 821 / 800      | `StreamingConfig` and progress reporting into siblings                        |
| 8   | llm `providers/local_server.rs`                      | 917 / 901      | Per-backend probe, start, stop, caps into `local_server/backends.rs`          |
| 9   | llm `providers/huggingface/mod.rs`                   | 900 / 899      | One cohesive unit                                                             |
| 10  | llm `provider/message/mod.rs`                        | 937 / 935      | One cohesive unit                                                             |
| 11  | desktop `desktop/transcript/mod.rs`                  | 832 / 800      | Shared transcript types into `transcript/types.rs`                            |
| 12  | desktop `view/runtime_items.rs`                      | 941 / 935      | One cohesive unit                                                             |
| 13  | ui `widgets/transcript.rs`                           | 998 / 998      | Hoist inline tests to `widgets/transcript/tests.rs`                           |
| 14  | ui `session/header.rs`                               | 810 / 800      | One cohesive unit                                                             |
| 15  | ui `theme/registry/mod.rs`                           | 956 / 954      | One cohesive unit                                                             |
| 16  | ui `session/state.rs`                                | 915 / 912      | One cohesive unit                                                             |
| 17  | ui `session/transcript_links/mod.rs`                 | 886 / 885      | Link decoration and projection into `transcript_links/projection.rs`          |
| 18  | core `notifications/mod.rs`                          | 842 / 800      | Global-manager statics and fns into `notifications/global.rs`                 |
| 19  | core `tools/registry/execution_kernel/mod.rs`        | 829 / 800      | Schema alias and coercion helpers into `execution_kernel/schema_normalize.rs` |
| 20  | core `prompts/guidelines/mod.rs`                     | 801 / 800      | Code-only unit; guidance bytes unchanged                                      |
| 21  | core `tools/edited_file_monitor/mod.rs`              | 848 / 844      | One cohesive unit                                                             |
| 22  | core `core/agent/runtime/mod.rs`                     | 894 / 893      | One cohesive unit                                                             |
| 23  | core `tools/registry/executors/exec_sessions/mod.rs` | 941 / 940      | One cohesive unit                                                             |
| 24  | core `tool_policy/manager.rs`                        | 933 / 915      | Approval-cache methods into `manager/approval_cache.rs`                       |
| 25  | root `unified/overlay_prompt.rs`                     | 871 / 800      | Hoist inline tests to `overlay_prompt/tests.rs`                               |
| 26  | root `model_picker/mod.rs`                           | 810 / 800      | One cohesive unit                                                             |
| 27  | root `session_iteration/setup.rs`                    | 801 / 800      | One cohesive helper                                                           |
| 28  | root `unified/turn/turn_loop.rs`                     | 928 / 926      | Minimal cohesive move; Phase 2.1 stays deferred                               |
| 29  | core `tools/registry/execution_facade/mod.rs`        | 959 / 934      | Phase 1.2 stage decomposition                                                 |
| 30  | core `core/agent/runner/execute/mod.rs`              | 990 / 946      | Phase 1.3 turn-loop decomposition                                             |

Exit: `check_rust_file_length.py --mode enforce` and `check_file_length.py --mode enforce` both green;
`./scripts/check-dev.sh --changed` green.

### Phase 1 — Mechanical splits of monoliths (P1, 1–2 weeks)

Each item: create sibling module(s), move code verbatim, re-export, move its tests, no signature change.

1. `crates/codegen/vtcode-indexer/src/lib.rs` → `config.rs` (`SimpleIndexerConfig`, `ConfigTraversalFilter`),
   `types.rs` (`FileIndex`, `SearchResult`); `lib.rs` keeps the `pub use` surface. Pilot item, done in
   Phase 0.
2. `crates/codegen/vtcode-core/src/tools/registry/execution_facade/mod.rs` — split
   `execute_tool_ref_internal` per stage (preflight → authorize → route → execute → record), per its own
   `#[expect]` reason; remove the suppression when under threshold. The RAII guards
   (`_pool_guard`, `_reentrancy_guard`, `_span_guard`, `_pty_guard`) stay bound in the orchestrator, and
   admission order plus the error/history contracts are unchanged. Adversarial order tests (deny paths
   never reach the handler) land before the move.
3. `crates/codegen/vtcode-core/src/core/agent/runner/execute/mod.rs` — **[review]** split the `execute_task`
   turn loop per phase (admission, planning-await handling, context budgeting, request assembly, model call,
   post-response gates, tool batches, loop tail) with parameter structs and a `TurnFlow` outcome enum,
   following the existing `CompletionGate` / `PlanningResponse` / `TaskFinalization` pattern. Prepare and
   collect are already extracted; there is no `#[expect]` to remove.
4. Desktop render monoliths: `view/composer_render.rs` (`render_composer`, 663 lines),
   `view/palette_render.rs` (`render_command_palette`, 611), `view/root_render.rs` (`render`, 481),
   `view/backend_events/responses.rs` (`handle_response`, 514) — split per panel/kind into the
   existing `view/` subdirectories; extract a helper only when two call sites are identical.
   Characterization snapshots for root `render` and the composer popup path land first (only three
   snapshots cover these today).
5. `crates/codegen/vtcode-ui/src/tui/core_tui/widgets/transcript.rs` (998) — **[review]** 57% inline tests
   over 425 lines of render-only code; hoist the tests (Phase 0), there is no model/links code to split.

Exit: enforce gate green with a strictly smaller baseline; focused nextest per crate green;
insta snapshots updated only where a render move legitimately re-flows output (review each diff).

### Phase 2 — Runloop decomposition (P2, 2–4 weeks, highest risk)

**[review]** Needs an explicit maintainer decision first: it overrides the standing 2026-10-11 decision
that `src/agent/runloop/unified` is off-limits without a forcing bug. When it starts, one function per
change:

1. `turn_loop.rs:147` `run_turn_loop` — split per phase (setup → model turn → tool outcomes → persist).
2. `session_loop_runner/orchestration/session_iteration/setup.rs` (`run_session_setup`, 715) and
   `outcome.rs` (`run_outcome_gate`, 564) — split per stage/outcome. **[review]** neither function carries
   an `#[expect]`; both are long but under the complexity threshold.
3. `turn/turn_processing/llm_request/mod.rs:168`, `result_handler.rs:362`,
   `context/response_handling/text_response.rs:6`, `session/interaction_loop_runner.rs:77` — same pattern.
4. `turn/session/slash_commands/` (20,240 raw lines) — **[review]** a two-stage dispatch already exists:
   `handle_slash_command` (`src/agent/runloop/slash_commands/dispatch.rs`) resolves names registry-driven,
   and `route_outcome` (`slash_commands/outcome_router.rs`) groups variants into four family routers. The
   remaining work is the inline planning-toggle logic in the router (about 50 lines), not a new table.
5. `tool_routing/mod.rs:314` `resolve_tool_permission_flow` — split per decision stage, preserving the
   check order exactly. **[review]** the real order is deny gates (hook deny, cached denial, policy deny,
   resolved Deny, full-auto allowlist miss) → allow short-circuits → auto-review classifier → ask. Every
   deny gate runs before any allow, and the classifier runs before the prompt. Add adversarial order tests
   before moving code; today no test under `tool_routing/` constructs a denying `PreToolUse` hook result.

Exit: PTY harness suites green (`-E 'binary(/pty_tests/)'`), tool-routing tests green, no
`ThreadEvent` diff. Rollback unit is one function per commit.

### Phase 3 — Deduplication (P1, can parallel Phase 1)

1. Keyboard flags **[review]**: make `keyboard_protocol_to_flags_for_terminal` and
   `should_force_report_all_keys` `pub` and add both to the `pub use config::{…}` in
   `crates/codegen/vtcode-ui/src/tui/mod.rs`; delete both copies in
   `vtcode-tui-runtime/tests/keyboard_protocol.rs` and import them. (`vtcode-tui-runtime` already depends
   on `vtcode-ui`.) The six integration tests then exercise the production functions instead of copies.
2. Keep one `append_output_item_text` in `providers/shared/tool_output.rs:177`; make it `pub(crate)` and
   export it from `providers/shared/mod.rs`; delete the `openai/responses_api/mod.rs:228` copy.
3. Unify `parts_from_message_content` **[review]**: one `pub fn` in `providers/gemini/wire/` next to the
   `Part` type, exported from `wire/mod.rs`; `vtcode-core/src/core/agent/conversation.rs:126` calls it
   through the existing `vtcode-core` → `vtcode-llm` dependency.
4. Key routers **[review]**: keep both routers. Merge only the helper bodies that are identical after
   substituting the receiver; a differing body stays separate with a comment.
5. Repeated test helpers **[review]**: dropped. `debug_assert_nextest_profile` does not exist, and the
   three `test_primary_agent_spec` fixtures differ on purpose.

Exit: duplicate-scan groups ≥8 lines trending to zero outside fixtures; affected suites green.

### Phase 4 — Coupling and API-surface reduction (P3, incremental)

1. `vtcode-core` barrel: group the 113 `lib.rs` re-exports into domain facades
   (`tools::`, `agent::`, `exec::` already exist as modules — re-export through them), keep flat
   re-exports as deprecated aliases for one release, then remove. Migrate the 651 root `src/` call
   sites domain-by-domain with codemod-style edits; never big-bang.
2. `vtcode-commons` barrel: same treatment — domain submodules first, flat aliases second,
   removal last. 22 consumer crates make this the slowest item; sequence it after `vtcode-core`.
3. God config structs: do not touch fields. Extract validation/merge/default logic from
   `core/agent/mod.rs` (102-field `AgentConfig`), `root/mod.rs` (`UiConfig`), and
   `loader/config.rs` (`VTCodeConfig`) into sibling `validate.rs`/`merge.rs` modules.
4. `Session` (93 fields): audit existing accessors first. Only if accessors cover most field access,
   group fields into nested state structs behind them; otherwise defer — this is the highest-risk
   item in the plan and the payoff is the lowest.
5. `vtcode-llm` providers: extract shared request/stream plumbing into `providers/shared/` only
   where logic is already identical (Phase 3.2 is the template). Do not abstract differing wire
   formats (anthropic vs openai vs gemini) behind a common trait — that is the unnecessary
   abstraction this plan avoids.

Exit: `lib.rs` pub-item counts down per crate; workspace `cargo check --locked` green at each step.

### Phase 5 — Test-tier relief (P3, opportunistic)

Split the 12 files at 990–1000 lines by scenario family (desktop `view/tests/*` first), moving shared
fixtures to `test_support`. Do this when touching the neighboring production code in Phases 1–2
rather than as a standalone sweep, so tests move with their subjects.

## Sequencing and dependencies

```text
Phase 0 (gate green) ──► Phase 1 (mechanical splits) ──► Phase 2 (runloop)
        │                       │
        └────► Phase 3 (dedup, parallel-safe)          Phase 4 (barrels, after 1)
Phase 5 rides along with Phases 1–2.
```

**[review]** Phase 3.4 needs no liveness proof: both key routers are live, and the work is a helper merge
that can follow Phase 1 at any time. Phase 4.1 should not start until Phase 1.2/1.3 settle the
`vtcode-core` module shapes being re-exported.

## Risks

| Risk                                                                   | Where          | Mitigation                                                                                                       |
| ---------------------------------------------------------------------- | -------------- | ---------------------------------------------------------------------------------------------------------------- |
| Permission-check reordering changes approval behavior                  | Phase 2.5, 1.2 | Characterization tests first; move code verbatim; adversarial order tests                                        |
| Deleting the live twin instead of the dead one                         | Phase 3.4      | **[review]** moot: neither router is dead; keep both                                                             |
| Serde/clap breakage from touching god structs                          | Phase 4.3      | Fields untouched; logic-only moves; config round-trip tests                                                      |
| Render regressions from GPUI/TUI moves                                 | Phase 1.4      | Insta snapshots per move; review every snapshot diff                                                             |
| Baseline ratchet abused to hide growth                                 | Phase 0        | Caps only go down, one documented exception (model catalog table); ledger diff reviewed                          |
| Visibility breakage when tests move                                    | All phases     | Move tests with code; narrowest `pub(super)`; `cargo check --all-targets`                                        |
| Barrel alias removal breaks downstream crates                          | Phase 4        | One-release deprecation window; migrate in-tree callers first                                                    |
| A guard or closure drops earlier after extraction                      | Phase 1.2, 1.3 | Guards stay bound in the orchestrator; one stage per commit                                                      |
| `path:line` allowlists and `hawk.toml` overrides go stale after a move | All phases     | Re-point `scripts/zen_allowlist.txt`, `scripts/structured_logging_allowlist.txt`, `hawk.toml` in the same commit |

## Verification (every phase)

```sh
python3 scripts/check_rust_file_length.py --mode enforce
python3 scripts/check_file_length.py --mode enforce
cargo check --locked
cargo nextest run -p <touched-crate>   # focused filters, nonzero matches required
./scripts/check-dev.sh --changed
```

**[review]** `git ls-files` ignores untracked new files, so `git add -N` them before trusting either gate.
Runloop phases additionally: `cargo nextest run -p vtcode-core -E 'binary(/pty_tests/)'` and the
integration binaries (`-E 'binary(/integration|e2e|harness|pods_/)'`). Docs-only phases: Markdown
lint (or diff review if unavailable) plus `scripts/check_docs_links.py`.

## Explicit non-goals

- No new crates and no crate splits in this plan; extraction stays inside the owning crate until a
  boundary has proven stable (revisit `vtcode-core` tools registry only after Phase 4).
- No public API removals without a deprecation window; no `ThreadEvent` or harness-config changes.
- No behavior changes bundled with moves — each move lands as its own reviewable change.
- No abstraction of differing provider wire formats, and no splitting of serde/clap struct fields.
- **[review]** No cap rises, with the single documented exception for the model catalog table (Phase 0.2).

## Execution log

| Date       | Branch                              | What landed                                                                                                                                                                                           | Gate                                               |
| ---------- | ----------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------- |
| 2026-12-11 | `refactor/modularity-phase0-phase1` | Review corrections to this document                                                                                                                                                                   | enforce still red: 11 / 18 / 6                     |
| 2026-12-12 | `refactor/modularity-phase0-phase1` | Phase 0 complete: 28 files split or test-hoisted, 6 stale ledger entries dropped, model-table cap exception documented (977)                                                                          | enforce: 0 uncovered, 2 past cap (Phase 1 targets) |
| 2026-12-12 | `refactor/modularity-phase0-phase1` | Phase 3 dedup: 3.2 `append_output_item_text`, 3.3 `parts_from_message_content`; 3.1 moved keyboard tests into vtcode-ui (API stays private); 3.4 twins verified divergent, kept separate with comment | llm/core/ui suites pass                            |
| 2026-12-12 | `refactor/modularity-phase0-phase1` | Phase 1.2: `execute_tool_ref_internal` split per stage (preflight/authorize/route/execute/record), guards stay in orchestrator, `#[expect]` removed, ledger entry dropped                             | 102 registry tests pass                            |
| 2026-12-12 | `refactor/modularity-phase0-phase1` | Phase 1.3: `execute_task` turn loop split per phase (admission to tail), ledger entry dropped                                                                                                         | 117 runner tests pass                              |
| 2026-12-12 | `refactor/modularity-phase0-phase1` | Phase 1.4: desktop response router per family, palette per kind, composer and root render per section; 2 characterization snapshots added; both `#[expect]`s removed                                  | 2253 desktop tests pass                            |
| 2026-12-12 | `refactor/modularity-phase0-phase1` | Fast gate enforces the tiered ledger (`run_rust_length_enforce`); AGENTS/module-map audit and maintainer notes updated                                                                                | both length gates green; check-dev green           |
| 2026-12-12 | `refactor/modularity-phase0-phase1` | Deferred follow-ups: Phase 2 runloop decomposition, Phase 4 barrels/god-struct extraction, Phase 5 test-tier sweep, generated model catalog replacing the cap exception                               | tracked in decisions memory                        |

## Re-audit (2026-12-12) — findings and next phases

Re-measured at the branch tip after Phases 0, 1, and 3 landed. The original
Phase 2/4/5 outlines above stay as the historical record; this section
supersedes their numbers and adds two new phases found by body-hash
duplicate scanning (exact normalized bodies, 12+ lines, tracked files only).

Baseline today: ledger 73 entries, all covered; 31 files sit exactly at
cap and 17 more within 10 lines, so 48 files fail the fast gate on any
net growth. Test tier: 85 files over the 800 warn line, 48 over 900, and
12 in the 990-1000 band (`read_reuse.rs` at exactly 1000). Uncovered src
files over 700 lines: 149, of which 3 sit at exactly 800. Remaining
cognitive-complexity suppressions: 16 functions, 7,401 lines (was 19 /
9,428). Model table: 977 lines against the 915+62 exception cap, leaving
23 lines to the hard 1000 ceiling.

### R1 (P1) Exact-duplicate production helpers — dedup round 2

Body-hash scanning found 25 exact-duplicate groups of 12+ lines. Four are
production pairs with identical bodies, verified by reading both sides:

| Pair | Locations | Boundary |
| --- | --- | --- |
| `pick_accent` / `pick_readable_accent` | `vtcode-ui` `theme/ui_palette.rs:156`, `theme/registry/mod.rs:854` | Keep the registry copy; delete the ui_palette copy (5 callers) — Done (`9957bc5d2`); ui_palette callers/tests now use the registry copy, tests moved with helpers |
| `preserved_*_parts_from_message` + prefix const | `vtcode-core` `conversation.rs:10,223`, `vtcode-llm` `gemini/helpers/{mod.rs:12,request.rs:253}` | Move fn + const into `gemini/wire/parts.rs` beside `parts_from_message_content`; core imports (same pattern as Phase 3.3) — Done (`f8da72059`) |
| `TtyCapabilities` + `detect()` | `vtcode-core` `utils/tty.rs:27,52`, `vtcode-ui` `tui/utils/tty.rs:27,52` | Single definition in `vtcode-commons` (both crates already depend on it); re-export from both current paths — Done (`fa7cf0504`); `pub` re-export from core, `pub(crate)` from ui |
| `send_raw` frame writer (+ size const) | `vtcode-acp` `transport.rs:268`, `vtcode-llm` `copilot/transport.rs:223` | Shared JSON-RPC framing helper in `vtcode-commons`; keep per-crate error types at the edges — Done (`29b5a3f45`): limit const, `JsonRpcFrameError`, `try_send_jsonrpc_frame` in `vtcode_commons::line_framing` |

**Transport twins (found during N1.4, larger follow-up):** the two `StdioTransport`
implementations (`vtcode-acp/src/transport.rs` 727 lines,
`vtcode-llm/src/copilot/transport.rs` 625 lines) are near-clones beyond
`send_raw` — whole-file diff is 547 lines, diverging mainly in pending-key type
(`String` vs `i64`), the acp `jsonrpc`-field strip option, and reader dispatch.
Unifying them (one transport in commons or acp, llm depending on it, generic
over pending key) is a separate high-value phase; the bounded-line reader and
send framing are already shared (`line_framing.rs`). Assessed 2026-12-12 and
deferred: `vtcode-acp` is published, so its `StdioTransport` shape is API; the
copilot copy keys pending requests by `i64` and converts through its own error
type; and acp's `new_for_testing` is `#[cfg(test)]`-private, which dependent
crates' tests cannot see (needs a feature-gated test-support surface). That
API/compatibility cost outweighs the duplication saving for now.

Risk is low: each pair is byte-identical after whitespace normalization, so
behavior cannot drift between the copies today. The preserved-parts pair is
the urgent one: the wire-format prefix string exists twice, and if one
copy changes, preserved Gemini parts silently stop round-tripping.

### R2 (P1) Remaining monoliths outside the runloop

Six suppressed functions sit outside `src/agent/runloop/unified`, and three
of the four original Phase 1 targets are done, so these are next:

1. vtcode-ui key-event twins: `process_key_with_clipboard_readers` (867,
   `app/session/events/mod.rs:81`) and `process_key` (685,
   `session/events.rs:109`). Both take `&mut Session` and start with the
   same F8 diagnostic toggle; the app copy adds clipboard-reader injection.
   Split each per key class in place first (the stated reason), pin with
   the existing session test suites, then evaluate converging the app copy
   onto the core router with readers. Do not merge in the same change.
   Done split-only (`83160a8d6` core, `08d9a6ecd` app): orchestrators keep
   their prologues, per-class helpers live in `session/events/key_handlers.rs`
   and `app/session/events/key_handlers.rs`, both `#[expect]`s removed.
   Convergence not done: the prologues still differ materially (app adds
   clipboard readers, secure-prompt routing, configured-action dispatch,
   wizard/overlay routing), so merging remains a separate decision.
2. `handle_request_inner` (770, `src/cli/desktop_server/dispatch/mod.rs:23`):
   split per method family into the existing `dispatch/` siblings
   (`helpers`, `lifecycle`, `output`, `steer`), following the desktop
   `responses/` precedent. The dispatch table already exists as a match;
   families own arms, the orchestrator keeps negotiation and errors.
   Done (`9e930cdd1`): new `dispatch/{system,config,sessions,turns}.rs`
   family modules; orchestrator keeps initialize/shutdown/initialized gate
   plus the pre-delegated single-method arms.
3. Core quick wins: `execute_skill_with_sub_llm` (262), `execute_tool_dual`
   (210), `refresh_mcp_tools` (155), `refresh_available_models` (63). One
   function per commit, same pure-move rules as Phase 1.
   Done: models refresh (`0a736cb04`), MCP refresh request/install split
   (`244c43e20`), dual-output per-surface projection (`76fe15bb5`), skill
   sub-LLM per-step split into `skills/executor/sub_llm.rs` (`f86ddfaf8`;
   executor/mod.rs drops under 800 and its ledger entry is removed).
4. `test_generated_model_capability_lookup` (145, vtcode-config tests) is
   table-driven by design; leave it, or split the preset table into data
   when the generated catalog (N3) lands.

### R3 (P2) At-cap ledger friction is now the binding constraint

With enforcement on, the 31 exact-at-cap files (including both `vtcode-webmcp`
modules, four `vtcode-commons` files, `trace.rs`, `codex_app_server/client.rs`,
and eight runloop files) cannot grow by even one line without a split in
the same change. Policy for the next phases: any change that touches an
at-cap file hoists tests or splits a cohesive unit in the same commit, and
the ledger entry drops if the file lands at or under 800. The 149 uncovered
files over 700 lines are the watch list; the three at exactly 800
(`slash_commands/apps.rs`, `session_iteration.rs`, `tool_outcomes/handlers/mod.rs`)
fail on their next added line.

### R4 (P2) Runloop decomposition (Phase 2, revised numbers) — DONE

The maintainer approved the full pass (2026-12-12), overriding the
standing 2026-10-11 off-limits rule for `src/agent/runloop/unified`.
Executed one function per commit; every `#[expect]` removed with its
split. Per-function record:

1. `resolve_tool_permission_flow` (`tool_routing/mod.rs`): hook-deny
   order test added first (`fbc99d816`), then staged into
   `tool_routing/flow.rs` + `flow/ask.rs` (`d2d6512aa`), preserving
   deny gates -> allow short-circuits -> auto-review -> ask.
2. `result_handler.rs` and `text_response.rs`: per-outcome helpers
   (`6254ec07d`) and prep/continuation/retries stages (`7dc27bc46`).
3. `run_turn_loop`: `TurnLoopState` + admission/pre-request/request/
   dispatch stages (`69076eeb7`..`df1e3e236`); `turn_loop.rs` 928 -> 404.
   `run_interaction_loop_impl`: phases + submission stages
   (`77b12b876`). `execute_llm_request_with_options_impl`:
   execution/dispatch stages (`9497b5f43`). Additionally (same shape,
   done under the full pass): `run_session_setup` -> `setup/stages.rs`
   (`9966523f6`) and `run_outcome_gate` -> `outcome/stages.rs` +
   `outcome/tail.rs` (`1c1c81533`).
4. `hydrate_session_runtime` -> `runtime_hydration/stages.rs`
   (`1132913ca`); `run_turn_prep` -> `turn_prep/stages.rs` with the
   `preparation_wait!` macro replaced by `PreparationWaiter`
   (`778cb640a`); `initialize_session_ui` -> `ui/stages.rs` with the
   `ui_wait!` macro replaced by `UiWaiter` (`b2694fc17`).
5. Slash-command router: planning-toggle arm extracted to
   `route_toggle_planning_workflow` (`899b6fad3`).

Exit: PTY harness and tool-routing suites green, no `ThreadEvent` diff,
one function per commit for rollback.

### R5 (P3) Test-tier pressure and test duplication — DONE

Executed 2026-12-12. Splits (one commit each, moved groups re-verified by
name): `read_reuse.rs` verifier-feedback group (`ca55b8017`),
`planning_recovery.rs` runtime-modal group (`f1e0563c0`),
`sessions_startup.rs` catalog/bounds group (`2838a435a`), and
`tests.rs` -> `tests/mod.rs` conversions for bridge (`13b3a1d87`),
transcript_review (`41e1eefe8`), responses_adapter (`a31e4b787`),
request_builder (`0ba65a977`), and activity (`5f0ef3ab7`). Consolidations:
MCP config/env tests into `vtcode-core/tests/common` (`dfec9890a`);
the two byte-identical root `llm_*` tests into `tests/llm_common.rs`
(`fa0f52982`; other name collisions have divergent bodies and stay).
Assessed no-action: `find_workspace_root` (2 copies in different crates;
no clean shared home without new API surface) and compaction stub
providers (bespoke canned responses per test, not identical boilerplate).

### R6 (P3) Coupling: god structs and barrels (Phase 4, revised) — ASSESSED

Re-audited 2026-12-12; every item is already resolved or decomposed in
practice, so no churn was spent (recorded here so the next audit starts
from evidence, not the stale estimates):

- `DesktopView` logic already lives in feature `impl` blocks across 126
  files under `desktop/view/`; sub-state structs absorb panel state.
  Remaining coupling is `&mut self` GPUI entity access by design —
  moving methods between impl files would not reduce it.
- `vtcode-core` `lib.rs` (497 lines) is mostly `pub mod` declarations
  (the public module tree itself) plus 49 `pub use` re-exports. Grouping
  under private domain modules with glob aliases would preserve paths
  but add indirection/ambiguity risk for cosmetic gain.
- `ToolRegistry::new` is already a single-argument async constructor;
  the ~14-param form no longer exists.
- `TurnProcessingContext` already splits construction (`...Parts`) from
  collaborator modules; R4 moved its execution logic into
  `llm_request`/`tool_routing` stage modules.
- Hawk `unnecessary_public` visibility tightening remains crate-by-crate
  with publish verification per crate, never a sweep (see the hawk
  gotcha in memory). Do not touch config struct fields.

### Next-phase sequencing

1. N1 = R1 dedup round 2 (days, parallel-safe, do first). Done (see R1).
2. N2 = R2 non-runloop monoliths (ui twins, desktop_server dispatch, core
   quick wins), each with order/behavior pins first. Done (see R2).
3. N3 = generated model catalog: generate the hand-written
   `model_id/table` from model data (the OpenRouter
   `openrouter_metadata()` precedent) into gate-exempt `*.generated.rs`,
   then delete the 977 exception. Trigger is forced: 23 lines of headroom.
   Done by split instead of generation (`db389fcef`): the rows are the
   source of truth, so generating from them would only dodge the gate.
   Rows now live in 21 per-provider files behind suffixed macro accessors
   (`fns:` block), aggregated in legacy row order; the 977 exception is
   deleted and each provider file has centuries of headroom.
4. N4 = R4 runloop: done under the approved full pass (see R4).
5. N5 = R5 test tier: done (see R5).
6. N6 = R6 coupling: assessed, no-change with rationale (see R6).

Risks: N2 ui twins — clipboard-reader injection points are easy to
reorder silently, so split in place before any convergence. N3 — generated
catalog must be byte-stable in CI (`check` builds offline with `--locked`);
keep the generator in `vtcode-config` build or xtask with a freshness test.
N4 — same rollback discipline as Phase 1: one function per commit, harness
suites per step. All phases: preserve public APIs (re-exports at old paths)
and `ThreadEvent`; behavior changes need their own tests first.

## Execution log (close-out)

Executed on `refactor/modularity-phase0-phase1` (Phase 0, verified Phase 3,
Phase 1.2–1.4, gate hardening, then re-audit rounds N1–N6 and the R4 runloop
pass). Both length gates are green (`--mode enforce` exits 0); the fast gate
in `check-dev.sh` enforces. The model-table ledger entry was later dropped in
favour of a per-provider split (N3) rather than the documented cap exception.

Adversarial review of the branch vs `main` found no critical/high defects and
four confirmed fixes, all applied and committed: prompt-layers cache stamp now
includes the `--system-prompt-file` override path; retry message wording
restored after a rename leaked into string literals; interaction-loop locals
initialization order restored to `main`'s.

Known pre-existing failures on `main`, untouched by this branch (zero branch
diff): Zen gate sites in `model_catalog.rs`, `difflib.rs`, `tempfile.rs`, and
markdown-lint findings in six files. Hawk reports 8,171 advisory findings
(no deny gate); visibility tightening stays crate-by-crate and
publish-verified, never a sweep.

Residual risks: GPUI snapshot suites were not executed (render equivalence
rests on normalized body/order diffs plus the suites that did run); a missing
`--system-prompt-file` path still falls back silently to SYSTEM.md layers
(maintainer decision needed); transport-twin unification deferred because
`vtcode-acp` is published and its test-support constructor is `cfg(test)`-private.
