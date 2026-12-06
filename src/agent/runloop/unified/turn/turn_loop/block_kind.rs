//! Typed classification of the harness's own blocked-turn reasons.
//!
//! Blocked reasons travel and persist as text (`TurnLoopResult::Blocked`,
//! the session `stall_reason`), get enriched with suffixes, and are classified
//! again after compaction, model switches, and resumes. The auto-continue gates
//! therefore classify by substring. This table names each production reason
//! constant with the decision it is meant to produce, so the decision for a
//! known reason does not depend on which tokens its wording happens to contain.
//!
//! The rule stays fail-closed:
//! - an exact known reason is authoritative;
//! - a known handoff is also authoritative as a prefix (denying is always safe);
//! - a known recoverable reason with extra text, and any unknown text, falls
//!   back to the substring classifier, which still sees every appended token.
//!
//! The persisted format is unchanged: nothing here is stored.

use super::RECOVERY_CONTRACT_VIOLATION_REASON;
use super::post_tool_recovery::{
    POST_TOOL_CONTEXT_COMPACTION_FAILED_REASON, POST_TOOL_TOOL_ENABLED_RETRY_FAILED_REASON,
    UNMATCHED_TOOL_RESULT_BLOCK_REASON,
};
use super::responses::{
    ASSISTANT_TEXT_RESPONSE_CAP_REASON, COMPLETED_TURN_FALLBACK_REASON, COMPLETED_TURN_NO_RESPONSE_REASON,
    PENDING_VERIFICATION_BLOCK_REASON, PLAN_RECOVERY_EXHAUSTED_REASON, PLANNING_COMPLETED_TURN_FALLBACK_REASON,
    STALE_APPROVED_PLAN_PAUSE_BLOCK_REASON,
};
use crate::agent::runloop::unified::state::NAVIGATION_RECOVERY_BLOCK_REASON;
use crate::agent::runloop::unified::turn::context::TERMINAL_PLAN_REJECTION_REASON;
use crate::agent::runloop::unified::turn::guards::APPROVED_EXECUTION_STALL_BLOCK_REASON;

/// What a blocked turn end means for automatic continuation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockKind {
    /// A budget or recovery end: a fresh turn may resume the work unprompted.
    Recoverable,
    /// Needs the user, a verifier, or a policy decision: never auto-queued.
    Handoff,
}

/// Every production blocked-reason constant with its intended decision.
pub(crate) const KNOWN_BLOCK_REASONS: &[(&str, BlockKind)] = &[
    (ASSISTANT_TEXT_RESPONSE_CAP_REASON, BlockKind::Recoverable),
    (COMPLETED_TURN_FALLBACK_REASON, BlockKind::Recoverable),
    (PLANNING_COMPLETED_TURN_FALLBACK_REASON, BlockKind::Recoverable),
    (COMPLETED_TURN_NO_RESPONSE_REASON, BlockKind::Recoverable),
    (PLAN_RECOVERY_EXHAUSTED_REASON, BlockKind::Recoverable),
    (POST_TOOL_TOOL_ENABLED_RETRY_FAILED_REASON, BlockKind::Recoverable),
    (NAVIGATION_RECOVERY_BLOCK_REASON, BlockKind::Handoff),
    (RECOVERY_CONTRACT_VIOLATION_REASON, BlockKind::Handoff),
    (TERMINAL_PLAN_REJECTION_REASON, BlockKind::Handoff),
    (PENDING_VERIFICATION_BLOCK_REASON, BlockKind::Handoff),
    (STALE_APPROVED_PLAN_PAUSE_BLOCK_REASON, BlockKind::Handoff),
    (UNMATCHED_TOOL_RESULT_BLOCK_REASON, BlockKind::Handoff),
    (POST_TOOL_CONTEXT_COMPACTION_FAILED_REASON, BlockKind::Handoff),
    (APPROVED_EXECUTION_STALL_BLOCK_REASON, BlockKind::Handoff),
];

/// Decision for a known production reason, or `None` when the substring
/// classifier must decide (unknown text, or a recoverable reason that carries
/// appended text which may hold a handoff signal).
pub(crate) fn known_block_kind(reason: &str) -> Option<BlockKind> {
    let reason = reason.trim();
    KNOWN_BLOCK_REASONS.iter().find_map(|(known, kind)| match kind {
        _ if reason == *known => Some(*kind),
        BlockKind::Handoff if reason.starts_with(known) => Some(BlockKind::Handoff),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::runloop::unified::turn::tool_outcomes::helpers::substring_block_is_recoverable;

    #[test]
    fn every_known_reason_classifies_as_its_kind() {
        for (reason, kind) in KNOWN_BLOCK_REASONS {
            assert_eq!(known_block_kind(reason), Some(*kind), "{reason}");
            assert_eq!(known_block_kind(&format!("  {reason}\n")), Some(*kind), "{reason}");
        }
    }

    #[test]
    fn substring_classifier_agrees_with_the_table() {
        // Drift guard: stored reasons from older sessions and enriched
        // reasons still go through the substring tokens. When a constant's
        // wording changes, this fails until the tokens agree again.
        for (reason, kind) in KNOWN_BLOCK_REASONS {
            assert_eq!(
                substring_block_is_recoverable(reason),
                *kind == BlockKind::Recoverable,
                "substring classifier disagrees with {kind:?} for: {reason}"
            );
        }
    }

    #[test]
    fn appended_text_keeps_handoffs_and_defers_recoverable_reasons() {
        let handoff = format!("{PENDING_VERIFICATION_BLOCK_REASON} Missing: cargo test.");
        assert_eq!(known_block_kind(&handoff), Some(BlockKind::Handoff));
        let enriched = format!("{COMPLETED_TURN_FALLBACK_REASON} Awaiting permission to write.");
        assert_eq!(known_block_kind(&enriched), None, "appended text must reach the substring classifier");
        assert_eq!(known_block_kind("some provider text"), None);
    }

    #[test]
    fn known_reasons_are_distinct_and_not_prefixes_of_each_other() {
        for (index, (left, _)) in KNOWN_BLOCK_REASONS.iter().enumerate() {
            for (right, _) in KNOWN_BLOCK_REASONS.iter().skip(index + 1) {
                assert!(!left.starts_with(right) && !right.starts_with(left), "{left} / {right}");
            }
        }
    }
}
