//! Minimal/lightweight/specialized instruction entry points and token estimation.

use vtcode_commons::estimate_tokens;

// ─── Token Estimation ────────────────────────────────────────────────────────

/// Estimate prompt tokens through the shared workspace tokenizer.
///
/// Keeping prompt budgeting on the common estimator makes prompt reports and
/// the other runtime token budgets use the same tokenization semantics.
#[must_use]
pub fn estimate_token_count(text: &str) -> u64 {
    estimate_tokens(text) as u64
}
