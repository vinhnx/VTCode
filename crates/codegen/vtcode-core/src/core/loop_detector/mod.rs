//! Loop detection for agent operations
//!
//! Detects when the agent is stuck in repetitive patterns and suggests intervention.
//! The unified interactive VT Code runloop applies its own richer turn-local
//! recovery policy; this detector remains the generic safeguard for legacy or
//! non-unified autonomous execution paths.
//!
//! Structure:
//! - `mod.rs` — the `LoopDetector` state machine: budgets, streak tracking,
//!   identical-call enforcement, pattern detection, and the public API.
//! - `normalization` — pure helper functions: tool classification, argument
//!   hashing/normalization, and read-target extraction. Kept separate so the
//!   detector state and the normalization logic are independently testable.
//! - `progress` — edits that landed and read pauses, which keep a working run
//!   going.
//! - `read_target` — same-target repetitive-read streak detection.

use crate::config::constants::{defaults, tools};
use hashbrown::{HashMap, HashSet};
use std::collections::VecDeque;
use std::time::Instant;

mod normalization;
mod progress;
mod read_target;
use self::normalization::*;
pub(crate) use self::progress::READ_PAUSE_PREFIX;
use self::progress::{ReadPause, hash_exact_call};

// Separate limits for different operation types to reduce false positives
const MAX_READONLY_TOOL_CALLS: usize = 10; // read_file, grep_file, list_files
const MAX_WRITE_TOOL_CALLS: usize = 3; // write_file, edit_file, apply_patch
const MAX_COMMAND_TOOL_CALLS: usize = 8; // shell, command_session (raised: verification commands are legitimate)
const MAX_OTHER_TOOL_CALLS: usize = 3; // Other tools (default)
const DETECTION_WINDOW: usize = 20; // Raised from 10 to catch cross-batch duplicates
const HARD_LIMIT_MULTIPLIER: usize = 2; // Hard stop at 2x soft limit
const MAX_SIMILAR_READ_TARGET_CALLS: usize = 4;
const MAX_SIMILAR_READ_TARGET_VARIANTS: usize = 3;

/// Sliding-window repeat threshold per Equation 18.15.
/// When the same (tool, normalized_args) hash appears more than this many
/// times within the detection window, a loop warning is emitted.
const SLIDING_WINDOW_MAX_REPEATS: usize = 3;

/// Global hard limit on total read-only tool calls across ALL read-only tools.
/// Prevents the agent from alternating between different read-only tools to
/// evade per-tool limits. When exhausted, reading pauses until a new edit
/// refills it, or the run stops for agents whose reads cannot pause.
///
/// Legacy-path only: the unified runloop uses churn-based recovery instead of
/// feeding this detector, so `prompts::harness_limits` does not advertise this
/// budget (a too-small advertised cap makes capable models stop early).
pub(crate) const MAX_TOTAL_READONLY_CALLS: usize = 30;

/// Subagent-specific read-only budget. Subagents should do focused work and
/// need less exploration headroom than the main agent.
///
/// Also referenced by `subagents::config` to state the budget in writable
/// child instructions; config imports this const, so there is no second copy.
pub(crate) const SUBAGENT_MAX_TOTAL_READONLY_CALLS: usize = 20;

/// Navigation streak thresholds -- warning and hard stop.
/// Subagents get tighter limits to force earlier synthesis.
const NAVIGATION_WARNING_STREAK: usize = 4;
const NAVIGATION_HARD_STOP_STREAK: usize = 7;
const SUBAGENT_NAVIGATION_WARNING_STREAK: usize = 3;
pub(crate) const SUBAGENT_NAVIGATION_HARD_STOP_STREAK: usize = 5;

/// Prefix of every message returned by [`LoopDetector::record_call`] when the
/// call reached a hard limit (the caller then sees
/// [`LoopDetector::is_hard_limit_exceeded`] for that tool). Callers end the run
/// or force a tool-free synthesis pass, so each message states what is blocked
/// and what to do with the results already gathered.
pub const HARD_STOP_PREFIX: &str = "Loop limit reached:";

