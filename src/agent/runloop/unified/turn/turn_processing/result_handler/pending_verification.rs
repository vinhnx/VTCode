//! Completion accounting while verification is pending: withhold the
//! answer, run the registry's missing verifier, or block with a reason.

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::agent::runloop::unified::turn::context::TurnContext;
use crate::agent::runloop::unified::turn::tool_outcomes::helpers;

/// Outcome of accounting for one text response while verification is pending.
pub(crate) enum PendingVerificationTextOutcome {
    /// End the turn as verification-blocked.
    Block { reason: String },
    /// Execute the missing completion check through the normal tool pipeline.
    AutoVerify { command: String },
}

impl TurnContext<'_> {
    /// Account for a text response while verification is pending.
    ///
    /// The answer is withheld until missing checks finish. The registry owns
    /// freshness; failure ends this attempt and the session owns one correction.
    /// Exhausted execution budgets block without reminder rounds.
    ///
    /// Tool-free recovery synthesis bypasses this accounting entirely (see the
    /// caller): with tools disabled no text could verify, so recovery budgets
    /// govern those responses instead.
    pub(crate) fn handle_pending_verification_text_response(
        &mut self,
        repeated_tool_attempts: &mut helpers::LoopTracker,
        turn_modified_files: &BTreeSet<PathBuf>,
    ) -> PendingVerificationTextOutcome {
        repeated_tool_attempts.mark_verification_pending();
        if let Some(reason) = self.verification_execution_blocker(turn_modified_files) {
            return PendingVerificationTextOutcome::Block { reason };
        }
        // A tool-free answer is a completion attempt. Editing and inspection
        // never schedule checks; run only the registry's missing verifier here.
        if let Some(command) = self.try_harness_auto_verify(repeated_tool_attempts, turn_modified_files) {
            return PendingVerificationTextOutcome::AutoVerify { command };
        }
        PendingVerificationTextOutcome::Block {
            reason: self.tool_registry.unverified_completion_reason(),
        }
    }

    pub(super) fn verification_execution_blocker(&self, turn_modified_files: &BTreeSet<PathBuf>) -> Option<String> {
        if self.harness_state.recovery_is_tool_free() {
            return Some(
                "Verification is still pending: tools are disabled for recovery synthesis. No verifier was scheduled."
                    .to_string(),
            );
        }
        let budget_notice = self.harness_state.wall_clock_budget_exhaustion().map(
            crate::agent::runloop::unified::run_loop_context::ToolWallClockExhaustion::synthesis_directive_message,
        )?;
        let cause = crate::agent::runloop::unified::run_loop_context::budget_exhaustion_cause(&budget_notice)?;
        // Keep `{cause}.` first: budget classifiers match on that prefix.
        // Only claim unverified changes when the turn actually mutated files;
        // read-only turns must not report phantom edits.
        let middle = if turn_modified_files.is_empty() {
            "No edits were made this turn; no additional verifier was scheduled."
        } else {
            "Changes remain unverified; no additional verifier was scheduled."
        };
        Some(format!("{cause}. {middle} Resume with fresh execution budget and retain existing check evidence."))
    }

    /// Shared gate for harness-executed verification: kill-switch,
    /// never-passing escalation budget, per-turn one-shot, and a resolvable
    /// command must ALL pass, else `None` (caller falls back to cap
    /// accounting or the manual handoff). Pure decision — no side effects —
    /// so both the cap-exhaustion path and the completion-claim fast path
    /// share one fail-closed predicate.
    fn try_harness_auto_verify(
        &mut self,
        repeated_tool_attempts: &mut helpers::LoopTracker,
        turn_modified_files: &BTreeSet<PathBuf>,
    ) -> Option<String> {
        let max_failures = helpers::verification_max_consecutive_failures(self.vt_cfg.as_ref());
        if helpers::verification_auto_execute_enabled(self.vt_cfg.as_ref())
            && self.verification_execution_blocker(turn_modified_files).is_none()
            && self.session_stats.verification_consecutive_failures() < max_failures
            && repeated_tool_attempts.should_auto_execute_verifier()
        {
            let command = helpers::resolve_pending_verifier_command(
                self.vt_cfg.as_ref(),
                self.tool_registry,
                self.working_history,
            );
            return command.or_else(|| {
                repeated_tool_attempts
                    .pending_verifier_session_id
                    .as_ref()
                    .map(|_| "pending verifier".to_string())
            });
        }
        None
    }
}
