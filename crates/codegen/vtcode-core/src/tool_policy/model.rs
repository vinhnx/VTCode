use anyhow::Result;
use indexmap::{IndexMap, IndexSet};
use serde::{Deserialize, Serialize};

use super::{McpPolicyStore, ToolPolicy};

/// Decision result for tool execution
#[derive(Debug, Clone, PartialEq)]
#[must_use = "tool execution decisions must be enforced"]
pub enum ToolExecutionDecision {
    /// The tool is allowed to execute.
    Allowed,
    /// The tool execution is denied.
    Denied,
    /// The tool execution is denied with a feedback message.
    DeniedWithFeedback(String),
}

impl ToolExecutionDecision {
    #[must_use]
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed)
    }
}

/// Tool policy configuration stored in the canonical user config directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolPolicyConfig {
    /// Configuration version for future compatibility
    pub version: u32,
    /// Available tools at time of last update
    pub available_tools: Vec<String>,
    /// Policy for each tool
    pub policies: IndexMap<String, ToolPolicy>,
    /// Optional per-tool constraints to scope permissions and enforce safety
    #[serde(default)]
    pub constraints: IndexMap<String, ToolConstraints>,
    /// MCP-specific policy configuration
    #[serde(default)]
    pub mcp: McpPolicyStore,
    /// Explicit remembered approvals for future prompts in this workspace
    #[serde(default)]
    pub approval_cache: ApprovalCacheConfig,
}

impl Default for ToolPolicyConfig {
    fn default() -> Self {
        Self {
            version: 1,
            available_tools: Vec::new(),
            policies: IndexMap::new(),
            constraints: IndexMap::new(),
            mcp: McpPolicyStore::default(),
            approval_cache: ApprovalCacheConfig::default(),
        }
    }
}

/// Persisted approval cache stored alongside tool policies
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalCacheConfig {
    /// Stable approval keys that should bypass future prompts
    #[serde(default)]
    pub allowed: IndexSet<String>,
    /// Shell command prefixes that should bypass future prompts in the same scope
    #[serde(default)]
    pub prefixes: IndexSet<String>,
    /// Regex patterns matched against approval keys for advanced manual policy tuning
    #[serde(default)]
    pub regexes: IndexSet<String>,
    /// Recorded epoch seconds per entry, keyed by the entry text across the
    /// collections above. Entries persisted before stamps existed have no
    /// stamp until the first prune stamps them as recorded then, so they
    /// get one full TTL of grace instead of expiring silently on upgrade.
    #[serde(default)]
    pub recorded_at: IndexMap<String, i64>,
}

/// Maximum remembered approval entries per cache collection. Unbounded growth
/// turned `tool-policy.json` into a multi-hundred-kilobyte file after a few
/// long sessions (see session-vtcode-20260925T234343Z: 294 KB). Oldest
/// insertions are dropped first so recent approvals survive.
pub const APPROVAL_CACHE_MAX_ENTRIES: usize = 256;

/// How long a remembered approval keeps bypassing prompts. Friction that
/// was deliberately traded away is re-earned on a delay: after this TTL a
/// pattern must be approved again before it bypasses.
pub const APPROVAL_CACHE_TTL_SECS: i64 = 30 * 24 * 60 * 60;

/// Which collection of [`ApprovalCacheConfig`] an entry belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApprovalCacheKind {
    /// Exact approval key (`allowed`).
    Allowed,
    /// Shell command prefix (`prefixes`).
    Prefix,
    /// Approval-key regex (`regexes`).
    Regex,
}

/// One remembered approval with its recording time, for management surfaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalCacheEntry {
    pub kind: ApprovalCacheKind,
    pub key: String,
    /// Epoch seconds when recorded; `None` until a prune stamps the entry.
    #[serde(default)]
    pub recorded_at: Option<i64>,
}

/// Current Unix epoch seconds (0 if the system clock is before the epoch).
#[must_use]
pub fn epoch_secs_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

impl ApprovalCacheConfig {
    /// Clear every collection and stamp, the single clear owner for the cache.
    pub fn clear(&mut self) {
        self.allowed.clear();
        self.prefixes.clear();
        self.regexes.clear();
        self.recorded_at.clear();
    }

    /// Record (or refresh) when `key` was approved.
    pub fn stamp(&mut self, key: &str, now: i64) {
        self.recorded_at.insert(key.to_owned(), now);
    }