/// Prefix of the one-time near-limit read-budget warning. Distinct from
/// [`HARD_STOP_PREFIX`] so callers keying on hard stops never mistake the
/// warning for a stop (and vice versa).
pub const READONLY_BUDGET_WARNING_PREFIX: &str = "Read-only call budget:";

/// Usable read-only calls remaining after the warning fires. The call that
/// brings the total to the budget is itself blocked, so at fire time the
/// raw remaining count is this value plus one.
const READONLY_BUDGET_WARNING_REMAINING: usize = 5;

const LEGACY_GREP_FILE: &str = tools::GREP_FILE;
const LEGACY_LIST_FILES: &str = tools::LIST_FILES;
const LEGACY_SEARCH_TOOLS: &str = "search_tools";

/// Tools that only ever read or search the workspace.
fn is_read_tool_name(base_name: &str) -> bool {
    matches!(base_name, tools::READ_FILE | LEGACY_GREP_FILE | LEGACY_LIST_FILES | tools::CODE_SEARCH)
}

#[derive(Debug, Clone)]
pub struct ToolCallRecord {
    pub tool_name: String,
    pub args_hash: u64,
    pub read_target: Option<String>,
    /// Canonical read-only/verification classification of the command, shared
    /// by the navigation streak and the same-target streak so the two
    /// detectors cannot disagree about what resets them.
    pub is_verification: bool,
    pub timestamp: Instant,
    exact_hash: u64,
    /// The call was an edit that changed files in a new way.
    made_progress: bool,
}

#[derive(Debug)]
pub struct LoopDetector {
    recent_calls: VecDeque<ToolCallRecord>,
    tool_counts: HashMap<String, usize>,
    hard_stopped_tools: HashSet<String>,
    last_warning: Option<Instant>,
    max_identical_call_limit: Option<usize>,
    custom_limits: HashMap<String, usize>,
    /// Cache mapping (tool_name, raw_args) composite hash → normalized_args_hash.
    /// Avoids re-running normalization on repeated identical calls.
    norm_cache: HashMap<u64, u64>,
    /// Insertion order for LRU eviction of norm_cache (ring buffer of keys).
    norm_cache_order: VecDeque<u64>,
    /// Tracks consecutive read-only calls without any write/execution progress.
    /// Resets on any mutating tool call.
    readonly_streak: usize,
    /// Cumulative count of all read-only tool calls since the last reset or,
    /// where reads can pause, the last new edit. Unlike `readonly_streak`, other
    /// mutating calls do not clear it. Used to enforce a global read-only budget so the
    /// agent cannot alternate between different read-only tools to evade
    /// per-tool limits.
    total_readonly_calls: usize,
    /// Whether the one-time near-limit read-budget warning already fired.
    /// Cleared alongside the total it derives from.
    readonly_budget_warned: bool,
    /// When true, applies tighter read-only budgets and navigation streak
    /// thresholds appropriate for subagents that should do focused work.
    is_subagent: bool,
    /// Whether the agent has no tool that could reset the navigation streak.
    is_read_only_agent: bool,
    /// Sliding window of composite (tool, args_hash) values for deduplication
    /// per Equation 18.15. Used to detect non-consecutive repeated actions.
    action_hash_window: VecDeque<u64>,
    /// Exact hashes of edits that changed files since the last reset.
    landed_edits: HashSet<u64>,
    read_pause: ReadPause,
}

impl LoopDetector {
    /// Create a new detector with the default repeated-call limit.
    pub fn new() -> Self {
        Self::with_max_repeated_calls(defaults::DEFAULT_MAX_REPEATED_TOOL_CALLS)
    }

    /// Create a new detector with a custom repeated-call limit.
    pub fn with_max_repeated_calls(limit: usize) -> Self {
        let normalized_limit = (limit > 1).then_some(limit);
        Self {
            recent_calls: VecDeque::with_capacity(DETECTION_WINDOW),
            tool_counts: HashMap::new(),
            hard_stopped_tools: HashSet::new(),
            last_warning: None,
            max_identical_call_limit: normalized_limit,
            custom_limits: HashMap::new(),
            norm_cache: HashMap::with_capacity(128),
            norm_cache_order: VecDeque::with_capacity(128),
            readonly_streak: 0,
            total_readonly_calls: 0,
            readonly_budget_warned: false,
            is_subagent: false,
            is_read_only_agent: false,
            action_hash_window: VecDeque::with_capacity(DETECTION_WINDOW),
            landed_edits: HashSet::new(),
            read_pause: ReadPause::default(),
        }
    }

