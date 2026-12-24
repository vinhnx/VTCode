/// Centralized error messages for tool operations.
///
/// This module provides consistent, reusable error messages across tool
/// implementations to ensure uniformity in user-facing error reporting.
///
/// Only actively-used message groups are retained. Submodules that were
/// defined but never referenced by tool implementations have been removed.
pub mod agent_execution {
    /// Marker used when planning workflow blocks a mutating tool call.
    pub const PLANNING_DENIED_CONTEXT: &str = "tool denied by planning workflow";
    /// Prefix for loop detection failures. Classify a failure with
    /// [`is_loop_detection_block_message`], which matches the whole generated
    /// shape, rather than searching for this prefix inside arbitrary text.
    pub const LOOP_DETECTION_PREFIX: &str = "Loop detection";
    const LOOP_BLOCK_TOOL_OPEN: &str = ": Tool '";
    const LOOP_BLOCK_CALLED: &str = "' has been called ";
    const LOOP_BLOCK_BLOCKED: &str = " times with identical parameters and is now blocked.";
    /// Canonical line stating the consequence of a loop detection block.
    pub const LOOP_RETRY_BLOCKED_LINE: &str =
        "The call was not executed, and repeating it with the same parameters will be blocked again.";

    /// Build the canonical Planning workflow denial message.
    pub fn planning_workflow_denial_message(tool_name: &str) -> String {
        planning_workflow_denial_message_with_detail(tool_name, None)
    }

    /// Planning denial naming the rejected shell segment, so the model fixes
    /// the actual cause instead of guessing (an unquoted glob read as
    /// "redirections are blocked", session 20261023T163309Z).
    pub fn planning_workflow_denial_message_with_detail(tool_name: &str, rejected: Option<&str>) -> String {
        let rejected = rejected.map(|detail| format!("Rejected: {detail}\n\n")).unwrap_or_default();
        format!(
            "Tool '{tool_name}' execution failed: tool denied by planning workflow\n\n{rejected}\
             This call is not a recognized read-only planning action, so it is blocked during planning.\n\n\
             Available during planning:\n\
             - Read files: exec_command with readonly shell inspection commands such as sed, rg, ls, find, and git show\n\
             - Run recognized commands: cargo check, cargo nextest run, git status, command -v, ls, grep, find, diff\n\
             - Search code: exec_command with rg or other readonly search commands\n\
             - Use task_tracker\n\n\
             Planning shell shapes: batch reads with `&&`, `;`, or `||` chains and `|` pipes where every segment is a recognized readonly command; `2>&1` and `2>/dev/null` stderr plumbing is allowed. Output redirections (`>`, `>>`, `<`), background `&`, and unquoted `*` globs or other expansions are not recognized. Prefer `rg --files src | rg '\\.md$'` over `ls */*.md`.\n\n\
             To start implementation:\n\
             1. Wait for the user to review and approve the plan in the UI\n\
             2. After approval, use apply_patch for file edits\n\n\
             Fallback if automatic planning handoff keeps failing: type `implement` to present the plan again."
        )
    }

    /// Refusal for a command call in an inspection-only session such as
    /// `vtcode review`. Names the cause and the shapes that do work.
    pub fn inspection_denial_message(tool_name: &str, reason: &str) -> String {
        format!(
            "Tool '{tool_name}' was not run: this session allows read-only inspection only, and {reason}.\n\n\
             Allowed: `git diff`, `git show`, `git log`, `git status`, `gh pr view`, `gh pr diff`, `rg`, `ls`, `cat`, \
             `head`, `tail`, and `sed -n`, joined with `|`, `&&`, `;`, or `||`. Name programs without a path or an \
             environment prefix. Builds, tests, and file changes are not available. Do not repeat this call."
        )
    }

    /// Build the canonical loop-detection block message.
    pub fn loop_detection_block_message(tool_name: &str, repeat_count: u64, original_error: Option<&str>) -> String {
        let mut message = format!(
            "{LOOP_DETECTION_PREFIX}{LOOP_BLOCK_TOOL_OPEN}{tool_name}{LOOP_BLOCK_CALLED}{repeat_count}{LOOP_BLOCK_BLOCKED}\n\n\
             {LOOP_RETRY_BLOCKED_LINE}\n\n\
             If you need the result from this tool:\n\
             1. Check if you already have the result from a previous successful call in your conversation history\n\
             2. If not available, use a different approach or modify your request"
        );

        if let Some(error) = original_error {
            message.push_str("\n\nOriginal error: ");
            message.push_str(error);
        }

        message
    }

    /// Whether `message` is a block message built by
    /// [`loop_detection_block_message`]: it must start with the exact
    /// generated opening, `Loop detection: Tool '<name>' has been called <n>
    /// times with identical parameters and is now blocked.`, so tool stderr
    /// or prose that merely mentions loop detection is not classified.
    pub fn is_loop_detection_block_message(message: &str) -> bool {
        let Some(rest) = message
            .strip_prefix(LOOP_DETECTION_PREFIX)
            .and_then(|rest| rest.strip_prefix(LOOP_BLOCK_TOOL_OPEN))
        else {
            return false;
        };
        let Some((tool_name, rest)) = rest.split_once(LOOP_BLOCK_CALLED) else {
            return false;
        };
        let count_len = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        !tool_name.is_empty() && count_len > 0 && rest[count_len..].starts_with(LOOP_BLOCK_BLOCKED)
    }

    /// Check whether an error string corresponds to planning workflow denial.
    pub fn is_planning_active_denial(error: &str) -> bool {
        error.contains(PLANNING_DENIED_CONTEXT)
    }

