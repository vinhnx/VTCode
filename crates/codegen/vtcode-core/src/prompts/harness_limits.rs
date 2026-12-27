use crate::prompts::sections::{SectionBoundaryMode, remove_prompt_section, trim_trailing_newlines};
use std::fmt::Write as _;

/// Per-file-path read cap advertised in the system prompt. Must match
/// `guards::MAX_SAME_FILE_PATH_READ_CALLS` (pinned by
/// `read_guard.rs::advertised_per_path_read_cap_matches_enforcement`).
/// Reading the same file more than this many times in a turn triggers recovery.
const MAX_SAME_FILE_PATH_READS: usize = 6;

/// Keep prompt guidance aligned with the selected user-visible harness limits.
///
/// This operation is idempotent: existing `[Harness Limits]` sections are removed before
/// inserting the current values.
pub fn upsert_harness_limits_section(prompt: &mut String, max_tool_wall_clock_secs: u64, max_tool_retries: u32) {
    remove_prompt_section(prompt, "[Harness Limits]", SectionBoundaryMode::BracketOnly);
    trim_trailing_newlines(prompt);
    append_fresh_harness_limits_section(prompt, max_tool_wall_clock_secs, max_tool_retries);
}

/// Append limits to a fresh runtime prompt without removing user-authored sections.
pub fn append_fresh_harness_limits_section(prompt: &mut String, max_tool_wall_clock_secs: u64, max_tool_retries: u32) {
    let long_run_yield_ms = vtcode_utility_tool_specs::LONG_RUN_YIELD_THRESHOLD_MS;
    let max_tool_wall_clock_label = if max_tool_wall_clock_secs == 0 {
        "unlimited".to_string()
    } else {
        format!("{max_tool_wall_clock_secs} seconds")
    };

    // Advertise only limits the unified harness actually enforces. A small
    // unenforced global read-only budget made the model wrap up early on
    // legitimate wide exploration instead of using the churn-based recovery
    // policy; real, enforced limits stay here and in the trailing wall-clock
    // remainder line.
    let section = format!(
        "[Harness Limits]\n\
         - max_tool_wall_clock_secs: {max_tool_wall_clock_label} (per turn; run long builds with exec_command, then call write_stdin next_wait_args with action:\"wait\" verbatim)\n\
         - max_tool_retries: {max_tool_retries}\n\
         - max_same_file_path_reads: {MAX_SAME_FILE_PATH_READS} (per file path per turn; read a file once in full rather than paginating)\n\
         - long commands: set yield_time_ms above {long_run_yield_ms} on the initial run for a single-call long run (long-run ceiling applies), or reuse next_wait_args in write_stdin to block until exit or deadline"
    );

    if prompt.is_empty() {
        let _ = writeln!(prompt, "{section}");
    } else {
        let _ = writeln!(prompt, "\n{section}");
    }
}

/// Append the turn's remaining tool wall-clock budget as the final prompt
/// line. Callers pass the measured remainder (cap minus recorded tool
/// execution, explicit waits excluded); `None` renders nothing (unlimited
/// budget). The value changes between request iterations within a turn,
/// so it must ride at the very end of the system prompt: anywhere earlier
/// it would bust the provider prefix cache for every section after it.
pub fn append_tool_wall_clock_remaining(prompt: &mut String, remaining_tool_wall_clock_secs: Option<u64>) {
    if let Some(secs) = remaining_tool_wall_clock_secs {
        let _ = writeln!(prompt, "- tool_wall_clock_remaining_secs: {secs} (this turn)");
    }
}

#[cfg(test)]
mod tests {
    use super::{append_fresh_harness_limits_section, append_tool_wall_clock_remaining, upsert_harness_limits_section};

    #[test]
    fn fresh_harness_limits_preserve_matching_user_section() {
        let base = "User\n[Harness Limits]\nUser limit notes.\n## Active Tools\nKeep user guidance.\n";
        let mut prompt = base.to_string();
        append_fresh_harness_limits_section(&mut prompt, 90, 3);
        assert!(prompt.starts_with(base));
        assert_eq!(prompt.matches("[Harness Limits]").count(), 2);
        assert!(prompt.contains("- max_tool_wall_clock_secs: 90 seconds"));
        assert!(prompt.contains("- max_tool_retries: 3"));
    }