    /// Configure this detector for subagent use with tighter read-only budgets
    /// and earlier navigation streak intervention.
    pub fn set_subagent_mode(&mut self, is_subagent: bool) {
        self.is_subagent = is_subagent;
    }

    /// Returns the effective global read-only budget for this detector.
    fn effective_readonly_budget(&self) -> usize {
        if self.is_subagent {
            SUBAGENT_MAX_TOTAL_READONLY_CALLS
        } else {
            MAX_TOTAL_READONLY_CALLS
        }
    }

    /// Mark the agent as unable to edit or run commands.
    ///
    /// Only an edit or a non-read command resets the navigation streak, so for
    /// such an agent the streak would be a second, much smaller total budget.
    /// The read-only budget, identical-call, same-file, and per-tool limits
    /// still bound it.
    pub fn set_read_only_agent(&mut self) {
        self.is_read_only_agent = true;
    }

    /// Navigation warning and hard-stop streak thresholds, or `None` when the
    /// agent has no action that could reset the streak.
    fn effective_navigation_thresholds(&self) -> Option<(usize, usize)> {
        if self.is_read_only_agent {
            None
        } else if self.is_subagent {
            Some((SUBAGENT_NAVIGATION_WARNING_STREAK, SUBAGENT_NAVIGATION_HARD_STOP_STREAK))
        } else {
            Some((NAVIGATION_WARNING_STREAK, NAVIGATION_HARD_STOP_STREAK))
        }
    }

    /// Set a custom limit for a specific tool.
    /// This overrides the default category-based limits.
    pub fn set_tool_limit(&mut self, tool_name: &str, limit: usize) {
        self.custom_limits.insert(tool_name.to_string(), limit);
    }

    /// Record a tool call and return a warning or hard-stop message if a loop is detected.
    pub fn record_call(&mut self, tool_name: &str, args: &serde_json::Value) -> Option<String> {
        let warning = self.record_call_inner(tool_name, args);
        if warning.as_deref().is_some_and(|message| message.starts_with(HARD_STOP_PREFIX)) {
            self.hard_stopped_tools.insert(tool_name.to_owned());
        }
        warning
    }