    /// Drop entries recorded before `now - APPROVAL_CACHE_TTL_SECS`, stamp
    /// undated legacy entries as recorded at `now`, and drop stamps whose
    /// entry no longer exists. Returns `true` when anything changed.
    pub fn prune_expired(&mut self, now: i64) -> bool {
        let cutoff = now.saturating_sub(APPROVAL_CACHE_TTL_SECS);
        let mut changed = false;
        for collection in [&mut self.allowed, &mut self.prefixes, &mut self.regexes] {
            let mut missing: Vec<String> = Vec::new();
            for key in collection.iter() {
                let Some(stamped_at) = self.recorded_at.get(key) else {
                    missing.push(key.clone());
                    continue;
                };
                if *stamped_at < cutoff {
                    missing.push(key.clone());
                }
            }
            // `missing` holds legacy-undated keys to stamp now; expired keys
            // are removed below via retain against the cutoff.
            for key in &missing {
                if !self.recorded_at.contains_key(key) {
                    self.recorded_at.insert(key.clone(), now);
                    changed = true;
                }
            }
            let before = collection.len();
            collection.retain(|key| self.recorded_at.get(key).is_none_or(|stamped_at| *stamped_at >= cutoff));
            changed |= collection.len() != before;
        }
        changed | self.drop_orphan_stamps()
    }

    /// Every entry across the collections, in collection order, with its
    /// recorded stamp when one exists. The read model behind approval
    /// management surfaces; `recorded_at` is `None` only for entries
    /// persisted before stamps existed and not yet stamped by a prune.
    #[must_use]
    pub fn entries(&self) -> Vec<ApprovalCacheEntry> {
        let mut entries = Vec::with_capacity(self.allowed.len() + self.prefixes.len() + self.regexes.len());
        for (kind, collection) in [
            (ApprovalCacheKind::Allowed, &self.allowed),
            (ApprovalCacheKind::Prefix, &self.prefixes),
            (ApprovalCacheKind::Regex, &self.regexes),
        ] {
            for key in collection {
                entries.push(ApprovalCacheEntry {
                    kind,
                    key: key.clone(),
                    recorded_at: self.recorded_at.get(key).copied(),
                });
            }
        }
        entries
    }

    /// Drop stamps whose entry is in none of the collections.
    fn drop_orphan_stamps(&mut self) -> bool {
        let before = self.recorded_at.len();
        self.recorded_at
            .retain(|key, _| self.allowed.contains(key) || self.prefixes.contains(key) || self.regexes.contains(key));
        self.recorded_at.len() != before
    }

    /// Drop the oldest entries so each collection stays within
    /// [`APPROVAL_CACHE_MAX_ENTRIES`]. Returns `true` when anything was trimmed.
    pub fn trim_to_budget(&mut self) -> bool {
        let mut trimmed = false;
        for collection in [&mut self.allowed, &mut self.prefixes, &mut self.regexes] {
            while collection.len() > APPROVAL_CACHE_MAX_ENTRIES {
                let _ = collection.shift_remove_index(0);
                trimmed = true;
            }
        }
        trimmed | self.drop_orphan_stamps()
    }
}

/// Handler for tool permission prompts
///
/// This trait allows different UI modes (CLI, TUI) to provide their own
/// implementation for prompting users about tool execution.
pub trait PermissionPromptHandler: Send + Sync {
    /// Prompt the user for tool execution permission
    fn prompt_tool_permission(&mut self, tool_name: &str) -> Result<ToolExecutionDecision>;
}

/// Scoped, optional constraints for a tool to align with safe defaults
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolConstraints {
    /// Whitelisted modes for tools that support modes (e.g., 'terminal')
    #[serde(default)]
    pub allowed_modes: Option<Vec<String>>,
    /// Cap on results for list/search-like tools
    #[serde(default)]
    pub max_results_per_call: Option<usize>,
    /// Cap on items scanned for file listing
    #[serde(default)]
    pub max_items_per_call: Option<usize>,
    /// Default response format if unspecified by caller
    #[serde(default)]
    pub default_response_format: Option<String>,
    /// Cap maximum bytes when reading files
    #[serde(default)]
    pub max_bytes_per_read: Option<usize>,
    /// Cap maximum bytes when fetching over the network
    #[serde(default)]
    pub max_response_bytes: Option<usize>,
    /// Allowed URL schemes for network tools
    #[serde(default)]
    pub allowed_url_schemes: Option<Vec<String>>,
    /// Denied URL hosts or suffixes for network tools
    #[serde(default)]
    pub denied_url_hosts: Option<Vec<String>>,
}
