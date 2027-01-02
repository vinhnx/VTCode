use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::ToolConstraints;

/// Alternative tool policy configuration format (user's format)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlternativeToolPolicyConfig {
    /// Configuration version for future compatibility
    pub(crate) version: u32,
    /// Default policy settings
    pub(crate) default: AlternativeDefaultPolicy,
    /// Tool-specific policies
    pub(crate) tools: IndexMap<String, AlternativeToolPolicy>,
    /// Optional per-tool constraints (ignored if absent)
    #[serde(default)]
    pub(crate) constraints: IndexMap<String, ToolConstraints>,
}

/// Default policy in alternative format
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlternativeDefaultPolicy {
    /// Whether to allow by default
    pub(crate) allow: bool,
    /// Rate limit per run
    pub(crate) rate_limit_per_run: u32,
    /// Max concurrent executions
    pub(crate) max_concurrent: u32,
    /// Allow filesystem writes
    pub(crate) fs_write: bool,
    /// Allow network access
    pub(crate) network: bool,
}

/// Tool policy in alternative format
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlternativeToolPolicy {
    /// Whether to allow this tool
    pub(crate) allow: bool,
    /// Allow filesystem writes (optional)
    #[serde(default)]
    pub(crate) fs_write: bool,
    /// Allow network access (optional)
    #[serde(default)]
    pub(crate) network: bool,
    /// Arguments policy (optional)
    #[serde(default)]
    pub(crate) args_policy: Option<AlternativeArgsPolicy>,
}

/// Arguments policy in alternative format
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlternativeArgsPolicy {
    /// Substrings to deny
    pub(crate) deny_substrings: Vec<String>,
}