    fn record_call_inner(&mut self, tool_name: &str, args: &serde_json::Value) -> Option<String> {
        use std::collections::hash_map::DefaultHasher;

        let raw_key = hash_exact_call(tool_name, args);

        let args_hash = if let Some(&cached) = self.norm_cache.get(&raw_key) {
            cached
        } else {
            // Use streaming hash — no clone, no serialize of the full JSON.
            let hash = hash_normalized_args(tool_name, args);
            // LRU eviction: remove oldest entry when cache is full
            const NORM_CACHE_CAPACITY: usize = 128;
            if self.norm_cache.len() >= NORM_CACHE_CAPACITY {
                if let Some(oldest_key) = self.norm_cache_order.pop_front() {
                    self.norm_cache.remove(&oldest_key);
                }
            }
            self.norm_cache.insert(raw_key, hash);
            self.norm_cache_order.push_back(raw_key);
            hash
        };

        // Computed once: the identical-limit, navigation-streak, and
        // sliding-window checks below all key on this one classification
        // instead of re-canonicalizing the command per phase.
        let is_verification_cmd = Self::is_verification_or_read_command(tool_name, args);

        // For command tools, enforce identical-call limits when the normalized
        // command is a verification or read pattern (e.g., `command -v X`, `cat file`).
        // Regular commands (e.g., `cargo check`) are exempt because re-running
        // them is legitimate (build-test cycles).
        let enforce_identical = Self::should_enforce_identical_limit(tool_name) || is_verification_cmd;

        let base_name = base_tool_name(tool_name);
        let read_target = read_target_for_tool_call(tool_name, args);
        let has_read_target = read_target.is_some();
        // Command tools with a read target (e.g. `cat file`) are readonly
        // exploration; command tools without one (`cargo check`) are
        // mutating/verification actions that break the streak.
        // Compound all-read-only verifications (`cat x; wc -l x`,
        // `git status; git log`) count too, even with no single
        // target — otherwise varied re-verification resets the
        // streak every round and loops unseen.
        let is_readonly = is_read_tool_name(base_name)
            || (base_name == tools::UNIFIED_FILE && has_read_target)
            || (is_command_tool_name(base_name) && (has_read_target || is_verification_cmd));

        if let Some(limit) = self.max_identical_call_limit
            && enforce_identical
        {
            let required_history = limit.saturating_sub(1);
            if required_history > 0 && self.recent_calls.len() >= required_history {
                let identical = self
                    .recent_calls
                    .iter()
                    .rev()
                    .take(required_history)
                    .all(|record| record.tool_name == tool_name && record.args_hash == args_hash);

                if identical {
                    if is_readonly && self.pause_read() {
                        return Some(format!(
                            "{READ_PAUSE_PREFIX} this is the same {tool_name} call as the one before it, so it did \
                             not run. Its result is already in the conversation. Use it, or make a different call."
                        ));
                    }
                    // Escalate to hard limit so callers halt immediately.
                    let hard_limit = self.get_limit_for_tool(tool_name).saturating_mul(HARD_LIMIT_MULTIPLIER);
                    self.tool_counts.insert(tool_name.to_string(), hard_limit);

                    return Some(format!(
                        "{HARD_STOP_PREFIX} {tool_name} was called {limit} times in a row with identical arguments, \
                         so further calls to it are blocked. Use the result already in the conversation, or change the approach."
                    ));
                }
            }
        }

        let record = ToolCallRecord {
            tool_name: tool_name.to_string(),
            args_hash,
            read_target,
            is_verification: is_verification_cmd,
            timestamp: Instant::now(),
            exact_hash: raw_key,
            made_progress: false,
        };

        if self.recent_calls.len() >= DETECTION_WINDOW
            && let Some(old) = self.recent_calls.pop_front()
            && let Some(count) = self.tool_counts.get_mut(&old.tool_name)
        {
            *count = count.saturating_sub(1);
        }

        self.recent_calls.push_back(record);
        // Use get_mut + insert to avoid String allocation on every call.
        // entry() would allocate tool_name.to_string() even for existing keys.
        match self.tool_counts.get_mut(tool_name) {
            // Saturate: escalation paths above can set the count to the
            // saturated hard limit (`usize::MAX`), and plain `+= 1` would
            // then panic on the next call with overflow checks enabled.
            Some(count) => *count = count.saturating_add(1),
            None => {
                self.tool_counts.insert(tool_name.to_string(), 1);
            }
        }

        if let Some(read_target_warning) = self.detect_repetitive_read_target(tool_name) {
            return Some(read_target_warning);
        }

        // --- Navigation Loop Detection (NL2Repo-Bench integration) ---
        let is_mutating =
            matches!(base_name, tools::WRITE_FILE | tools::CREATE_FILE | tools::EDIT_FILE | tools::APPLY_PATCH)
                || (base_name == tools::UNIFIED_EXEC && !has_read_target && !is_verification_cmd)
                || (is_command_tool_name(base_name) && !has_read_target && !is_verification_cmd);

        if is_readonly {
            self.readonly_streak += 1;
            self.total_readonly_calls += 1;
        } else if is_mutating {
            self.readonly_streak = 0;
            self.read_pause.lift();
        }

        // --- Global read-only budget ---
        // Prevents the agent from alternating between different read-only tools
        // (e.g., code_search and file_operation) to evade per-tool limits.
        // Where reads can pause, a paused read is taken back out of the total,
        // so edits and commands still run and a new edit refills the budget.
        // Otherwise the total only resets with the detector, so once it is
        // exhausted every later call hits this stop, whatever its kind.
        let readonly_budget = self.effective_readonly_budget();
        let navigation_thresholds = self.effective_navigation_thresholds();
        if self.total_readonly_calls >= readonly_budget {
            return Some(self.read_budget_message(tool_name, is_readonly));
        }

        // Near-limit signal: warn once when at most five usable reads remain
        // after this call, stating the actual count (an earlier detector may
        // have deferred the crossing call, so the count can be below five).
        // Runs after the global hard stop above, and peeks the remaining hard
        // stops (navigation streak, per-tool count) so it never preempts one
        // due on this same call. The warned flag retries on the next
        // read-only call if an earlier detector preempted this one.
        let usable_remaining = readonly_budget.saturating_sub(1).saturating_sub(self.total_readonly_calls);
        let navigation_stop_due = is_readonly
            && navigation_thresholds.is_some_and(|(_, hard_stop_streak)| self.readonly_streak >= hard_stop_streak);
        let hard_stop_due = navigation_stop_due || self.per_tool_hard_limit_reached(tool_name);
        if is_readonly
            && !self.readonly_budget_warned
            && (1..=READONLY_BUDGET_WARNING_REMAINING).contains(&usable_remaining)
            && !hard_stop_due
        {
            self.readonly_budget_warned = true;
            let remaining_text = if usable_remaining == 1 {
                "1 more read-only call remains after this one".to_string()
            } else {
                format!("{usable_remaining} more read-only calls remain after this one")
            };
            let consequence = if self.reads_can_pause() {
                "reading pauses until an edit changes files; edits and commands still run"
            } else {
                "every further tool call this turn is blocked, including edits and commands"
            };
            return Some(format!(
                "{READONLY_BUDGET_WARNING_PREFIX} {remaining_text} (limit: {readonly_budget}). \
                 Prefer evidence already in the conversation; when they run out, {consequence}."
            ));
        }

        if let Some((warning_streak, hard_stop_streak)) = navigation_thresholds
            && self.readonly_streak >= warning_streak
        {
            if self.readonly_streak >= hard_stop_streak {
                return Some(self.navigation_limit_message(tool_name));
            }

            let msg = format!(
                "Navigation loop detected: {} consecutive read-only calls without an edit or command. \
                 At {hard_stop_streak} in a row, further read-only calls are blocked. If the results already in the \
                 conversation are enough, produce the answer or implementation now; re-reading files or \
                 re-running searches already performed returns nothing new. If a tool output was truncated, \
                 use the exact continuation range, or use `exec_command.cmd` with `cat` for full content.",
                self.readonly_streak
            );
            let now = Instant::now();
            let should_warn = self
                .last_warning
                .map(|last| now.duration_since(last).as_secs() > 30)
                .unwrap_or(true);

            if should_warn {
                self.last_warning = Some(now);
                return Some(msg);
            }
        }

        let count_warning = self.check_for_loops(tool_name);
        if count_warning
            .as_deref()
            .is_some_and(|message| message.starts_with(HARD_STOP_PREFIX))
        {
            return count_warning;
        }
        if let Some(pattern_warning) = self.detect_patterns() {
            return Some(pattern_warning);
        }

        // --- Sliding-window action hash deduplication (Equation 18.15) ---
        // Detect when the same (tool, normalized_args) hash appears multiple
        // times within the detection window, even if not consecutively (e.g.,
        // A→B→A→C→A). Runs after all other detectors as a last-resort check
        // so more specific detectors (read target, navigation, patterns) fire
        // first.
        let enforce_identical = Self::should_enforce_identical_limit(tool_name) || is_verification_cmd;
        if enforce_identical {
            use std::hash::{Hash, Hasher};
            let mut composite_hasher = DefaultHasher::new();
            tool_name.hash(&mut composite_hasher);
            args_hash.hash(&mut composite_hasher);
            let composite_hash = composite_hasher.finish();

            // Maintain the sliding window
            if self.action_hash_window.len() >= DETECTION_WINDOW {
                self.action_hash_window.pop_front();
            }

            // Count non-consecutive occurrences: skip trailing identical entries
            // so A→A→A counts as 0, while A→B→A→B→A counts as 2.
            let count_in_window = self
                .action_hash_window
                .iter()
                .rev()
                .skip_while(|&&h| h == composite_hash)
                .filter(|&&h| h == composite_hash)
                .count() as u32;

            self.action_hash_window.push_back(composite_hash);

            if count_in_window >= SLIDING_WINDOW_MAX_REPEATS as u32 {
                return Some(format!(
                    "Warning: Same action ({tool_name}) detected {} times (non-consecutive) within \
                     the last {} operations. You appear to be repeating the same operation without \
                     making progress. Consider re-planning your approach.",
                    count_in_window + 1,
                    DETECTION_WINDOW,
                ));
            }
        }

        count_warning
    }

