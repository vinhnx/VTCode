//! Configuration for performance optimization features

use serde::{Deserialize, Serialize};

/// Configuration for all optimization features
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OptimizationConfig {
    /// Agent execution optimization
    #[serde(default)]
    pub agent_execution: AgentExecutionConfig,

    /// File read cache configuration
    #[serde(default)]
    pub file_read_cache: FileReadCacheConfig,
}

/// File read cache configuration
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FileReadCacheConfig {
    /// Enable file read caching
    pub enabled: bool,

    /// Minimum file size (bytes) before caching
    pub min_size_bytes: usize,

    /// Maximum cached file size (bytes)
    pub max_size_bytes: usize,

    /// Cache TTL in seconds
    pub ttl_secs: u64,

    /// Absolute ceiling (in lines) for a single line-based `read_file` call.
    /// Any read requesting more lines is clamped to this value and the response
    /// exposes a `next_read_args` continuation to read the remainder.
    #[serde(default = "default_max_read_lines")]
    pub max_read_lines: usize,
}

/// Serde default for [`FileReadCacheConfig::max_read_lines`].
fn default_max_read_lines() -> usize {
    crate::constants::optimization::DEFAULT_MAX_READ_LINES
}

/// Agent execution optimization configuration
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentExecutionConfig {
    /// Maximum execution time in seconds
    pub max_execution_time_secs: u64,
}

impl Default for FileReadCacheConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_size_bytes: crate::constants::optimization::FILE_READ_CACHE_MIN_SIZE_BYTES,
            max_size_bytes: crate::constants::optimization::FILE_READ_CACHE_MAX_SIZE_BYTES,
            ttl_secs: crate::constants::optimization::FILE_READ_CACHE_TTL_SECS,
            // Same source as the serde default, so a partial config and
            // `FileReadCacheConfig::default()` cannot disagree.
            max_read_lines: default_max_read_lines(),
        }
    }
}

impl Default for AgentExecutionConfig {
    fn default() -> Self {
        Self {
            // Aligned with `DEFAULT_MAX_TOOL_WALL_CLOCK_SECS` (600). Previously 300,
            // which conflicted with the harness wall-clock budget (600) and could
            // truncate long agentic runs at 5 minutes, forcing "continue" nudges.
            max_execution_time_secs: 600,
        }
    }
}
