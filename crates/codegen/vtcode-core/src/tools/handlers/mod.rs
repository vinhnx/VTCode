//! Tool handlers module
//!
//! The authoritative public tool surface, name resolution, and catalog assembly
//! live in `crate::tools::registry`. This module holds the handler-side types
//! and the tool implementations that the registry and runloop build on.
//!
//! The Codex-compatible execution scaffolding (`router`, `adapter`, `events`,
//! `apply_patch_handler`, `shell_handler`, `list_dir_handler`,
//! `tool_orchestrator`, `orchestrator`, `intercept_apply_patch`) was never
//! registered as a live path and has been removed. `tools::SHELL` and the other
//! command-session aliases resolve to `unified_exec` through
//! `tool_intent::canonical_command_session_tool_name`, and the executor
//! pipeline in `crate::tools::registry` owns dispatch. Do not reintroduce a
//! parallel handler path that bypasses it.
//!
//! ## Key Components
//!
//! - [`tool_handler`]: Handler-side types still used by live code (`ToolCallError`,
//!   `TurnContext`, `ToolSession`, approval/sandbox policy wrappers)
//!
//! ## Handlers
//!
//! - [`compact`]: Tool description compaction
//! - [`planning_workflow`]: Plan approval artifacts and workflow state
//! - [`planning_task_tracker`], [`task_tracker`], [`task_tracking`]: Task trackers
//! - [`read_file`]: File reading with line ranges
//! - [`session_tool_catalog`]: Per-session tool catalog projection

// Core architecture modules
pub mod tool_handler;

// Handler implementations
pub(crate) mod compact;
pub mod planning_task_tracker;
pub mod planning_workflow;
pub mod read_file;
pub mod session_tool_catalog;
mod session_tool_projection;
pub mod task_tracker;
pub mod task_tracking;

// Re-export main types for convenience

// New Sandboxing module (Codex-compatible)

// Turn Diff Tracker with Agent Trace support

pub use session_tool_catalog::{
    CatalogToolKind, DeferredToolPolicy, DeferredToolSearchKind, SessionSurface, SessionToolCatalog,
    SessionToolsConfig, ToolCatalogEntry, ToolCatalogSource, ToolModelCapabilities, ToolProfile, ToolSchemaEntry,
    anthropic_native_memory_enabled_for_runtime, deferred_tool_policy_for_runtime,
};
// Planning workflow tools
pub use planning_workflow::{PlanningWorkflowState, StartPlanningTool};

// Task tracker (NL2Repo-Bench)
pub use planning_task_tracker::PlanningTaskTrackerTool;
pub use task_tracker::TaskTrackerTool;

// Core tool handler types
pub use tool_handler::ToolCallError;