    /// Effective repetition count for `tool_name`: shell, tracker, and agent
    /// tools multiplex distinct actions, so they count normalized repetitions
    /// of the latest call (updates to different tracker items are progress,
    /// and so are calls that address different agents);
    /// explicit operator limits retain their aggregate meaning. Edits that
    /// changed files in a new way are progress and do not count.
    fn effective_call_count(&self, tool_name: &str) -> usize {
        let base_name = base_tool_name(tool_name);
        if self.custom_limits.contains_key(tool_name) || self.custom_limits.contains_key(base_name) {
            return self.tool_counts.get(tool_name).copied().unwrap_or(0);
        }
        if is_write_tool_name(base_name) {
            self.recent_calls
                .iter()
                .filter(|call| call.tool_name == tool_name && !call.made_progress)
                .count()
        } else if is_command_tool_name(base_name) || matches!(base_name, tools::TASK_TRACKER | tools::AGENT) {
            self.recent_calls.back().map_or(0, |latest| {
                self.recent_calls
                    .iter()
                    .filter(|call| call.tool_name == tool_name && call.args_hash == latest.args_hash)
                    .count()
            })
        } else {
            self.tool_counts.get(tool_name).copied().unwrap_or(0)
        }
    }

    /// Whether the per-tool hard limit is already reached on this call.
    /// Mirrors the hard check in [`Self::check_for_loops`] so earlier
    /// detectors can defer to it without consuming soft-warning cooldown.
    fn per_tool_hard_limit_reached(&self, tool_name: &str) -> bool {
        let hard_limit = self.get_limit_for_tool(tool_name).saturating_mul(HARD_LIMIT_MULTIPLIER);
        self.effective_call_count(tool_name) >= hard_limit
    }

