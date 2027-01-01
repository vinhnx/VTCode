//! Risk scoring system for tool execution

use crate::config::constants::tools;
use crate::tools::tool_intent::ToolIntent;
use serde::{Deserialize, Serialize};

/// Risk level classification for tools
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RiskLevel {
    /// Read-only operations with no side effects
    Low,

    /// Operations that create/modify data but within trusted boundaries
    Medium,

    /// Operations with potentially destructive effects or external access
    High,

    /// Operations that could compromise system security
    Critical,
}

impl RiskLevel {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
}

impl std::fmt::Display for RiskLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where a tool comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolSource {
    Internal,
    Mcp,
    Acp,
}

impl ToolSource {
    /// Risk weight in percent: tools from outside the process count for more.
    const fn risk_percent(self) -> u32 {
        match self {
            Self::Internal => 100,
            Self::Mcp => 150,
            Self::Acp => 120,
        }
    }
}

/// Every score is scaled down because the workspace passed the trust prompt.
const TRUSTED_WORKSPACE_PERCENT: u32 = 60;

/// Risk of a tool call. Without an intent only the tool's own risk counts.
pub(crate) fn calculate_risk(tool_name: &str, source: ToolSource, intent: Option<&ToolIntent>) -> RiskLevel {
    let mut score = base_risk_for_tool(tool_name);
    if intent.is_some_and(|intent| intent.destructive) {
        score += 30;
    }
    if intent.is_some_and(|intent| intent.mutating) {
        score += 15;
    }
    if is_network_tool(tool_name) {
        score += 10;
    }
    match score * source.risk_percent() / 100 * TRUSTED_WORKSPACE_PERCENT / 100 {
        0..=25 => RiskLevel::Low,
        26..=50 => RiskLevel::Medium,
        51..=75 => RiskLevel::High,
        _ => RiskLevel::Critical,
    }
}

/// Whether a tool name performs outbound network access.
///
/// Centralizes the network-tool set so policy auto-approval, risk scoring,
/// and the safety gateway stay in agreement.
pub(crate) fn is_network_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        tools::WEB_SEARCH
            | tools::WEB_FETCH
            | tools::FETCH_URL
            | tools::MCP_CONNECT_SERVER
            | tools::MCP_DISCONNECT_SERVER
    ) || matches!(tool_name, "mcp:connect" | "mcp:disconnect")
}

/// Base risk score for common tools
fn base_risk_for_tool(tool_name: &str) -> u32 {
    match tool_name {
        // Read-only tools (base: 0)
        tools::READ_FILE
        | tools::CODE_SEARCH
        | tools::MCP_SEARCH_TOOLS
        | tools::MCP_GET_TOOL_DETAILS
        | tools::MCP_LIST_SERVERS => 0,

        // Safe metadata tools (base: 5)
        "file_info" | "status" | "logs" => 5,

        // Write tools (base: 20)
        tools::WRITE_FILE | tools::EDIT_FILE | tools::CREATE_FILE => 20,

        // Potentially risky write operations (base: 25)
        tools::APPLY_PATCH | tools::DELETE_FILE => 25,

        // Skill loading can cross from untrusted model-selected content
        // into executable or native-backed implementations. Keep it out
        // of the low-risk auto-approval path even in trusted workspaces.
        tools::LOAD_SKILL => 60,

        // Computer use drives real input targets. Keep it out of the
        // low-risk auto-approval path in every workspace: the per-turn
        // human approval must never become an automatic Allow.
        tools::COMPUTER_USE => 60,

        // PTY/interactive commands (base: 35)
        tools::CREATE_PTY_SESSION | tools::RUN_PTY_CMD | tools::SEND_PTY_INPUT | tools::UNIFIED_EXEC => 35,

        // Network operations (base: 40)
        tools::WEB_SEARCH
        | tools::WEB_FETCH
        | tools::FETCH_URL
        | tools::MCP_CONNECT_SERVER
        | tools::MCP_DISCONNECT_SERVER
        | "mcp:connect"
        | "mcp:disconnect" => 40,

        // MCP tools (default to medium risk)
        _ if tool_name.starts_with("mcp_") => 30,

        // Unknown tools default to medium-high risk
        _ => 35,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::tool_intent::classify_tool_intent;

    fn own_risk(tool_name: &str) -> RiskLevel {
        calculate_risk(tool_name, ToolSource::Internal, None)
    }

    #[test]
    fn only_plain_reads_are_auto_approvable() {
        assert_eq!(own_risk(tools::READ_FILE), RiskLevel::Low);
        for tool in [
            tools::COMPUTER_USE,
            tools::LOAD_SKILL,
            tools::WEB_FETCH,
            "mcp:connect",
            "mcp:disconnect",
        ] {
            assert!(own_risk(tool) > RiskLevel::Low, "{tool} must not be auto-approved");
        }
    }

    #[test]
    fn effects_and_outside_sources_raise_the_risk() {
        let delete = classify_tool_intent(tools::DELETE_FILE, &serde_json::json!({"path": "a"}));
        assert_eq!(own_risk(tools::DELETE_FILE), RiskLevel::Low);
        assert_eq!(calculate_risk(tools::DELETE_FILE, ToolSource::Internal, Some(&delete)), RiskLevel::Medium);
        assert_eq!(own_risk("mcp_tool"), RiskLevel::Low);
        assert_eq!(calculate_risk("mcp_tool", ToolSource::Mcp, None), RiskLevel::Medium);
    }

    #[test]
    fn test_network_tools_are_classified() {
        for tool in [
            tools::WEB_FETCH,
            tools::WEB_SEARCH,
            tools::FETCH_URL,
            "mcp:connect",
            "mcp:disconnect",
        ] {
            assert!(is_network_tool(tool), "{tool}");
        }
        assert!(!is_network_tool(tools::CODE_SEARCH));
        assert!(!is_network_tool(tools::READ_FILE));
    }
}
