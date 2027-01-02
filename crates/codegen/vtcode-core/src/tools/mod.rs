//! # Tool System Architecture
//!
//! This module provides a modular, composable architecture for VT Code agent tools,
//! implementing a registry-based system for tool discovery, execution, and management.
//!
//! ## Architecture Overview
//!
//! The tool system is designed around several key principles:
//!
//! - **Modularity**: Each tool is a focused, reusable component
//! - **Registry Pattern**: Centralized tool registration and discovery
//! - **Policy-Based Execution**: Configurable execution policies and safety checks
//! - **Type Safety**: Strong typing for tool parameters and results
//! - **Async Support**: Full async/await support for all tool operations
//!
//! ## Core Components
//!
//! ### Tool Registry
//! ```rust,ignore
//! use vtcode_core::tools::{ToolRegistry, ToolRegistration};
//!
//! #[tokio::main]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let workspace = std::env::current_dir()?;
//!     let mut registry = ToolRegistry::new(workspace);
//!
//!     // Register a custom tool
//!     let tool = ToolRegistration {
//!         name: "my_tool".to_string(),
//!         description: "A custom tool".to_string(),
//!         parameters: serde_json::json!({"type": "object"}),
//!         handler: |args| async move {
//!             Ok(serde_json::json!({"result": "success"}))
//!         },
//!     };
//!
//!     registry.register_tool(tool).await?;
//!     Ok(())
//! }
//! ```
//!
//! ### Tool Categories
//!
//! #### File Operations
//! - **File Operations**: Read, write, create, delete files
//! - **Search Tools**: native content search for fast regex-based pattern matching, glob patterns, type filtering
//! - **Cache Management**: File caching and performance optimization
//!
//! #### Terminal Integration
//! - **Bash Tools**: Shell command execution
//! - **PTY Support**: Full terminal emulation
//! - **Command Policies**: Safety and execution controls
//!
//! #### Code Analysis
//! ## Tool Execution
//!
//! ```rust,ignore
//! use vtcode_core::tools::ToolRegistry;
//!
//! #[tokio::main]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let mut registry = ToolRegistry::new(std::env::current_dir()?);
//!
//!     // Execute a tool
//!     let args = serde_json::json!({"path": "."});
//!     let result = registry.execute_tool("list_files", args).await?;
//!
//!     println!("Result: {}", result);
//!     Ok(())
//! }
//! ```
//!
//! ## Safety & Policies
//!
//! The tool system includes comprehensive safety features:
//!
//! - **Path Validation**: All file operations check workspace boundaries
//! - **Command Policies**: Configurable allow/deny lists for terminal commands
//! - **Execution Limits**: Timeout and resource usage controls
//! - **Audit Logging**: Complete trail of tool executions
//!
//! ## Custom Tool Development
//!
//! ```rust,ignore
//! use vtcode_core::tools::traits::Tool;
//! use serde_json::Value;
//!
//! struct MyCustomTool;
//!
//! #[async_trait::async_trait]
//! impl Tool for MyCustomTool {
//!     async fn execute(&self, args: Value) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
//!         // Tool implementation
//!         Ok(serde_json::json!({"status": "completed"}))
//!     }
//!
//!     fn name(&self) -> &str {
//!         "my_custom_tool"
//!     }
//!
//!     fn description(&self) -> &str {
//!         "A custom tool for specific tasks"
//!     }
//!
//!     fn parameters(&self) -> Value {
//!         serde_json::json!({
//!             "type": "object",
//!             "properties": {
//!                 "input": {"type": "string"}
//!             }
//!         })
//!     }
//! }
//! ```
//!
//! Modular tool system for VT Code
//!
//! This module provides a composable architecture for agent tools, breaking down
//! the monolithic implementation into focused, reusable components.

pub mod apply_patch;
pub use apply_patch::mutation_target_paths;
pub mod builder;
pub(crate) mod code_language;
pub mod constants;
pub mod error_messages;
pub(crate) mod rate_limit_config;
pub mod request_user_input;

pub mod cache;
pub(crate) mod code_search;
pub use code_search::normalised_identity as normalised_code_search_identity;
pub use code_search::normalised_loop_identity as normalised_code_search_loop_identity;
pub use code_search::normalised_path as normalised_code_search_path;
pub use code_search::scope_contains_mutated_path as code_search_scope_contains_mutated_path;
pub mod command_args;
pub mod command_policy;
pub mod continuation;
pub mod edited_file_monitor;
pub mod editing;
pub(crate) mod error_helpers;
pub mod exec_read_target;
pub mod exec_session;
pub mod exec_session_id;
pub mod file_ops;
pub mod file_search_bridge;
pub mod file_tracker;
mod grep_backend;
pub mod grep_file;
pub mod handlers;
pub mod invocation;
pub mod mcp;
pub mod names;
pub mod native_memory;
pub(crate) mod output_limits;
pub use output_limits::{OUTPUT_FIELDS_APPLIED_KEY, projected_tool_result_for_args};
pub(crate) mod path_env;
pub mod pty;
pub(crate) mod read_limits;
pub mod resilience;

pub use resilience::rate_limiter;
pub(crate) mod outline_search;
pub mod registry;
pub mod result_cache;
pub mod safety_gateway;
pub(crate) mod search_runtime;
pub(crate) mod shell;
pub mod skills;
pub mod tool_intent;
pub mod traits;
pub mod types;
pub mod validation;
pub mod web_fetch;
pub mod web_search;

// Production-grade improvements modules
pub use resilience::circuit_breaker;
pub mod health;
pub mod output_spooler;
pub mod recovery_guidance;
pub mod request_response;
pub mod result_facts;
pub mod spool_reference;

// Re-export main types and traits for backward compatibility
pub use cache::FileCache;
pub use editing::{Patch, PatchError, PatchLine, PatchOperation};
pub use exec_read_target::{
    ExecReadTarget, ExecSegmentRead, parse_exec_read_target, parse_exec_read_targets, parse_shell_segment_reads,
};
pub use exec_session_id::ExecSessionId;
pub use grep_file::GrepSearchManager;
pub use invocation::ToolInvocationId;
pub use search_runtime::{
    SearchToolBundleStatus, SearchToolReadiness, dominant_workspace_language, search_tool_bundle_status,
};

pub use pty::{PtyCommandRequest, PtyCommandResult, PtyManager};
pub use registry::{
    ApprovalPattern, ApprovalRecorder, JustificationManager, RiskLevel, ToolRegistration, ToolRegistry,
};
pub use result_cache::{ToolCacheKey, ToolResultCache};
pub use safety_gateway::{RateLimitExceeded, RateWindow, SafetyDecision, SafetyDenial, SafetyGateway};
pub use strsim::jaro_winkler;
pub use traits::Tool;
pub use types::*;
pub use web_fetch::WebFetchTool;
pub use web_search::WebSearchTool;

// Dynamic context discovery
pub use output_spooler::{SpoolState, SpooledOutputReference, SpoolerConfig, ToolOutputSpooler};

// Production-grade improvements re-exports
pub use handlers::ToolCallError;

pub mod source_inspection;
