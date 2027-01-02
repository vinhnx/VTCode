//! Context management for vibe coding support
//!
//! This module provides intelligent context gathering and entity resolution
//! to support lazy/vague user requests. It enables "vibe coding" by inferring
//! user intent from minimal input.
//!
//! ## Components
//!
//! - `entity_resolver`: Maps vague terms to workspace entities
//! - `workspace_state`: Tracks file activity and value changes
//! - `conversation_memory`: Maintains entity mentions across conversation

pub mod dynamic_init;
pub mod history_files;

// Re-export key types for convenience
pub use dynamic_init::{
    DynamicContextDirs, ensure_mcp_dynamic_context, ensure_skills_dynamic_context, initialize_dynamic_context,
};
pub use history_files::{HistoryConfig, HistoryFileManager, HistoryMessage, HistoryWriteResult};
