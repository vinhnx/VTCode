//! Read-only view of finished checks, for reviewers of the final code.

use super::ToolRegistry;

impl ToolRegistry {
    /// Checks that finished after the last code change, with their exit codes.
    pub(crate) fn current_completion_verifier_results(&self) -> Vec<(String, i64)> {
        let state = self.harness_context.completion_verification.lock();
        state
            .evidence
            .iter()
            .filter(|entry| entry.generation == state.generation)
            .filter_map(|entry| Some((entry.command.clone(), entry.exit_code?)))
            .collect()
    }
}
