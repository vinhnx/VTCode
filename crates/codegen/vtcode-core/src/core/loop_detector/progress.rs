//! Signals that separate progress from repetition for [`super::LoopDetector`]:
//! edits that landed, and pauses that stop reading without ending the run.

use super::normalization::is_write_tool_name;
use super::{HARD_LIMIT_MULTIPLIER, HARD_STOP_PREFIX, LoopDetector};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Prefix of a message for a read-only call that must not run while the run
/// itself continues. Only a caller that opted in with
/// [`LoopDetector::enable_read_pause`] receives it.
pub(crate) const READ_PAUSE_PREFIX: &str = "Reading paused:";

/// Model responses that may run into the pause before it becomes a hard stop.
const MAX_PAUSED_RESPONSES: usize = 3;

/// Hash of the exact call, keeping edit content that
/// `hash_normalized_args` drops.
pub(super) fn hash_exact_call(tool_name: &str, args: &serde_json::Value) -> u64 {
    let mut hasher = DefaultHasher::new();
    tool_name.hash(&mut hasher);
    if let Ok(bytes) = serde_json::to_vec(args) {
        bytes.hash(&mut hasher);
    } else {
        args.to_string().hash(&mut hasher);
    }
    hasher.finish()
}

/// Where an agent stands with the read pause.
#[derive(Debug, Default)]
pub(super) struct ReadPause {
    pub(super) enabled: bool,
    /// Responses since the last edit or command that ran into the pause.
    paused_responses: usize,
    paused_this_response: bool,
}

impl ReadPause {
    pub(super) fn lift(&mut self) {
        self.paused_responses = 0;
        self.paused_this_response = false;
    }
}

impl LoopDetector {
    /// Pause reading at the navigation limit instead of ending the run. The
    /// caller must skip calls answered with [`READ_PAUSE_PREFIX`] and call
    /// [`Self::begin_response`] before each response's tool calls.
    pub(crate) fn enable_read_pause(&mut self) {
        self.read_pause.enabled = true;
    }

    /// Start a new model response. Reads sent together count as one attempt,
    /// because the model could not yet have seen the pause.
    pub(crate) fn begin_response(&mut self) {
        self.read_pause.paused_this_response = false;
    }

    /// Record that an edit changed files. A change not made before is progress
    /// and stops counting toward the edit limit; repeating one, as in undo and
    /// redo cycles, still counts.
    pub(crate) fn record_edit_progress(&mut self, tool_name: &str, args: &serde_json::Value) {
        let exact_hash = hash_exact_call(tool_name, args);
        if is_write_tool_name(tool_name)
            && self.landed_edits.insert(exact_hash)
            && let Some(record) = self
                .recent_calls
                .iter_mut()
                .rev()
                .find(|record| record.exact_hash == exact_hash)
        {
            record.made_progress = true;
        }
    }

    /// Message for a read-only call at the navigation limit: a pause while the
    /// agent may still act on it, otherwise the hard stop.
    pub(super) fn navigation_limit_message(&mut self, tool_name: &str) -> String {
        let streak = self.readonly_streak;
        if self.read_pause.enabled && !self.is_subagent {
            if !self.read_pause.paused_this_response {
                self.read_pause.paused_this_response = true;
                self.read_pause.paused_responses += 1;
            }
            if self.read_pause.paused_responses < MAX_PAUSED_RESPONSES {
                // The call does not run, so it must not count as a repeat of
                // itself or spend the read-only budget.
                self.recent_calls.pop_back();
                if let Some(count) = self.tool_counts.get_mut(tool_name) {
                    *count = count.saturating_sub(1);
                }
                self.total_readonly_calls = self.total_readonly_calls.saturating_sub(1);
                return format!(
                    "{READ_PAUSE_PREFIX} {streak} consecutive read-only calls without an edit or command, so \
                     this call did not run. Make the edit or run the command that the results already in the \
                     conversation support; reading works again after that. If the task needs no change, write \
                     the final answer now."
                );
            }
        }
        let hard_limit = self.get_limit_for_tool(tool_name).saturating_mul(HARD_LIMIT_MULTIPLIER);
        self.tool_counts.insert(tool_name.to_string(), hard_limit);
        format!(
            "{HARD_STOP_PREFIX} {streak} consecutive read-only calls without an edit or command, \
             so further read-only calls are blocked. Write the final answer from the results already in \
             the conversation."
        )
    }
}
