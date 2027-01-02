//! Shared constants for tool operations to eliminate duplication
//!
//! This module provides common constants used across multiple tool implementations
//! to reduce code duplication and ensure consistency.
//!
//! Core constants are defined in `vtcode-commons::tool_types` and re-exported here
//! for backward compatibility. Additional vtcode-specific constants are defined below.

// Re-export core constants from vtcode-commons::tool_types for backward compatibility
pub use vtcode_commons::tool_types::{ERROR_DETECTION_PATTERNS, MAX_SEARCH_RESULTS, empty_object_schema};