    fn check_for_loops(&mut self, tool_name: &str) -> Option<String> {
        let count = self.effective_call_count(tool_name);

        // Determine tool-specific limits
        let max_calls = self.get_limit_for_tool(tool_name);

        // Hard limit check - immediate halt
        let hard_limit = max_calls.saturating_mul(HARD_LIMIT_MULTIPLIER);
        if count >= hard_limit {
            return Some(format!(
                "{HARD_STOP_PREFIX} '{tool_name}' was called {count} times (hard limit: {hard_limit}), \
                 so further calls to it are blocked. Change the approach, or ask the user for guidance."
            ));
        }

        // Soft limit - warning with cooldown and alternative suggestions
        if count >= max_calls {
            let now = Instant::now();
            let should_warn = self
                .last_warning
                .map(|last| now.duration_since(last).as_secs() > 30)
                .unwrap_or(true);

            if should_warn {
                self.last_warning = Some(now);
                let alternatives = suggest_alternative_for_tool(tool_name);

                return Some(format!(
                    "Loop detected: '{tool_name}' called {count} times in last {DETECTION_WINDOW} operations.\n\n\
                     {alternatives}\n\n\
                     Hard limit at {hard_limit} calls."
                ));
            }
        }

        None
    }

    /// Check if hard limit is exceeded (should halt execution)
    pub fn is_hard_limit_exceeded(&self, tool_name: &str) -> bool {
        self.hard_stopped_tools.contains(tool_name)
    }

    /// Get current call count for a tool
    pub fn get_call_count(&self, tool_name: &str) -> usize {
        self.tool_counts.get(tool_name).copied().unwrap_or(0)
    }

    /// How many recorded calls in the window match this one's tool and
    /// normalized arguments.
    pub(crate) fn identical_call_count(&self, tool_name: &str, args: &serde_json::Value) -> usize {
        let args_hash = hash_normalized_args(tool_name, args);
        self.recent_calls
            .iter()
            .filter(|call| call.tool_name == tool_name && call.args_hash == args_hash)
            .count()
    }

