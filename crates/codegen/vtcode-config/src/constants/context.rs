// =========================================================================
// Context Window Sizes
// =========================================================================

// =========================================================================
// Compaction Trigger Ratios
// =========================================================================

/// Fraction of the prompt budget that triggers auto-compaction when
/// `auto_compaction_threshold_tokens` is unset. Applied in
/// `resolve_compaction_threshold_with_reserve` (capacity − output reserve).
/// 0.75 keeps long research turns from sitting in the expensive near-full
/// zone (session data 2026-09-28: ~1M input tokens/turn) until 90% of the
/// window is gone.
pub const DEFAULT_COMPACTION_TRIGGER_RATIO: f64 = 0.75;

// =========================================================================
// Extended Thinking Token Management
// =========================================================================

/// Default thinking budget for production use (64K output models: Opus 4.5, Sonnet 4.5, Haiku 4.5)
/// Extended thinking is now auto-enabled by default as of January 2026
pub(crate) const DEFAULT_THINKING_BUDGET: u32 = 31_999;

// =========================================================================
// Beta Headers
// =========================================================================
