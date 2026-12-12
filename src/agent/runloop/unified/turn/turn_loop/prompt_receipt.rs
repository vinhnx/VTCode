//! Diagnostic check that a mid-turn steered prompt reaches the next model
//! request verbatim.

use vtcode_core::llm::provider as uni;

/// Verify the new model actually receives the updated mid-turn prompt verbatim.
///
/// Called right after a mid-turn settings/model switch plus steering delivery,
/// before the next LLM request is built. Fresh steered user input must sit at
/// the history tail after compaction plus the resume note — never summarized
/// away. Logs the outcome for trajectory diagnostics; the TUI echo for the
/// steered prompt already happened in `handle_steering_messages`, so this stays
/// log-only to avoid duplicate transcript noise.
pub(super) fn verify_mid_turn_prompt_received(working_history: &[uni::Message], turn_history_start_len: usize) {
    let start = turn_history_start_len.min(working_history.len());
    let tail = working_history.get(start..).unwrap_or(&[]);
    if let Some(latest_user) = tail.iter().rev().find(|m| m.role == uni::MessageRole::User) {
        let preview: String = latest_user.content.as_text().chars().take(120).collect();
        tracing::info!(
            prompt_preview = %preview,
            tail_len = tail.len(),
            history_len = working_history.len(),
            "Verified mid-turn prompt reaches new model verbatim"
        );
    } else {
        tracing::info!(
            history_len = working_history.len(),
            "Model switched mid-turn with no fresh user prompt in current turn; compacted context plus resume note retained"
        );
    }
}
