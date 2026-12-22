//! Single home of prompt size budgets for the system-prompt tests.
//!
//! Every byte/token cap that composed or static prompts must fit lives here as
//! a named constant, so a deliberate prose change touches one number instead of
//! one literal per test file. The call sites keep their own comparison
//! operator (`<` vs `<=`) and failure message; only the number is shared.
//!
//! Convention when changing a cap: run the failing test, read the measured
//! value from its message, round up with headroom matching the neighboring
//! caps, and append a `Raised/Lowered for ... (measured N)` line to the
//! constant's history below. Prose itself is pinned by the
//! `contains` tests in `runtime_guidance.rs`, and the byte-identical goldens
//! assemble from `RUNTIME_GUIDANCE_SECTION`, so a prose tweak touches the
//! guidance source, its `RUNTIME_GUIDANCE_MAX_ESTIMATED_TOKENS` budget when
//! net-new text exceeds it (enforced by an `assert!` in the composition path,
//! so every prompt test fails until it is raised), and the affected caps here.
//!
//! Suffixes encode the unit and integer type: token caps come in `u64`
//! (`estimate_token_count`) and `usize` (`estimate_tokens`) flavors because
//! the two estimators return different types. Do not unify them with casts.

// --- Static prompts (`estimate_token_count`, u64) ---

// The universal guidance is one rule per bullet, the contract lines no
// longer restate runtime-guidance rules, and the tool schemas own per-tool
// mechanics. Measured after the schema-dedup rewrite: Minimal 457, Default 734.
// Raised for the `/local guide` local-model setup rule (05d5a6fcd) (measured 811).
// Raised for the UI-building guidance rules (measured 867).
// Raised for the badge and container UI rules (measured 951).
// Raised for the invariant-first bug-hunting rule (measured 1002).
// Lowered when UI-building enumeration became two outcome bullets, the
// bug rule became outcome-form, and the `/local` bullet shortened (measured 934).
// Raised for the preservation-claim disclosure rule (measured 985).
// Raised for the selection-order/oracle/denial-stop rules (measured 1057; issues 833-837).
pub(super) const DEFAULT_STATIC_PROMPT_MAX_TOKENS_U64: u64 = 1_090;

// Measured after the schema-dedup rewrite: Minimal 457.
// Raised for the explicit `additional_permissions` sandbox rule (measured 502).
// Raised for the UI-building guidance rules (measured 590).
// Raised for the badge and container UI rules (measured 674).
// Raised for the invariant-first bug-hunting rule (measured 725).
// Lowered with the outcome-condensed universal guidance (measured 657).
// Raised for the preservation-claim disclosure rule (measured 701).
// Raised for the selection-order/oracle/denial-stop rules (measured 773; issues 833-837).
pub(super) const MINIMAL_STATIC_PROMPT_MAX_TOKENS_U64: u64 = 800;

// Default live prompt plus the instruction appendix (`# INSTRUCTIONS`).
// Measured after the schema-dedup rewrite: Default 1009.
// Raised for the explicit `additional_permissions` sandbox rule (measured 1051).
// Raised for the UI-building guidance rules (measured 1139).
// Raised for the badge and container UI rules (measured 1223).
// Raised for the invariant-first bug-hunting rule (measured 1274).
// Lowered with the outcome-condensed universal guidance (measured 1206).
// Raised for the preservation-claim disclosure rule (measured 1257).
// Raised for the selection-order/oracle/denial-stop rules (measured 1329; issues 833-837).
pub(super) const DEFAULT_LIVE_PROMPT_WITH_INSTRUCTIONS_MAX_TOKENS_U64: u64 = 1_360;

// --- Composed prompts (`estimate_tokens`, usize) ---

// Empty prompt layers, Unix shell, no dynamic tool or skill context.
// Measured: the largest profile was Default, at 48 lines and 881 tokens.
pub(super) const BUILT_IN_COMPOSED_MAX_LINES: usize = 90;
// Raised for the UI-building guidance rules (measured 1014).
// Raised for the badge and container UI rules (measured 1098).
// Raised for the invariant-first bug-hunting rule (measured 1149).
// Lowered with the outcome-condensed universal guidance (measured 1081).
// Raised for the selection-order/oracle/denial-stop rules (measured 1204; issues 833-837).
pub(super) const BUILT_IN_COMPOSED_MAX_TOKENS_USIZE: usize = 1_240;
// Registry-backed runtime fixture across modes and both shell profiles.
// Largest measured case: Default planning, Unix shell, 2,343 tokens after
// `web_fetch`/`web_search` became part of the read-only planning surface and
// their guidance moved into the compiled runtime prompt (session-20261127).
// Raised for the `/local guide` local-model setup rule (05d5a6fcd) (measured 2,431).
// Raised for the badge and container UI rules (measured 2,571).
// Lowered when the planning quality line dropped validator-owned
// micro-syntax and matrix guidance became outcome-form (measured 2,426).
// Raised for the Claude 5.6 scope clause in the universal guidance (measured 2,563).
pub(super) const REGISTRY_RUNTIME_MAX_TOKENS_USIZE: usize = 2_575;

