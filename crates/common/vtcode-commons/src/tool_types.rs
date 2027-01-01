//! Shared runtime types for the VT Code tool system.
//!
//! This module provides types shared between the LLM and tools subsystems,
//! breaking the circular dependency that would otherwise exist between them.
//!
//! # Overview
//!
//! The key types here are:
//! - [`CompactStr`] - stack-allocated string for short tool names
//! - [`EnhancedToolResult`] - tool result with quality metadata
//! - [`ResultMetadata`] - quality/confidence scoring for tool results
//! - [`tool_names`] - tool name constants used across subsystems

// ---------------------------------------------------------------------------
// CompactStr type alias
// ---------------------------------------------------------------------------

/// Compact inline string -- stack-allocated for strings up to 24 bytes.
/// Drop-in replacement for `String` with zero heap allocation for short strings.
pub type CompactStr = compact_str::CompactString;

// ---------------------------------------------------------------------------
// Tool name constants (canonical names used across subsystems)
// ---------------------------------------------------------------------------

/// Canonical tool name constants — the single source of truth for tool
/// identities across commons, config, core, and the CLI.
///
/// Names are grouped by purpose into submodules so policy/catalog layers can
/// consume a whole group as a slice; every name is also re-exported flat so
/// existing `tool_names::NAME` paths keep working. `vtcode-config` re-exports
/// this module as `constants::tools`. A raw `"read_file"` at a call site can
/// drift silently — reference the constant instead.
pub mod tool_names {
    /// Tools the model may call directly.
    pub mod model_facing {
        pub const EXEC_COMMAND: &str = "exec_command";
        pub const WRITE_STDIN: &str = "write_stdin";
        pub const APPLY_PATCH: &str = "apply_patch";
        pub const RECORD_DECISION: &str = "record_decision";
        pub const MESSAGE_USER: &str = "message_user";
        pub const CODE_SEARCH: &str = "code_search";
        pub const COMPUTER_USE: &str = "computer_use";
    }

    /// Internal dispatchers retained behind the public tools.
    pub mod dispatchers {
        pub const UNIFIED_SEARCH: &str = "search_dispatch_internal";
        pub const UNIFIED_EXEC: &str = "command_session_internal";
        pub const UNIFIED_FILE: &str = "file_operation_internal";
    }

    /// Standalone tool ids: discovery, MCP, web, and legacy search helpers.
    pub mod ids {
        pub const THINK: &str = "think";
        pub const SEARCH_TOOLS: &str = "search_tools";
        pub const MCP: &str = "mcp";
        pub const MCP_SEARCH_TOOLS: &str = "mcp_search_tools";
        pub const MCP_GET_TOOL_DETAILS: &str = "mcp_get_tool_details";
        pub const MCP_LIST_SERVERS: &str = "mcp_list_servers";
        pub const MCP_CONNECT_SERVER: &str = "mcp_connect_server";
        pub const MCP_DISCONNECT_SERVER: &str = "mcp_disconnect_server";
        pub const WEB_SEARCH: &str = "web_search";
        pub const WEB_FETCH: &str = "web_fetch";
        pub const FETCH_URL: &str = "fetch_url";
        pub const LIST: &str = "list";
        pub const GREP: &str = "grep";
        pub const FETCH: &str = "fetch";
        pub const EXEC_PTY_CMD: &str = "exec_pty_cmd";
        pub const SHELL: &str = "shell";
        pub const GREP_FILE: &str = "grep_file";
        pub const LIST_FILES: &str = "list_files";
    }

    /// Internal execution helpers (PTY session management).
    pub mod execution {
        pub const RUN_PTY_CMD: &str = "run_pty_cmd";
        pub const CREATE_PTY_SESSION: &str = "create_pty_session";
        pub const LIST_PTY_SESSIONS: &str = "list_pty_sessions";
        pub const CLOSE_PTY_SESSION: &str = "close_pty_session";
        pub const SEND_PTY_INPUT: &str = "send_pty_input";
        pub const READ_PTY_SESSION: &str = "read_pty_session";
        pub const RESIZE_PTY_SESSION: &str = "resize_pty_session";
        pub const EXECUTE_CODE: &str = "execute_code";
    }

