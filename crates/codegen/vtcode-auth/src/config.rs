use serde::{Deserialize, Serialize};

#[cfg(feature = "schema")]
use schemars::JsonSchema;

use crate::openrouter_oauth::OpenRouterOAuthConfig;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct AuthConfig {
    #[serde(default)]
    pub openrouter: OpenRouterOAuthConfig,
    #[serde(default)]
    pub copilot: CopilotAuthConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(default)]
pub struct CopilotAuthConfig {
    /// Executable override; allowed only in system, user, or explicitly selected configuration.
    pub command: Option<String>,
    pub host: Option<String>,
    #[serde(default = "default_copilot_available_tools")]
    pub available_tools: Vec<String>,
    #[serde(default)]
    pub excluded_tools: Vec<String>,
    #[serde(default = "default_vtcode_tool_allowlist")]
    pub vtcode_tool_allowlist: Vec<String>,
    pub startup_timeout_secs: u64,
    pub auth_timeout_secs: u64,
}

impl Default for CopilotAuthConfig {
    fn default() -> Self {
        Self {
            command: None,
            host: None,
            available_tools: default_copilot_available_tools(),
            excluded_tools: Vec::new(),
            vtcode_tool_allowlist: default_vtcode_tool_allowlist(),
            startup_timeout_secs: 20,
            auth_timeout_secs: 300,
        }
    }
}

fn default_copilot_available_tools() -> Vec<String> {
    ["view", "glob", "grep"].into_iter().map(str::to_string).collect()
}

fn default_vtcode_tool_allowlist() -> Vec<String> {
    ["exec_command", "write_stdin", "apply_patch", "code_search"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copilot_defaults_match_expected_values() {
        let config = CopilotAuthConfig::default();
        assert!(config.command.is_none());
        assert!(config.host.is_none());
        assert_eq!(config.available_tools, vec!["view", "glob", "grep"]);
        assert!(config.excluded_tools.is_empty());
        assert_eq!(config.vtcode_tool_allowlist, vec!["exec_command", "write_stdin", "apply_patch", "code_search"]);
        assert_eq!(config.startup_timeout_secs, 20);
        assert_eq!(config.auth_timeout_secs, 300);
    }
}
