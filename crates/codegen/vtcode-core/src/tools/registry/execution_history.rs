//! Tool execution history and records.
//!
//! This module provides thread-safe recording and querying of tool executions,
//! including loop detection and rate limiting.

use std::collections::VecDeque;
use std::env;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::config::constants::{defaults, tools};
use crate::tools::tool_intent;

use super::execution_kernel::PATH_ALIAS_KEYS;
mod loop_detection;
mod replay;
use loop_detection::DEFAULT_LOOP_DETECT_WINDOW;

/// Result of loop detection analysis.
#[derive(Debug, Clone)]
pub struct LoopDetectionResult {
    /// Whether a loop was detected.
    pub detected: bool,
    /// Number of identical consecutive calls found.
    pub repeat_count: usize,
}

/// Snapshot of harness context for execution records.
#[derive(Debug, Clone)]
pub struct HarnessContextSnapshot {
    pub session_id: String,
    pub(crate) task_id: Option<String>,
}

impl HarnessContextSnapshot {
    /// Create a new harness context snapshot.
    pub(crate) fn new(session_id: String, task_id: Option<String>) -> Self {
        Self { session_id, task_id }
    }
}

/// Record of a single tool execution for diagnostics.
#[derive(Debug, Clone)]
pub struct ToolExecutionRecord {
    pub(crate) tool_name: String,
    pub(crate) args: Value,
    pub(crate) result: Result<Value, String>,
    pub(crate) timestamp: SystemTime,
}

impl ToolExecutionRecord {
    pub(crate) fn new(tool_name: String, args: Value, result: Result<Value, String>) -> Self {
        Self {
            tool_name,
            args,
            result,
            timestamp: SystemTime::now(),
        }
    }

    pub(crate) fn is_success(&self) -> bool {
        self.result.is_ok()
    }
}

fn normalize_tool_name_for_match(name: &str) -> String {
    let normalized = name.trim().to_ascii_lowercase().replace(' ', "_");
    tool_intent::canonical_command_session_tool_name(&normalized)
        .unwrap_or(&normalized)
        .to_string()
}

fn is_read_file_tool_name(name: &str) -> bool {
    let normalized = normalize_tool_name_for_match(name);
    normalized == tools::READ_FILE || normalized.ends_with(".read_file")
}

fn is_file_operation_tool_name(name: &str) -> bool {
    let normalized = normalize_tool_name_for_match(name);
    normalized == tools::UNIFIED_FILE || normalized.ends_with(".file_operation")
}

fn tool_name_matches(name: &str, expected: &str) -> bool {
    let normalized = normalize_tool_name_for_match(name);
    normalized == expected || normalized.ends_with(&format!(".{expected}"))
}

fn is_read_style_tool_call(tool_name: &str, args: &Value) -> bool {
    if tool_name_matches(tool_name, tools::READ_FILE) {
        return true;
    }
    if is_file_operation_tool_name(tool_name) {
        return tool_intent::file_operation_action_is(args, "read");
    }
    false
}

/// Whether the call changes file contents through a dedicated edit tool.
///
/// Shell commands are left out: most are builds, tests, or reads, and treating
/// them as edits would let two alternating commands loop unseen.
fn is_file_mutation_call(tool_name: &str, args: &Value) -> bool {
    const FILE_MUTATION_TOOLS: &[&str] = &[
        tools::APPLY_PATCH,
        tools::WRITE_FILE,
        tools::CREATE_FILE,
        tools::EDIT_FILE,
        tools::SEARCH_REPLACE,
        tools::DELETE_FILE,
        tools::MOVE_FILE,
        tools::COPY_FILE,
    ];
    if is_file_operation_tool_name(tool_name) {
        return tool_intent::file_operation_action_in(
            args,
            &["write", "create", "edit", "patch", "delete", "move", "copy"],
        );
    }
    FILE_MUTATION_TOOLS
        .iter()
        .any(|mutation_tool| tool_name_matches(tool_name, mutation_tool))
}

/// Thread-safe execution history for recording tool executions.
#[derive(Clone)]
pub struct ToolExecutionHistory {
    records: Arc<RwLock<VecDeque<ToolExecutionRecord>>>,
    workspace_root: Arc<PathBuf>,
    max_records: usize,
    detect_window: Arc<std::sync::atomic::AtomicUsize>,
    identical_limit: Arc<std::sync::atomic::AtomicUsize>,
    rate_limit_per_minute: Arc<std::sync::atomic::AtomicUsize>,
    tracker_loop_start: Arc<RwLock<Option<SystemTime>>>,
    /// When a finished call last may have changed files.
    files_changed_at: Arc<RwLock<Option<SystemTime>>>,
}