    /// Recovery guidance for policy rejection, distinct from malformed JSON.
    pub fn preflight_policy_correction(error: &str) -> Option<&'static str> {
        if is_planning_active_denial(error) {
            return Some(
                "Planning permits only recognized read-only command shapes. Do not retry the same denied command. Use sed, rg, git show, or command -v for inspection; defer unknown scripts until plan approval. This denial does not establish that the script itself mutates files.",
            );
        }
        let lowered = error.to_ascii_lowercase();
        if lowered.contains("command security check failed") || lowered.contains("command injection pattern detected") {
            // Backticks inside double quotes still substitute in the shell, so
            // a grep for a literal fence (`grep -n "```mermaid"`) is a genuine
            // rejection, not a false positive. Name the quoting fix directly;
            // the generic correction otherwise leaves the model guessing.
            if lowered.contains("backtick") {
                return Some(
                    "The shell command was rejected by security policy, not JSON validation. Do not retry it unchanged or bypass the policy. Backticks inside double quotes still run as command substitution: rewrite the pattern with single quotes (for example grep -n '```mermaid'), use a literal command without dynamic expansion, or an approved dedicated tool; report the blocker if no permitted form satisfies the task.",
                );
            }
            return Some(
                "The shell command was rejected by security policy, not JSON validation. Do not retry it unchanged or bypass the policy. Use a simpler literal command without dynamic expansion, or an approved dedicated tool; report the blocker if no permitted form satisfies the task.",
            );
        }
        None
    }
}

/// Skill management error messages
pub mod skill_ops {

    /// Build a formatted "skill not found" error message.
    pub fn skill_not_found_error(name: &str) -> anyhow::Error {
        anyhow::anyhow!("Skill '{name}' not found")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn internal_unified_tool_name(suffix: &str) -> String {
        format!("unified_{suffix}")
    }

    #[test]
    fn test_agent_execution_message_helpers() {
        let planning_msg = agent_execution::planning_workflow_denial_message("write_file");
        assert!(agent_execution::is_planning_active_denial(&planning_msg));
        assert!(planning_msg.contains("blocked during planning"));
        assert!(planning_msg.contains("cargo check"));
        assert!(planning_msg.contains("exec_command"));
        assert!(planning_msg.contains("apply_patch"));
        assert!(planning_msg.contains("Planning shell shapes"));
        assert!(planning_msg.contains("rg --files"));
        // The shapes line must match the readonly classifier: `;`, `||`,
        // and `2>&1` are admitted, so the message must teach batching with
        // them instead of banning them (session-vtcode-20261111T131103Z:
        // the old wording pushed single-command calls and burned the
        // 61-loop planning budget on micro-reads).
        assert!(planning_msg.contains("batch reads with `&&`, `;`, or `||`"));
        assert!(planning_msg.contains("`2>&1` and `2>/dev/null` stderr plumbing is allowed"));
        assert!(!planning_msg.contains(&internal_unified_tool_name("file")));
        assert!(!planning_msg.contains(&internal_unified_tool_name("exec")));
        assert!(!planning_msg.contains(&internal_unified_tool_name("search")));
        assert!(!planning_msg.contains(&format!("/{}", "mode")));
        assert!(!planning_msg.contains("DO NOT retry this tool or use /plan off"));

        let loop_msg = agent_execution::loop_detection_block_message("read_file", 3, Some("base error"));
        assert!(loop_msg.starts_with(agent_execution::LOOP_DETECTION_PREFIX));
        assert!(loop_msg.contains(agent_execution::LOOP_RETRY_BLOCKED_LINE));
        assert!(loop_msg.contains("Original error: base error"));
        assert!(agent_execution::is_loop_detection_block_message(&loop_msg));
    }

    #[test]
    fn backtick_rejection_names_the_single_quote_remedy() {
        use agent_execution::preflight_policy_correction;

        // Session 20261202T043557Z: `grep -n "```mermaid"` is a genuine
        // rejection (backticks substitute inside double quotes), so the
        // correction must name the quoting fix instead of the generic remedy.
        let backtick =
            preflight_policy_correction("Command security check failed: Command injection pattern detected: backtick command substitution at byte 18; rewrite without dynamic expansion")
                .expect("backtick rejection is a policy correction");
        assert!(backtick.contains("Do not retry it unchanged"), "{backtick}");
        assert!(backtick.contains("single quotes"), "{backtick}");

        // Asymmetric boundary: `$()` and non-security errors keep their
        // existing routing.
        let dollar = preflight_policy_correction(
            "Command security check failed: Command injection pattern detected: '$(' command substitution at byte 5",
        )
        .expect("dollar-paren rejection is a policy correction");
        assert!(dollar.contains("simpler literal command"), "{dollar}");
        assert!(!dollar.contains("single quotes"), "{dollar}");
        assert!(preflight_policy_correction("Missing required argument: cmd").is_none());
    }

    #[test]
    fn loop_detection_classification_ignores_prose_mentions() {
        use agent_execution::is_loop_detection_block_message;

        let generated = agent_execution::loop_detection_block_message("mcp::fs::read", 12, None);
        assert!(is_loop_detection_block_message(&generated));

        for message in [
            "warning: loop detection disabled for this target",
            "Loop detection is off; running tests",
            "stderr: Loop detection: Tool 'x' has been called 3 times with identical parameters and is now blocked.",
            "Loop detection: Tool 'x' has been called many times with identical parameters and is now blocked.",
            "Loop detection: Tool '' has been called 3 times with identical parameters and is now blocked.",
            "LOOP DETECTION: Tool 'x' has been called 3 times with identical parameters and is now blocked.",
        ] {
            assert!(!is_loop_detection_block_message(message), "{message:?}");
        }
    }
}