// Measured after the schema-dedup rewrite: Minimal 725.
// Raised for the `/local guide` local-model setup rule (05d5a6fcd) (measured 802).
// Raised for the UI-building guidance rules (measured 858).
// Raised for the badge and container UI rules (measured 942).
// Raised for the invariant-first bug-hunting rule (measured 993).
// Lowered with the outcome-condensed universal guidance (measured 931).
// Raised for the preservation-claim disclosure rule (measured 975).
// Raised for the selection-order/oracle/denial-stop rules (measured 1047; issues 833-837).
pub(super) const COORDINATOR_MINIMAL_MAX_TOKENS_USIZE: usize = 1_080;

// Non-minimal coordinator prompt. Measured after the schema-dedup rewrite:
// Default 1002.
// Raised for the UI-building guidance rules (measured 1135).
// Raised for the badge and container UI rules (measured 1219).
// Raised for the harness-limits blocker phrase (measured 1274).
// Lowered with the outcome-condensed universal guidance (measured 1208).
// Raised for the preservation-claim disclosure rule (measured 1259).
// Raised for the selection-order/oracle/denial-stop rules (measured 1331; issues 833-837).
pub(super) const COORDINATOR_OTHER_MODES_MAX_TOKENS_USIZE: usize = 1_360;

// Planning fixture with fixed tool catalog and runtime sections.
// Measured after the schema-dedup rewrite: Default 9067 bytes / 1908 tokens.
// Raised for the `/local guide` local-model setup rule (05d5a6fcd) (measured 9460 bytes / 1979 tokens).
// Raised for the badge and container UI rules (measured 10156 bytes / 2119 tokens).
// Raised for the planning-branch `output_fields` trim line (measured 10515 bytes /
// 2198 tokens): planning Default previously never mentioned the host field.
// Lowered when verify micro-syntax moved to the validator-owned repair
// directive (measured 9458 bytes / 1974 tokens).
// Raised for the selection-order/oracle/denial-stop rules (measured 10078; issues 833-837).
pub(super) const PLANNING_FIXTURE_DEFAULT_MAX_BYTES: usize = 10_400;
// Raised for the selection-order/oracle/denial-stop rules (measured 2090; issues 833-837).
pub(super) const PLANNING_FIXTURE_DEFAULT_MAX_TOKENS_USIZE: usize = 2_150;
// Minimal density adds the planning-mode tool guidance, so it is the larger
// of the two. Measured after the schema-dedup rewrite: 9399 bytes / 1995 tokens.
// Raised for the `/local guide` local-model setup rule (05d5a6fcd) (measured
// 9829 bytes / 2071 tokens).
// Raised for the badge and container UI rules (measured 10525 bytes / 2211 tokens).
// Lowered with the planning quality-line and universal-guidance cuts
// (measured 9810 bytes / 2059 tokens).
// Raised for the selection-order/oracle/denial-stop rules (measured 10507; issues 833-837).
pub(super) const PLANNING_FIXTURE_MINIMAL_MAX_BYTES: usize = 10_900;
// Raised for the selection-order/oracle/denial-stop rules (measured 2190; issues 833-837).
pub(super) const PLANNING_FIXTURE_MINIMAL_MAX_TOKENS_USIZE: usize = 2_250;

// --- Composed prompt byte smoke checks (`len()`, usize; tokens stay authoritative) ---

// Measured after the schema-dedup rewrite: Minimal 4342.
pub(super) const MINIMAL_COMPOSED_MAX_BYTES: usize = 4_600;

// Measured after the schema-dedup rewrite: Default 5700.
pub(super) const DEFAULT_COMPOSED_MAX_BYTES: usize = 5_900;

// Measured after the schema-dedup rewrite: Lightweight 5185.
pub(super) const LIGHTWEIGHT_COMPOSED_MAX_BYTES: usize = 5_400;

// Measured after the schema-dedup rewrite: Specialized 5697.
pub(super) const SPECIALIZED_COMPOSED_MAX_BYTES: usize = 5_900;
