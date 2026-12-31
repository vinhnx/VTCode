//! Signals that separate progress from repetition for [`super::LoopDetector`]:
//! edits that landed, and pauses that stop reading without ending the run.

use super::normalization::{base_tool_name, is_write_tool_name};
use super::{HARD_LIMIT_MULTIPLIER, HARD_STOP_PREFIX, LoopDetector, is_read_tool_name};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Prefix of a message for a read-only call that must not run while the run
/// itself continues. Only a caller that opted in with
/// [`LoopDetector::enable_read_pause`] receives it.
pub(crate) const READ_PAUSE_PREFIX: &str = "Reading paused:";

/// Model responses that may run into a pause before it becomes a hard stop.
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
    /// Responses since the last edit or command that ran into a pause.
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
    /// Pause reading at the navigation limit and at the total read-only budget
    /// instead of ending the run, and let new edits refill that budget. The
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

    /// Whether reads may pause: the caller opted in and the agent has an action
    /// that lifts the pause. Subagents keep their fixed exploration budget.
    pub(super) fn reads_can_pause(&self) -> bool {
        self.read_pause.enabled && !self.is_subagent && !self.is_read_only_agent
    }

    /// Record that an edit changed files. A change not made before is progress:
    /// it stops counting toward the edit limit and, where reads can pause,
    /// refills the read budget. Repeating one, as in undo and redo cycles,
    /// still counts.
    pub(crate) fn record_edit_progress(&mut self, tool_name: &str, args: &serde_json::Value) {
        let exact_hash = hash_exact_call(tool_name, args);
        if !is_write_tool_name(tool_name) || !self.landed_edits.insert(exact_hash) {
            return;
        }
        if let Some(record) = self
            .recent_calls
            .iter_mut()
            .rev()
            .find(|record| record.exact_hash == exact_hash)
        {
            record.made_progress = true;
        }
        if self.reads_can_pause() {
            self.refill_read_budget();
        }
    }

    /// Start read accounting afresh. Counts under an operator limit are kept,
    /// because those limits are totals.
    fn refill_read_budget(&mut self) {
        self.total_readonly_calls = 0;
        self.readonly_budget_warned = false;
        self.read_pause.lift();
        let custom_limits = &self.custom_limits;
        self.tool_counts.retain(|name, _| {
            let base_name = base_tool_name(name);
            !is_read_tool_name(base_name)
                || custom_limits.contains_key(name.as_str())
                || custom_limits.contains_key(base_name)
        });
    }

    /// Whether a read at a limit is answered with a pause. `false` means the
    /// limit must stop the run: reads cannot pause, or the agent kept reading
    /// through [`MAX_PAUSED_RESPONSES`] responses.
    pub(super) fn pause_read(&mut self) -> bool {
        if !self.reads_can_pause() {
            return false;
        }
        if !self.read_pause.paused_this_response {
            self.read_pause.paused_this_response = true;
            self.read_pause.paused_responses += 1;
        }
        self.read_pause.paused_responses < MAX_PAUSED_RESPONSES
    }

    /// Take the latest call back out of the history. It does not run, so it
    /// must not count as a repeat of itself.
    pub(super) fn forget_latest_call(&mut self, tool_name: &str) {
        self.recent_calls.pop_back();
        if let Some(count) = self.tool_counts.get_mut(tool_name) {
            *count = count.saturating_sub(1);
        }
    }

    /// [`Self::pause_read`] for a read that is already counted. A paused call
    /// must not spend the read-only budget either.
    fn try_pause_read(&mut self, tool_name: &str) -> bool {
        if !self.pause_read() {
            return false;
        }
        self.forget_latest_call(tool_name);
        self.total_readonly_calls = self.total_readonly_calls.saturating_sub(1);
        true
    }

    /// Message for a call at the total read-only budget: a pause for a read
    /// while the agent may still act on it, otherwise the hard stop.
    pub(super) fn read_budget_message(&mut self, tool_name: &str, is_readonly: bool) -> String {
        let budget = self.effective_readonly_budget();
        if is_readonly && self.try_pause_read(tool_name) {
            return format!(
                "{READ_PAUSE_PREFIX} the read-only budget of {budget} calls since the last new edit is used up, so \
                 this call did not run. Edits and commands still run. Make the edit that the results already in the \
                 conversation support; reading works again after that. If the task needs no change, write the \
                 final answer now."
            );
        }
        let hard_limit = self.get_limit_for_tool(tool_name).saturating_mul(HARD_LIMIT_MULTIPLIER);
        self.tool_counts.insert(tool_name.to_string(), hard_limit);
        format!(
            "{HARD_STOP_PREFIX} the global read-only budget is exhausted ({} total read-only calls, limit: {budget}), \
             so every further tool call this turn is blocked, including edits and commands. Write the final \
             answer from the results already in the conversation.",
            self.total_readonly_calls
        )
    }

    /// Message for a read-only call at the navigation limit: a pause while the
    /// agent may still act on it, otherwise the hard stop.
    pub(super) fn navigation_limit_message(&mut self, tool_name: &str) -> String {
        let streak = self.readonly_streak;
        if self.try_pause_read(tool_name) {
            return format!(
                "{READ_PAUSE_PREFIX} {streak} consecutive read-only calls without an edit or command, so \
                 this call did not run. Make the edit or run the command that the results already in the \
                 conversation support; reading works again after that. If the task needs no change, write \
                 the final answer now."
            );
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
