//! External ACP agent configuration (`[agent.external_acp]`).
//!
//! Applies when `agent.provider` names an external ACP preset (`antigravity`,
//! `copilot-cli`, ...). The vendor binary owns its own model catalog, tools,
//! credentials and quota; these settings only shape how VT Code launches it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgentExternalAcpConfig {
    /// Executable to launch. Unset uses the preset default (`agy`, `copilot`, ...).
    /// Repository-controlled configuration cannot set this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Arguments that replace the preset's default arguments. Derived flags
    /// (sandbox, model, reasoning effort) are still appended unless already
    /// present. Repository-controlled configuration cannot set this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// Model for the agent: passed at launch to agents that select models
    /// by flag (Copilot CLI), or applied as the session model config option
    /// to agents that advertise one (Codex ACP). Unset leaves the agent's
    /// own default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Reasoning effort passed at launch to agents that accept it (Copilot
    /// CLI). Changing it takes effect on the next launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// Ask the agent to run its tools in its own sandbox, for agents that
    /// support one. Repository-controlled configuration cannot disable it.
    #[serde(default = "default_external_acp_sandbox")]
    pub sandbox: bool,
    /// Maximum time for the agent to start and complete the ACP handshake.
    #[serde(default = "default_external_acp_startup_timeout_secs")]
    pub startup_timeout_secs: u64,
    /// How long a permission prompt waits before it is answered as a denial.
    #[serde(default = "default_external_acp_permission_timeout_secs")]
    pub permission_timeout_secs: u64,
    /// Extra environment variables for the agent process. The parent
    /// environment is otherwise filtered to a per-agent allowlist. Values are
    /// never logged. Repository-controlled configuration cannot set this.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

impl Default for AgentExternalAcpConfig {
    fn default() -> Self {
        Self {
            command: None,
            args: None,
            model: None,
            reasoning_effort: None,
            sandbox: default_external_acp_sandbox(),
            startup_timeout_secs: default_external_acp_startup_timeout_secs(),
            permission_timeout_secs: default_external_acp_permission_timeout_secs(),
            env: BTreeMap::new(),
        }
    }
}

#[inline]
const fn default_external_acp_sandbox() -> bool {
    true
}

#[inline]
const fn default_external_acp_startup_timeout_secs() -> u64 {
    30
}

#[inline]
const fn default_external_acp_permission_timeout_secs() -> u64 {
    300
}
