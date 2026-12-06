//! Output truncation limits inspired by OpenAI Codex multi-tier truncation.
//! Prevents OOM with three independent size limits.
//! Reference: <https://openai.com/index/unrolling-the-codex-agent-loop/>

/// Maximum size for single agent message payloads (bytes) - 4 MB.
pub const MAX_AGENT_MESSAGES_SIZE: usize = 4 * 1024 * 1024;

/// Maximum size for entire message history payloads (bytes) - 24 MB.
pub const MAX_ALL_MESSAGES_SIZE: usize = 24 * 1024 * 1024;

/// Maximum retained error-log payload bytes in the in-memory collector (10 MiB).
pub const ERROR_LOG_BUFFER_SIZE_LIMIT_BYTES: usize = 10 * 1024 * 1024;

/// Maximum size per line (bytes) - 256 KB.
/// Prevents OOM on malformed output with very long lines.
pub const MAX_LINE_LENGTH: usize = 256 * 1024;

/// Default message count limit for history.
pub const DEFAULT_MESSAGE_LIMIT: usize = 4_000;

/// Maximum message count limit.
pub const MAX_MESSAGE_LIMIT: usize = 20_000;

/// Maximum fallback preview size for one execution result (64 KiB).
/// Historical names are retained for API compatibility; these are per-result
/// limits, never an aggregate allowance. History compaction bounds accumulated
/// context without disabling tools or hiding subsequent evidence.
pub const TURN_PREVIEW_BUDGET_BYTES: usize = 64 * 1024;
/// Maximum fallback preview size for one planning result (96 KiB).
pub const TURN_PREVIEW_BUDGET_BYTES_PLANNING: usize = 96 * 1024;

/// Effective per-result preview limit for the active workflow mode.
#[inline]
pub const fn turn_preview_budget_bytes(planning_active: bool) -> usize {
    if planning_active {
        TURN_PREVIEW_BUDGET_BYTES_PLANNING
    } else {
        TURN_PREVIEW_BUDGET_BYTES
    }
}

/// Legacy small-preview threshold retained for API compatibility.
/// Per-result limiting no longer needs a separate verifier reserve.
pub const TINY_PREVIEW_BYPASS_BYTES: usize = 1024;

/// Legacy verifier reserve retained for API compatibility; no longer enforced.
pub const TURN_TINY_PREVIEW_BUDGET_BYTES: usize = 8 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_preview_budget_splits_by_workflow_mode() {
        assert_eq!(turn_preview_budget_bytes(false), 64 * 1024);
        assert_eq!(turn_preview_budget_bytes(true), 96 * 1024);
    }
}