    /// Internal file-operation helpers.
    pub mod files {
        pub const READ_FILE: &str = "read_file";
        pub const WRITE_FILE: &str = "write_file";
        pub const EDIT_FILE: &str = "edit_file";
        pub const DELETE_FILE: &str = "delete_file";
        pub const CREATE_FILE: &str = "create_file";
        pub const SEARCH_REPLACE: &str = "search_replace";
        pub const FILE_OP: &str = "file_op";
        pub const MOVE_FILE: &str = "move_file";
        pub const COPY_FILE: &str = "copy_file";
    }

    /// Skill progressive disclosure.
    pub mod skills {
        pub const LIST_SKILLS: &str = "list_skills";
        pub const LOAD_SKILL: &str = "load_skill";
        pub const LOAD_SKILL_RESOURCE: &str = "load_skill_resource";
    }

    /// Goal-loop control.
    pub mod goal {
        pub const GET_GOAL: &str = "get_goal";
        pub const UPDATE_GOAL: &str = "update_goal";
    }

    /// Diagnostics.
    pub mod diagnostics {
        pub const GET_ERRORS: &str = "get_errors";
    }

    /// Human-in-the-loop and durable scheduling control.
    pub mod control {
        pub const REQUEST_USER_INPUT: &str = "request_user_input";
        pub const MEMORY: &str = "memory";
        pub const ASK_QUESTIONS: &str = "ask_questions";
        pub const ASK_USER_QUESTION: &str = "ask_user_question";
        pub const MATRIX: &str = "matrix";
        pub const AGENT: &str = "agent";
        pub const CRON: &str = "cron";
        pub const CRON_CREATE: &str = "cron_create";
        pub const CRON_LIST: &str = "cron_list";
        pub const CRON_DELETE: &str = "cron_delete";
    }

    /// Planning workflow coordination.
    pub mod planning {
        pub const START_PLANNING: &str = "start_planning";
        pub const TASK_TRACKER: &str = "task_tracker";
    }

    /// Subagent collaboration and peer sessions.
    pub mod subagents {
        pub const SPAWN_AGENT: &str = "spawn_agent";
        pub const SPAWN_BACKGROUND_SUBPROCESS: &str = "spawn_background_subprocess";
        pub const SEND_INPUT: &str = "send_input";
        pub const WAIT_AGENT: &str = "wait_agent";
        pub const RESUME_AGENT: &str = "resume_agent";
        pub const CLOSE_AGENT: &str = "close_agent";
        pub const ASK_SESSION: &str = "ask_session";
        pub const ANSWER_SESSION: &str = "answer_session";
        pub const LIST_SESSIONS: &str = "list_sessions";
    }

    /// Wire aliases emitted by transcript layers, not canonical tool names.
    /// Dotted spellings are intentionally excluded from canonical-name shape
    /// validation, but producers still reference them by constant.
    pub mod aliases {
        pub const BASH: &str = "bash";
        pub const EXEC: &str = "exec";
        pub const CONTAINER_EXEC: &str = "container.exec";
        pub const REPO_BROWSER_LIST_FILES: &str = "repo_browser.list_files";
        pub const REPO_BROWSER_READ_FILE: &str = "repo_browser.read_file";
        pub const REPO_BROWSER_WRITE_FILE: &str = "repo_browser.write_file";
    }

    /// Pre-rename public names of the internal dispatchers. No registration
    /// produces them now, but archived transcripts, resumed sessions, and
    /// older callers can still carry them, so history-facing guards and
    /// family classifiers keep recognizing them. Never register these.
    pub mod legacy {
        pub const COMMAND_SESSION: &str = "command_session";
        pub const UNIFIED_EXEC: &str = "unified_exec";
        pub const FILE_OPERATION: &str = "file_operation";
        pub const SEARCH_DISPATCH: &str = "search_dispatch";
    }

    /// Wildcard (not a real tool name — exempt from the canonical-name shape).
    pub const WILDCARD_ALL: &str = "*";