impl ToolExecutionHistory {
    /// Create a new execution history with a maximum record count.
    pub(crate) fn new(max_records: usize) -> Self {
        Self::with_workspace_root(max_records, env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
    }

    pub(crate) fn with_workspace_root(max_records: usize, workspace_root: PathBuf) -> Self {
        Self {
            records: Arc::new(RwLock::new(VecDeque::with_capacity(max_records))),
            workspace_root: Arc::new(workspace_root),
            max_records,
            tracker_loop_start: Arc::new(RwLock::new(None)),
            files_changed_at: Arc::new(RwLock::new(None)),
            detect_window: Arc::new(std::sync::atomic::AtomicUsize::new(DEFAULT_LOOP_DETECT_WINDOW)),
            identical_limit: Arc::new(std::sync::atomic::AtomicUsize::new(defaults::DEFAULT_MAX_REPEATED_TOOL_CALLS)),
            rate_limit_per_minute: Arc::new(std::sync::atomic::AtomicUsize::new(
                crate::tools::rate_limit_config::tool_calls_per_minute_from_env().unwrap_or(0),
            )),
        }
    }

    /// Add a record to the history.
    pub(crate) fn add_record(&self, record: ToolExecutionRecord) {
        let Ok(mut records) = self.records.write() else {
            return;
        };
        records.push_back(record);
        while records.len() > self.max_records {
            records.pop_front();
        }
    }

    /// Note that a call which may have changed files just finished.
    pub(super) fn note_files_may_have_changed(&self) {
        if let Ok(mut changed_at) = self.files_changed_at.write() {
            *changed_at = Some(SystemTime::now());
        }
    }

    /// The last possible file change, when it can affect what this call prints:
    /// a read-only command may look at any file.
    fn change_affecting(&self, tool_name: &str, args: &Value) -> Option<SystemTime> {
        if !tool_intent::is_command_tool(tool_name) || tool_intent::classify_tool_intent(tool_name, args).mutating {
            return None;
        }
        *self.files_changed_at.read().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn begin_tracker_request(&self) {
        if let Ok(mut start) = self.tracker_loop_start.write() {
            *start = Some(SystemTime::now());
        }
    }

    /// Set loop detection parameters.
    pub(crate) fn set_loop_detection_limits(&self, detect_window: usize, identical_limit: usize) {
        self.detect_window
            .store(detect_window.max(1), std::sync::atomic::Ordering::Relaxed);
        self.identical_limit
            .store(identical_limit, std::sync::atomic::Ordering::Relaxed);
    }

    /// Set the rate limit for tool executions per minute.
    pub(crate) fn set_rate_limit_per_minute(&self, limit: Option<usize>) {
        self.rate_limit_per_minute
            .store(limit.filter(|v| *v > 0).unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
    }

    /// Clear all records.
    #[cfg(test)]
    pub(crate) fn clear(&self) {
        if let Ok(mut records) = self.records.write() {
            records.clear();
        }
    }

    /// Total number of execution records currently stored.
    pub(crate) fn len(&self) -> usize {
        self.records.read().unwrap_or_else(|poisoned| poisoned.into_inner()).len()
    }

    /// Whether no execution records are currently stored.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[cfg(test)]
    /// Get the most recent records.
    pub(crate) fn get_recent_records(&self, count: usize) -> Vec<ToolExecutionRecord> {
        self.with_records(|records| {
            let records_len = records.len();
            let start = records_len.saturating_sub(count);
            records.iter().skip(start).cloned().collect()
        })
    }

    #[cfg(test)]
    /// Get recent failures in chronological order.
    pub(crate) fn get_recent_failures(&self, count: usize) -> Vec<ToolExecutionRecord> {
        self.with_records(|records| {
            let mut failures: Vec<ToolExecutionRecord> =
                records.iter().rev().filter(|r| !r.is_success()).take(count).cloned().collect();
            failures.reverse();
            failures
        })
    }

    #[cfg(test)]
    /// Run `f` against a shared read of the records; poisoned locks recover
    /// via `into_inner` without losing the history.
    fn with_records<T>(&self, f: impl FnOnce(&VecDeque<ToolExecutionRecord>) -> T) -> T {
        let guard = self.records.read().unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&guard)
    }
}

impl Default for ToolExecutionHistory {
    fn default() -> Self {
        Self::new(100)
    }
}

#[cfg(test)]
mod tests;
