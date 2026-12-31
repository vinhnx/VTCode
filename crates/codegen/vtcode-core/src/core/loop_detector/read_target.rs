//! Same-target repetitive-read detection for [`super::LoopDetector`].

use super::{
    HARD_LIMIT_MULTIPLIER, HARD_STOP_PREFIX, LoopDetector, MAX_SIMILAR_READ_TARGET_CALLS,
    MAX_SIMILAR_READ_TARGET_VARIANTS, READ_PAUSE_PREFIX, base_tool_name, is_command_tool_name,
};
use crate::config::constants::tools;
use hashbrown::HashSet;

impl LoopDetector {
    pub(super) fn detect_repetitive_read_target(&mut self, tool_name: &str) -> Option<String> {
        let base_name = base_tool_name(tool_name);
        // The current call's record was already pushed into `recent_calls` with
        // `read_target` populated by `read_target_for_tool_call` (which now
        // handles `file_operation` with `action: "read"` and command tools with
        // `__read__:path` normalization). Use that field as the authoritative
        // indicator instead of checking for a `::read` suffix.
        let current_has_read_target = self.recent_calls.back().is_some_and(|r| r.read_target.is_some());
        let is_read_tool = base_name == tools::READ_FILE
            || (base_name == tools::UNIFIED_FILE && current_has_read_target)
            || (is_command_tool_name(base_name) && current_has_read_target);
        if !is_read_tool {
            return None;
        }

        // Find the current read target from the most recent read_tool call,
        // not just the last call (which might be a grep with no read_target).
        let current_target = self
            .recent_calls
            .iter()
            .rev()
            .find(|record| record.read_target.is_some())
            .and_then(|record| record.read_target.as_deref())?;

        // Count read_file calls on the same target in recent history, skipping over
        // other read-only tools (grep, list, search) that don't reset the streak.
        // Command tools with a read_target (e.g. `cat file`) are counted as reads.
        // Only mutating tools (write, edit, patch) and non-read commands break the streak.
        let mut same_target_streak = 0usize;
        let mut variants = HashSet::new();
        let latest_hash = self.recent_calls.back().map(|record| record.args_hash);
        let mut latest_repeats = 0usize;
        for record in self.recent_calls.iter().rev() {
            let rec_base = base_tool_name(&record.tool_name);
            let rec_has_read_target = record.read_target.is_some();
            let rec_is_read_tool = rec_base == tools::READ_FILE
                || (rec_base == tools::UNIFIED_FILE && rec_has_read_target)
                || (is_command_tool_name(rec_base) && rec_has_read_target);
            // Command tools without a read_target are mutating (e.g., `cargo check`),
            // except classified read-only verifications, which neither break
            // nor extend the same-target streak (matches the navigation path).
            let rec_is_mutating = !record.is_verification
                && (matches!(rec_base, tools::WRITE_FILE | tools::CREATE_FILE | tools::EDIT_FILE | tools::APPLY_PATCH)
                    || (is_command_tool_name(rec_base) && !rec_has_read_target));

            if rec_is_mutating {
                break;
            }

            if rec_is_read_tool && record.read_target.as_deref() == Some(current_target) {
                same_target_streak += 1;
                variants.insert(record.args_hash);
                latest_repeats += usize::from(Some(record.args_hash) == latest_hash);
            }
        }

        if same_target_streak >= MAX_SIMILAR_READ_TARGET_CALLS && variants.len() <= MAX_SIMILAR_READ_TARGET_VARIANTS {
            let current_target = current_target.to_owned();
            // A slice not read before returns something new, so let it run.
            if self.reads_can_pause() && latest_repeats < 2 {
                return None;
            }
            if self.pause_read() {
                self.forget_latest_call(tool_name);
                return Some(format!(
                    "{READ_PAUSE_PREFIX} {same_target_streak} reads of '{current_target}' in a row returned nearly \
                     the same content, so this call did not run. The earlier results are already in the \
                     conversation. Use them, or read a different file or range."
                ));
            }
            let hard_limit = self.get_limit_for_tool(tool_name).saturating_mul(HARD_LIMIT_MULTIPLIER);
            self.tool_counts.insert(tool_name.to_string(), hard_limit);
            // A read-only agent has no `exec_command` to point at.
            let truncated_read_hint = if self.is_read_only_agent {
                "use the exact continuation range".to_string()
            } else {
                format!(
                    "use `exec_command.cmd` with `cat {current_target}` for full content, or use the exact continuation \
                     range"
                )
            };
            return Some(format!(
                "{HARD_STOP_PREFIX} repeated '{}' calls for '{}' with minimal argument variation \
                 ({}-call streak, {} variants), so further calls to it are blocked. The earlier reads of this \
                 file are already in the conversation and likely hold what you need. If a read was truncated, \
                 {}.",
                tool_name,
                current_target,
                same_target_streak,
                variants.len(),
                truncated_read_hint
            ));
        }

        None
    }
}