    // Flat re-exports: every existing `tool_names::NAME` path keeps working.
    pub use aliases::{
        BASH as BASH_ALIAS, CONTAINER_EXEC as CONTAINER_EXEC_ALIAS, EXEC as EXEC_ALIAS, REPO_BROWSER_LIST_FILES,
        REPO_BROWSER_READ_FILE, REPO_BROWSER_WRITE_FILE,
    };
    pub use control::{
        AGENT, ASK_QUESTIONS, ASK_USER_QUESTION, CRON, CRON_CREATE, CRON_DELETE, CRON_LIST, MATRIX, MEMORY,
        REQUEST_USER_INPUT,
    };
    pub use diagnostics::GET_ERRORS;
    pub use dispatchers::{UNIFIED_EXEC, UNIFIED_FILE, UNIFIED_SEARCH};
    pub use execution::{
        CLOSE_PTY_SESSION, CREATE_PTY_SESSION, EXECUTE_CODE, LIST_PTY_SESSIONS, READ_PTY_SESSION, RESIZE_PTY_SESSION,
        RUN_PTY_CMD, SEND_PTY_INPUT,
    };
    pub use files::{
        COPY_FILE, CREATE_FILE, DELETE_FILE, EDIT_FILE, FILE_OP, MOVE_FILE, READ_FILE, SEARCH_REPLACE, WRITE_FILE,
    };
    pub use goal::{GET_GOAL, UPDATE_GOAL};
    pub use ids::{
        EXEC_PTY_CMD, FETCH, FETCH_URL, GREP, GREP_FILE, LIST, LIST_FILES, MCP, MCP_CONNECT_SERVER,
        MCP_DISCONNECT_SERVER, MCP_GET_TOOL_DETAILS, MCP_LIST_SERVERS, MCP_SEARCH_TOOLS, SEARCH_TOOLS, SHELL, THINK,
        WEB_FETCH, WEB_SEARCH,
    };
    pub use legacy::{
        COMMAND_SESSION as LEGACY_COMMAND_SESSION, FILE_OPERATION as LEGACY_FILE_OPERATION,
        SEARCH_DISPATCH as LEGACY_SEARCH_DISPATCH, UNIFIED_EXEC as LEGACY_UNIFIED_EXEC,
    };
    pub use model_facing::{
        APPLY_PATCH, CODE_SEARCH, COMPUTER_USE, EXEC_COMMAND, MESSAGE_USER, RECORD_DECISION, WRITE_STDIN,
    };
    pub use planning::{START_PLANNING, TASK_TRACKER};
    pub use skills::{LIST_SKILLS, LOAD_SKILL, LOAD_SKILL_RESOURCE};
    pub use subagents::{
        ANSWER_SESSION, ASK_SESSION, CLOSE_AGENT, LIST_SESSIONS, RESUME_AGENT, SEND_INPUT, SPAWN_AGENT,
        SPAWN_BACKGROUND_SUBPROCESS, WAIT_AGENT,
    };

    /// Composable group slices for policy/catalog layers that operate on a
    /// whole category rather than one name at a time.
    pub(crate) mod groups {}
}

/// Use direct tool name without alias resolution.
/// Alias resolution is now handled by the tool registry inventory
/// which maintains a mapping of aliases to canonical tool names.
#[deprecated(
    since = "0.188.3",
    note = "identity function: it resolves no aliases. Use the name directly; alias resolution lives in the tool registry inventory."
)]
pub const fn canonical_tool_name(name: &str) -> &str {
    name
}

// ---------------------------------------------------------------------------
// Operational constants shared across subsystems
// ---------------------------------------------------------------------------

/// Standard error patterns used for error detection across tools
pub const ERROR_DETECTION_PATTERNS: &[&str] = &[
    "error",
    "failed",
    "exception",
    "permission denied",
    "not found",
    "no such file",
    "cannot",
    "could not",
    "panic",
    "crash",
    "unhandled",
    "fatal",
    "timeout",
    "connection refused",
    "access denied",
    "stack trace",
    "traceback",
    "abort",
    "terminate",
];

/// Context optimization constants following AGENTS.md guidelines
pub const MAX_SEARCH_RESULTS: usize = 5;

/// Reusable empty JSON object schema `{"type": "object"}` for tool parameter definitions.
/// Used by tools that accept no parameters or only optional parameters.
pub fn empty_object_schema() -> Value {
    serde_json::json!({"type": "object"})
}

// ---------------------------------------------------------------------------
// Tool result metadata types
// ---------------------------------------------------------------------------

use serde_json::Value;

#[cfg(test)]
mod tool_names_tests;
