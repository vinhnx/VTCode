//! Tool policy management system
//!
//! This module manages user preferences for tool usage, storing choices in
//! the canonical user config directory's `tool-policy.json` to minimize repeated prompts while maintaining
//! user control overwhich tools the agent can use.

use indexmap::IndexSet;
use regex::Regex;
use std::sync::{Arc, Mutex};

use crate::config::constants::tools;

pub use crate::config::core::tools::ToolPolicy;

mod alternative;
mod manager;
mod mcp;
mod model;
mod shell_approval;

pub use self::alternative::{
    AlternativeArgsPolicy, AlternativeDefaultPolicy, AlternativeToolPolicy, AlternativeToolPolicyConfig,
};

pub use self::manager::ToolPolicyManager;
pub use self::mcp::{McpPolicyStore, McpProviderPolicy};
pub use self::model::{
    APPROVAL_CACHE_MAX_ENTRIES, APPROVAL_CACHE_TTL_SECS, ApprovalCacheConfig, ApprovalCacheEntry, ApprovalCacheKind,
    PermissionPromptHandler, ToolConstraints, ToolExecutionDecision, ToolPolicyConfig, epoch_secs_now,
};
pub use self::shell_approval::{
    DEFAULT_APPROVAL_SCOPE_SIGNATURE, KNOWN_MUTATING_COMMANDS, MUTATING_OPTION_HINTS, SHELL_APPROVAL_SCOPE_MARKER,
    command_looks_like_readonly_path_query, is_probable_workspace_path, shell_command_words_match_prefix,
    shell_program_basename, split_shell_approval_entry, strip_default_approval_scope,
};

type CompiledApprovalRegexes = Arc<Vec<Regex>>;

/// Memoized compiled approval regexes, keyed by the exact pattern list.
///
/// Cache hits share the compiled allocation instead of deep-cloning every
/// `Regex` on each approval-policy check.
#[derive(Default)]
struct ApprovalRegexCache {
    cached: Mutex<Option<(IndexSet<String>, CompiledApprovalRegexes)>>,
}

impl ApprovalRegexCache {
    fn regexes(&self, patterns: &IndexSet<String>) -> CompiledApprovalRegexes {
        let mut cache = self.cached.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*cache {
            Some((cached_patterns, regexes)) if cached_patterns == patterns => Arc::clone(regexes),
            _ => {
                let regexes = Arc::new(patterns.iter().filter_map(|pattern| Regex::new(pattern).ok()).collect());
                *cache = Some((patterns.clone(), Arc::clone(&regexes)));
                regexes
            }
        }
    }
}

static APPROVAL_REGEX_CACHE: ApprovalRegexCache = ApprovalRegexCache { cached: Mutex::new(None) };

const AUTO_ALLOW_TOOLS: &[&str] = &[
    tools::START_PLANNING,
    tools::TASK_TRACKER,
    tools::MATRIX,
    tools::RECORD_DECISION,
    // Posting to the user's own conversation needs no approval.
    tools::MESSAGE_USER,
    // Read-only goal snapshot; prompting for it only added approval latency.
    tools::GET_GOAL,
    tools::READ_FILE,
    // This tool dispatches to the interactive front-end wizard. Asking the
    // user is safe and must not be intercepted by a second permission prompt.
    tools::REQUEST_USER_INPUT,
    // Whitelist the core execution tool itself; individual shell commands remain
    // gated by command/sandbox approval policy.
    tools::UNIFIED_EXEC,
    // Internal PTY helpers used by tests and internal workflows.
    tools::RUN_PTY_CMD,
    tools::CREATE_PTY_SESSION,
    tools::LIST_PTY_SESSIONS,
    tools::SEND_PTY_INPUT,
    tools::CLOSE_PTY_SESSION,
    "cargo_check",
    "cargo_test",
    "git_status",
    "git_diff",
    "git_log",
];

#[cfg(test)]
mod tests;