    /// Get cumulative read-only call count since last reset.
    pub fn total_readonly_calls(&self) -> usize {
        self.total_readonly_calls
    }

    /// Reset tracking for specific tool (use after successful progress)
    pub fn reset_tool(&mut self, tool_name: &str) {
        self.tool_counts.remove(tool_name);
        self.hard_stopped_tools.remove(tool_name);
        self.recent_calls.retain(|r| r.tool_name != tool_name);
    }

    /// Suggest alternative approaches for common loop patterns
    /// Only called after loop detection, so `#[cold]`.
    #[cold]
    pub fn suggest_alternative(&self, tool_name: &str) -> Option<String> {
        match tool_name {
            LEGACY_LIST_FILES => Some(
                "Instead of listing files repeatedly:\n\
                 • Use code_search with a specific query and narrow file_types for code patterns\n\
                 • Use exec_command.cmd with rg for raw text, docs, or logs\n\
                 • Target specific subdirectories (e.g., 'src/', 'tests/')\n\
                 • Use exec_command.cmd with sed or cat if you know the exact file path"
                    .to_string(),
            ),
            LEGACY_GREP_FILE => Some(
                "Instead of grepping repeatedly:\n\
                 • If syntax matters, switch to code_search and request definition or usage results\n\
                 • Refine your text pattern or narrow the path when grep is the right tool\n\
                 • Use exec_command.cmd with sed or cat to examine specific files\n\
                 • Consider a small script through exec_command.cmd for complex filtering"
                    .to_string(),
            ),
            tools::READ_FILE => Some(
                "Instead of reading files repeatedly:\n\
                 • Use code_search with a specific query, path, and result_types for code lookups\n\
                 • Use exec_command.cmd with rg to find specific content first\n\
                 • Read specific line ranges with sed through exec_command.cmd\n\
                 • Consider if you already have the information needed"
                    .to_string(),
            ),
            LEGACY_SEARCH_TOOLS => Some(
                "Instead of searching tools repeatedly:\n\
                 • Review the tools you've already discovered\n\
                 • Use the dedicated MCP or deferred discovery affordance when available\n\
                 • Check if you need a different approach to the task"
                    .to_string(),
            ),
            _ => Some(
                "Shift focus to root cause analysis rather than patching symptoms. Re-evaluate planning assumptions specifically regarding environmental constraints. Consider:\n\
                 • Verifying environment state (`env`, `ls -la`, `which <cmd>`) before more code edits\n\
                 • Breaking down the problem into smaller, verifiable sub-tasks\n\
                 • Checking if a recent change introduced a regression (run existing tests)\n\
                 • Asking for user guidance if strategic direction is ambiguous"
                    .to_string(),
            ),
        }
    }

    /// Reset all tracking state.
    pub fn reset(&mut self) {
        self.recent_calls.clear();
        self.tool_counts.clear();
        self.hard_stopped_tools.clear();
        self.last_warning = None;
        self.norm_cache.clear();
        self.norm_cache_order.clear();
        self.action_hash_window.clear();
        self.readonly_streak = 0;
        self.total_readonly_calls = 0;
        self.readonly_budget_warned = false;
        self.landed_edits.clear();
        self.read_pause.lift();
    }

    /// Get limit for a specific tool.
    /// Checks custom limits first, then falls back to category defaults.
    #[inline]
    fn get_limit_for_tool(&self, tool_name: &str) -> usize {
        if let Some(&limit) = self.custom_limits.get(tool_name) {
            return limit;
        }
        let base_name = base_tool_name(tool_name);
        if let Some(&limit) = self.custom_limits.get(base_name) {
            return limit;
        }

        if base_name == tools::UNIFIED_FILE {
            if let Some((_, action)) = tool_name.split_once("::") {
                return if action.eq_ignore_ascii_case("read") {
                    MAX_READONLY_TOOL_CALLS
                } else {
                    MAX_WRITE_TOOL_CALLS
                };
            }
            return MAX_READONLY_TOOL_CALLS;
        }

        match base_name {
            tools::READ_FILE | LEGACY_GREP_FILE | LEGACY_LIST_FILES | tools::CODE_SEARCH => MAX_READONLY_TOOL_CALLS,
            tools::WRITE_FILE | tools::EDIT_FILE | tools::APPLY_PATCH => MAX_WRITE_TOOL_CALLS,
            // Collecting a group of agents repeats one `wait` for each of them.
            tools::AGENT => MAX_COMMAND_TOOL_CALLS,
            _ if is_command_tool_name(base_name) => MAX_COMMAND_TOOL_CALLS,
            _ => MAX_OTHER_TOOL_CALLS,
        }
    }

