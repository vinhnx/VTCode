//! Loop run state persistence for loop-engineering workflows.
//!
//! A loop is a long-lived scheduler that invokes the vtcode harness repeatedly.
//! `LoopRunState` captures the durable state a loop scheduler reads on resume:
//! current step index, last artifact path, and status.
//!
//! State is persisted as JSON under `{workspace}/.vtcode/state/loop-{id}.json`.

// ─── Persistence ─────────────────────────────────────────────────────────────

// ─── Tests ───────────────────────────────────────────────────────────────────