    #[test]
    fn upsert_harness_limits_adds_single_section() {
        let mut prompt = "Base prompt".to_string();

        upsert_harness_limits_section(&mut prompt, 180, 2);

        assert_eq!(prompt.matches("[Harness Limits]").count(), 1);
        assert!(prompt.contains("- max_tool_wall_clock_secs: 180"));
        assert!(prompt.contains("- max_tool_retries: 2"));
        assert!(prompt.contains("- max_same_file_path_reads: 6"));
        // The legacy LoopDetector's global read-only budget is not enforced by
        // the unified runloop; advertising it made the model stop early.
        assert!(!prompt.contains("max_readonly_tool_calls"));
        assert!(prompt.contains("single-call long run"));
        // The removed tool-call and tool-loop budgets must never re-enter the
        // shipped prompt surface.
        assert!(!prompt.contains("max_tool_calls_per_turn"));
        assert!(!prompt.contains("max_tool_loops"));
        assert!(!prompt.contains("tool-loop"));
        assert!(!prompt.contains("tool loop"));
    }

    #[test]
    fn upsert_harness_limits_replaces_existing_values() {
        let mut prompt =
            "Base prompt\n[Harness Limits]\n- max_tool_wall_clock_secs: 60\n- max_tool_retries: 1\n".to_string();

        upsert_harness_limits_section(&mut prompt, 240, 4);

        assert_eq!(prompt.matches("[Harness Limits]").count(), 1);
        assert!(prompt.contains("- max_tool_wall_clock_secs: 240"));
        assert!(prompt.contains("- max_tool_retries: 4"));
    }

    #[test]
    fn upsert_harness_limits_preserves_trailing_prompt_sections() {
        let mut prompt = "Base prompt\n[Harness Limits]\n- max_tool_wall_clock_secs: 60\n- max_tool_retries: 1\n[Additional Context]\nKeep this section".to_string();

        upsert_harness_limits_section(&mut prompt, 90, 3);

        assert_eq!(prompt.matches("[Harness Limits]").count(), 1);
        assert!(prompt.contains("[Additional Context]\nKeep this section"));
        assert!(prompt.contains("- max_tool_retries: 3"));
        assert!(prompt.contains("- max_same_file_path_reads: 6"));
    }

    #[test]
    fn upsert_harness_limits_replaces_indented_section_header() {
        let mut prompt =
            "Base prompt\n  [Harness Limits]\n- max_tool_wall_clock_secs: 1\n- max_tool_retries: 1\n".to_string();

        upsert_harness_limits_section(&mut prompt, 30, 2);

        assert_eq!(prompt.matches("[Harness Limits]").count(), 1);
        assert!(prompt.contains("- max_tool_wall_clock_secs: 30"));
    }

    #[test]
    fn upsert_harness_limits_removes_duplicate_sections() {
        let mut prompt = "Base prompt\n[Harness Limits]\n- max_tool_wall_clock_secs: 10\n- max_tool_retries: 1\n[Other]\nkeep\n[Harness Limits]\n- max_tool_wall_clock_secs: 20\n- max_tool_retries: 2\n".to_string();

        upsert_harness_limits_section(&mut prompt, 70, 3);

        assert_eq!(prompt.matches("[Harness Limits]").count(), 1);
        assert!(prompt.contains("- max_tool_wall_clock_secs: 70"));
        assert!(prompt.contains("[Other]\nkeep"));
    }

    #[test]
    fn tool_wall_clock_remaining_rides_last_and_only_when_capped() {
        // The static limits section stays byte-stable within a turn; the
        // volatile remainder is a separate trailing line so it cannot bust
        // the cached prefix for the sections that follow the limits.
        let mut prompt = "Base prompt".to_string();
        append_fresh_harness_limits_section(&mut prompt, 600, 2);
        assert!(!prompt.contains("tool_wall_clock_remaining_secs"));
        append_tool_wall_clock_remaining(&mut prompt, Some(437));
        assert!(prompt.ends_with("- tool_wall_clock_remaining_secs: 437 (this turn)\n"));

        let mut exhausted = "Base prompt".to_string();
        append_tool_wall_clock_remaining(&mut exhausted, Some(0));
        assert!(exhausted.ends_with("- tool_wall_clock_remaining_secs: 0 (this turn)\n"));

        let mut unlimited = "Base prompt".to_string();
        append_tool_wall_clock_remaining(&mut unlimited, None);
        assert_eq!(unlimited, "Base prompt");
    }

    #[test]
    fn upsert_harness_limits_renders_unlimited_wall_clock() {
        let mut prompt = "Base prompt".to_string();

        upsert_harness_limits_section(&mut prompt, 0, 2);

        assert!(prompt.contains("- max_tool_wall_clock_secs: unlimited"));
        assert!(prompt.contains("write_stdin next_wait_args"));
    }
}
