//! Common types used across the tool system

use crate::tools::ExecSessionId;
use crate::utils::serde_helpers::{deserialize_maybe_quoted, deserialize_opt_maybe_quoted};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// Enhanced cache entry with performance tracking
#[derive(Debug, Clone)]
pub struct EnhancedCacheEntry<T> {
    pub(crate) data: T,
    pub(crate) timestamp: Instant,
    pub(crate) size_bytes: usize,
}

impl<T> EnhancedCacheEntry<T> {
    #[inline]
    pub(crate) fn new(data: T, size_bytes: usize) -> Self {
        Self { data, timestamp: Instant::now(), size_bytes }
    }
}

/// Cache statistics
#[derive(Debug, Clone, Default)]
pub struct EnhancedCacheStats {
    pub hits: usize,
    pub misses: usize,
    pub entries: usize,
    pub(crate) file_entries: usize,
    pub(crate) directory_entries: usize,
    pub total_size_bytes: usize,
    pub(crate) file_size_bytes: usize,
    pub(crate) directory_size_bytes: usize,
    pub(crate) memory_evictions: usize,
    pub(crate) expired_evictions: usize,
}

/// Input structures for various tools
#[derive(Debug, Deserialize)]
pub struct Input {
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) max_bytes: Option<usize>,
    #[serde(default)]
    pub(crate) encoding: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) chunk_lines: Option<usize>,
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) max_lines: Option<usize>,
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) max_tokens: Option<usize>,
    #[serde(
        default,
        alias = "offset",
        alias = "byte_offset",
        deserialize_with = "deserialize_opt_maybe_quoted"
    )]
    pub(crate) offset_bytes: Option<u64>,
    #[serde(default, alias = "line_offset", deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) offset_lines: Option<usize>,
    #[serde(
        default,
        alias = "page_size",
        alias = "byte_page_size",
        deserialize_with = "deserialize_opt_maybe_quoted"
    )]
    pub(crate) page_size_bytes: Option<usize>,
    #[serde(default, alias = "line_page_size", deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) page_size_lines: Option<usize>,
    /// Video files only: segment start in seconds. Any supplied segment
    /// parameter switches a video read from metadata-only to frame sampling.
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) start_seconds: Option<f64>,
    /// Video files only: segment end in seconds (exclusive).
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) end_seconds: Option<f64>,
    /// Video files only: frames sampled per second within the segment.
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) fps: Option<f64>,
    /// Video files only: maximum frames returned for one segment.
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) max_frames: Option<usize>,
    /// Video files only: frame width in pixels (never upscaled past source).
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) width: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct WriteInput {
    #[serde(alias = "file_path", alias = "filepath", alias = "target_path", alias = "file")]
    pub path: String,
    #[serde(alias = "contents", alias = "text", alias = "data")]
    pub content: String,
    #[serde(default)]
    pub(crate) overwrite: bool,
    #[serde(default = "default_write_mode", alias = "write_mode")]
    pub mode: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateInput {
    #[serde(alias = "file_path", alias = "filepath", alias = "target_path", alias = "file")]
    pub path: String,
    #[serde(alias = "contents", alias = "text", alias = "data")]
    pub content: String,
    #[serde(default)]
    pub encoding: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DeleteInput {
    #[serde(alias = "file_path", alias = "filepath", alias = "target_path", alias = "file")]
    pub path: String,
    #[serde(default)]
    pub recursive: bool,
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize)]
pub struct MoveInput {}

#[derive(Debug, Deserialize)]
pub struct CopyInput {}

#[derive(Debug, Deserialize)]
pub struct PathArgs {
    #[serde(
        alias = "file_path",
        alias = "filepath",
        alias = "target_path",
        alias = "file",
        alias = "p"
    )]
    pub(crate) path: String,
}

#[derive(Debug, Deserialize)]
pub struct EditInput {
    #[serde(alias = "file_path", alias = "filepath", alias = "target_path", alias = "file")]
    pub path: String,
    #[serde(alias = "old_text", alias = "original", alias = "target", alias = "from")]
    pub old_str: String,
    #[serde(alias = "new_text", alias = "replacement", alias = "to")]
    pub new_str: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ListInput {
    #[serde(default = "default_list_path")]
    pub(crate) path: String,
    #[serde(default = "default_max_items", deserialize_with = "deserialize_maybe_quoted")]
    pub(crate) max_items: usize,
    /// Optional page number for pagination (1-based)
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) page: Option<usize>,
    /// Optional page size for pagination
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) per_page: Option<usize>,
    /// Controls verbosity of tool output: "concise" (default) or "detailed"
    #[serde(default)]
    pub(crate) response_format: Option<String>,
    #[serde(default)]
    pub(crate) include_hidden: bool,
    #[serde(default, alias = "pattern", alias = "query")]
    pub(crate) glob_pattern: Option<String>,
    // Enhanced file discovery parameters
    #[serde(default)]
    pub(crate) mode: Option<String>, // "list", "recursive", "find_name", "find_content", "largest"
    #[serde(default)]
    pub(crate) name_pattern: Option<String>, // For recursive and find_name modes
    #[serde(default)]
    pub(crate) content_pattern: Option<String>, // For find_content mode
    #[serde(default)]
    pub(crate) file_extensions: Option<Vec<String>>, // Filter by extensions
    #[serde(default)]
    pub(crate) case_sensitive: Option<bool>, // For pattern matching
}