    #[inline]
    fn should_enforce_identical_limit(tool_name: &str) -> bool {
        let base_name = base_tool_name(tool_name);
        if is_write_tool_name(base_name) {
            // Write/edit tools are excluded: they legitimately repeat on the
            // same path with different content (write then fix), and
            // `hash_normalized_args` nulls their content, so different edits
            // hash identically and would trip a false HARD STOP.
            return false;
        }
        // The tracker answers a repeated update itself ("already matches"), and
        // a repeated `agent` wait returns the next result, so only the per-tool
        // repetition limit bounds them.
        !is_command_tool_name(base_name) && !matches!(base_name, tools::TASK_TRACKER | tools::AGENT)
    }

    /// Returns `true` when the command is a verification or file-read pattern
    /// that should be subject to identical-call limits.
    ///
    /// Verification commands (`command -v X`, `which X`, `X --help`) and
    /// simple file reads (`cat file`, `head file`) are low-value repeats.
    /// Regular commands (e.g., `cargo check`) are exempt.
    #[inline]
    fn is_verification_or_read_command(tool_name: &str, args: &serde_json::Value) -> bool {
        let base_name = base_tool_name(tool_name);
        if !is_command_tool_name(base_name) {
            return false;
        }
        // exec_command uses the `cmd` key; pty/dispatcher tools use `command`.
        if let Some(cmd) = args.get("cmd").or_else(|| args.get("command")).and_then(|v| v.as_str()) {
            return canonicalize_command_for_detection(cmd).is_some();
        }
        false
    }

    /// Detect complex repetitive patterns (e.g. A -> B -> A -> B)
    fn detect_patterns(&self) -> Option<String> {
        let history: Vec<(&str, u64)> = self.recent_calls.iter().map(|r| (r.tool_name.as_str(), r.args_hash)).collect();

        let len = history.len();
        if len < 4 {
            return None;
        }

        // Check for patterns of length K where 2*K <= len
        // We look for imminent repetition: [.. A, B, A, B]
        for k in 2..=(len / 2) {
            let suffix = &history[len - k..];
            let prev = &history[len - 2 * k..len - k];

            if suffix == prev {
                let pattern_desc: Vec<&str> = suffix.iter().map(|(name, _)| *name).collect();
                let pattern_str = pattern_desc.join(" -> ");

                return Some(format!(
                    "Repetitive pattern detected: [{pattern_str}]\n\
                     The agent appears to be cycling through the same actions. \
                     Please pause and reassess the strategy."
                ));
            }

            // Fuzzy detection: if tool names match but hashes differ, check semantic similarity?
            // For now, simpler fuzzy check: ignore edit_file content arguments?
            // Better: Detecting "oscillating" behavior A->B->A->B even if args slightly differ.
            // If tool names match exactly for a sequence of length >= 3
            let suffix_names: Vec<&str> = suffix.iter().map(|(n, _)| *n).collect();
            let prev_names: Vec<&str> = prev.iter().map(|(n, _)| *n).collect();

            let has_distinct_tools = suffix_names
                .first()
                .is_some_and(|first| suffix_names.iter().any(|name| name != first));
            if suffix_names == prev_names
                && has_distinct_tools
                && !suffix_names.iter().any(|name| is_command_tool_name(base_tool_name(name)))
            {
                return Some(format!(
                    "Oscillating tool pattern detected: [{}]\n\
                     The agent is repeating the same sequence of tools. \
                     Ensure you are making actual progress.",
                    suffix_names.join(" -> ")
                ));
            }
        }

        None
    }
}

impl Default for LoopDetector {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