#[derive(Debug, Deserialize, Serialize)]
pub struct EnhancedTerminalInput {
    pub(crate) command: Vec<String>,
    #[serde(default)]
    pub(crate) working_dir: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) timeout_secs: Option<u64>,
    #[serde(default)]
    pub(crate) mode: Option<String>, // "terminal", "pty"
    /// Controls verbosity of tool output: "concise" (default) or "detailed"
    #[serde(default)]
    pub(crate) response_format: Option<String>,
    #[serde(default)]
    pub(crate) raw_command: Option<String>,
    #[serde(default)]
    pub(crate) shell: Option<String>,
    #[serde(default)]
    pub(crate) login: Option<bool>,
    /// Explicit confirmation to run potentially destructive operations
    #[serde(default)]
    pub(crate) confirm: Option<bool>,
    /// Maximum number of tokens to return in the output
    #[serde(default, deserialize_with = "deserialize_opt_maybe_quoted")]
    pub(crate) max_tokens: Option<usize>,
}

/// PTY Session structure for managing interactive terminal sessions
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VTCodeSessionLifecycleState {
    Running,
    Exited,
}

/// PTY Session structure for managing interactive terminal sessions
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VTCodePtySession {
    pub id: String,
    pub(crate) command: String,
    pub(crate) args: Vec<String>,
    pub(crate) working_dir: Option<String>,
    pub(crate) rows: u16,
    pub(crate) cols: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) lifecycle_state: Option<VTCodeSessionLifecycleState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_contents: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scrollback: Option<String>,
}

/// Backend-neutral exec session metadata used by `command_session`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VTCodeExecSession {
    pub id: ExecSessionId,
    pub backend: String,
    pub command: String,
    pub args: Vec<String>,
    pub working_dir: Option<String>,
    #[serde(default)]
    pub background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle_state: Option<VTCodeSessionLifecycleState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

impl From<VTCodePtySession> for VTCodeExecSession {
    fn from(session: VTCodePtySession) -> Self {
        Self {
            id: session.id.into(),
            backend: "pty".to_string(),
            command: session.command,
            args: session.args,
            working_dir: session.working_dir,
            background: false,
            rows: Some(session.rows),
            cols: Some(session.cols),
            child_pid: session.child_pid,
            started_at: session.started_at,
            lifecycle_state: session.lifecycle_state,
            exit_code: session.exit_code,
        }
    }
}

impl VTCodeExecSession {
    /// Single owner for background command display (`cargo check --locked`).
    /// A command that runs through a shell shows as its script alone: the
    /// wrapper is the same for every command and hides what differs.
    #[must_use]
    pub fn command_label(&self) -> String {
        let argv: Vec<String> = std::iter::once(&self.command).chain(&self.args).cloned().collect();
        match crate::command_safety::shell_parser::shell_inline_script(&argv) {
            Some(script) if argv.len() == 3 && script == argv[2] => script.to_owned(),
            _ => argv.join(" "),
        }
    }

    /// Single owner for `running` / `exited (code)` / `unknown` display so the
    /// drawer, inspect modal, and transcript agree.
    #[must_use]
    #[cfg(test)]
    pub(crate) fn status_label(&self) -> String {
        match self.lifecycle_state {
            Some(VTCodeSessionLifecycleState::Running) => "running".to_string(),
            Some(VTCodeSessionLifecycleState::Exited) => self
                .exit_code
                .map_or_else(|| "exited".to_string(), |code| format!("exited ({code})")),
            None => "unknown".to_string(),
        }
    }
}

// Default value functions
fn default_max_items() -> usize {
    20 // Better discovery defaults while still bounded for context efficiency
}

fn default_list_path() -> String {
    ".".into()
}
fn default_write_mode() -> String {
    "fail_if_exists".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_session(lifecycle: Option<VTCodeSessionLifecycleState>, exit_code: Option<i32>) -> VTCodeExecSession {
        VTCodeExecSession {
            id: "run-test".to_string().into(),
            backend: "pipe".to_string(),
            command: "/bin/zsh".to_string(),
            args: vec!["-c".to_string(), "cargo check".to_string()],
            working_dir: Some(".".to_string()),
            background: true,
            rows: None,
            cols: None,
            child_pid: Some(1),
            started_at: None,
            lifecycle_state: lifecycle,
            exit_code,
        }
    }

    #[test]
    fn exec_status_labels_stay_asymmetric_across_lifecycle() {
        assert_eq!(test_session(Some(VTCodeSessionLifecycleState::Running), None).status_label(), "running");
        assert_eq!(test_session(Some(VTCodeSessionLifecycleState::Exited), Some(0)).status_label(), "exited (0)");
        assert_eq!(test_session(Some(VTCodeSessionLifecycleState::Exited), Some(1)).status_label(), "exited (1)");
        assert_eq!(test_session(Some(VTCodeSessionLifecycleState::Exited), None).status_label(), "exited");
        assert_eq!(test_session(None, None).status_label(), "unknown");
    }

    #[test]
    fn exec_command_label_shows_the_script_without_its_shell() {
        for (command, args, expected) in [
            ("/bin/zsh", &["-c", "make test"][..], "make test"),
            ("bash", &["-lc", "cd src && ls -la"], "cd src && ls -la"),
            // Only a whole `shell -c script` call is a wrapper.
            ("/bin/zsh", &["-c", "make test", "extra"], "/bin/zsh -c make test extra"),
            ("bash", &["-c"], "bash -c"),
            ("grep", &["-c", "make"], "grep -c make"),
            ("cargo", &["check", "--locked"], "cargo check --locked"),
        ] {
            let mut session = test_session(None, None);
            session.command = command.to_string();
            session.args = args.iter().map(ToString::to_string).collect();
            assert_eq!(session.command_label(), expected);
        }
    }
}
