//! Agent Card for A2A Protocol
//!
//! Implements the Agent Card structure used for agent discovery and capability
//! advertisement, typically served at `/.well-known/agent-card.json`.

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};

/// A2A Protocol version
const A2A_PROTOCOL_VERSION: &str = "1.0";

/// Agent Card - metadata describing an A2A agent
///
/// Agent Cards are used for agent discovery. They are typically served at
/// `/.well-known/agent-card.json` and describe the agent's identity, capabilities,
/// and security requirements.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCard {
    /// The version of the A2A protocol supported
    pub protocol_version: String,
    /// Agent name
    pub name: String,
    /// Agent description
    pub description: String,
    /// Agent version
    pub version: String,
    /// The preferred endpoint URL for the agent's A2A service
    pub url: String,
    /// Organization/provider details
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<AgentProvider>,
    /// Features supported by this agent
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<AgentCapabilities>,
    /// Default supported input MIME types
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub default_input_modes: Vec<String>,
    /// Default supported output MIME types
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub default_output_modes: Vec<String>,
    /// List of specific skills/capabilities
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub skills: Vec<AgentSkill>,
    /// Security schemes following OpenAPI specification
    #[serde(skip_serializing_if = "Option::is_none")]
    security_schemes: Option<HashMap<String, serde_json::Value>>,
    /// Security requirements
    #[serde(skip_serializing_if = "Option::is_none")]
    security: Option<Vec<HashMap<String, Vec<String>>>>,
    /// Whether a more detailed card is available post-authentication
    #[serde(skip_serializing_if = "Option::is_none")]
    supports_authenticated_extended_card: Option<bool>,
    /// JWS signatures for card verification
    #[serde(skip_serializing_if = "Option::is_none")]
    signatures: Option<Vec<AgentCardSignature>>,
}

impl AgentCard {
    /// Create a new Agent Card with required fields
    fn new(name: impl Into<String>, description: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            protocol_version: A2A_PROTOCOL_VERSION.to_string(),
            name: name.into(),
            description: description.into(),
            version: version.into(),
            url: String::new(),
            provider: None,
            capabilities: None,
            default_input_modes: vec!["text/plain".to_string()],
            default_output_modes: vec!["text/plain".to_string()],
            skills: Vec::new(),
            security_schemes: None,
            security: None,
            supports_authenticated_extended_card: None,
            signatures: None,
        }
    }

    /// Create a default VT Code agent card
    pub fn vtcode_default(url: impl Into<String>) -> Self {
        let mut card = Self::new(
            "vtcode-agent",
            "VT Code AI coding agent - a terminal-based coding assistant supporting multiple LLM providers",
            env!("CARGO_PKG_VERSION"),
        );
        card.url = url.into();
        card.provider = Some(AgentProvider {
            organization: "VT Code".to_string(),
            url: Some("https://github.com/vinhnx/vtcode".to_string()),
        });
        card.capabilities = Some(AgentCapabilities {
            streaming: true,
            push_notifications: false,
            state_transition_history: true,
            extensions: Vec::new(),
        });
        card.default_input_modes = vec!["text/plain".to_string(), "application/json".to_string()];
        card.default_output_modes = vec![
            "text/plain".to_string(),
            "application/json".to_string(),
            "text/markdown".to_string(),
        ];
        card
    }

    /// Advertise bearer-token authentication for protected agent endpoints.
    pub fn with_bearer_auth(mut self) -> Self {
        drop(
            self.security_schemes
                .get_or_insert_with(HashMap::new)
                .insert("bearerAuth".to_string(), serde_json::json!({"type": "http", "scheme": "bearer"})),
        );

        let requirements = self.security.get_or_insert_with(Vec::new);
        if !requirements.iter().any(|requirement| requirement.contains_key("bearerAuth")) {
            let mut requirement = HashMap::new();
            drop(requirement.insert("bearerAuth".to_string(), Vec::new()));
            requirements.push(requirement);
        }

        self
    }

    /// Set the URL
    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    /// Set the provider
    pub fn with_provider(mut self, provider: AgentProvider) -> Self {
        self.provider = Some(provider);
        self
    }

    /// Set the capabilities
    pub fn with_capabilities(mut self, capabilities: AgentCapabilities) -> Self {
        self.capabilities = Some(capabilities);
        self
    }

    /// Add a skill
    pub fn add_skill(mut self, skill: AgentSkill) -> Self {
        self.skills.push(skill);
        self
    }
}

/// Agent provider/organization details
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentProvider {
    /// Organization name
    pub organization: String,
    /// Organization URL
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Agent capabilities declaration
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentCapabilities {
    /// Whether streaming via SSE is supported
    #[serde(default)]
    pub streaming: bool,
    /// Whether push notifications are supported
    #[serde(default)]
    pub push_notifications: bool,
    /// Whether state transition history is maintained
    #[serde(default)]
    pub state_transition_history: bool,
    /// List of supported extensions
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub extensions: Vec<String>,
}

impl AgentCapabilities {
    /// Create capabilities with streaming enabled
    pub fn with_streaming() -> Self {
        Self { streaming: true, ..Default::default() }
    }
}

/// A specific capability/skill of an agent
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSkill {
    /// Unique skill identifier
    id: String,
    /// Human-readable skill name
    pub name: String,
    /// Skill description
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Tags for categorization
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tags: Vec<String>,
    /// Example inputs/outputs
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    examples: Vec<SkillExample>,
    /// Input modes specific to this skill
    #[serde(skip_serializing_if = "Option::is_none")]
    input_modes: Option<Vec<String>>,
    /// Output modes specific to this skill
    #[serde(skip_serializing_if = "Option::is_none")]
    output_modes: Option<Vec<String>>,
}

/// Example input/output for a skill
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillExample {
    /// Example input
    input: String,
    /// Example output
    output: String,
}

/// Agent Card signature for verification
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCardSignature {
    /// Algorithm used
    algorithm: String,
    /// Key ID
    key_id: String,
    /// The signature value
    signature: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_agent_card_creation() {
        let card = AgentCard::new("test-agent", "A test agent", "1.0.0");
        assert_eq!(card.name, "test-agent");
        assert_eq!(card.protocol_version, A2A_PROTOCOL_VERSION);
    }

    #[test]
    fn test_vtcode_default_card() {
        let card = AgentCard::vtcode_default("http://localhost:8080");
        assert_eq!(card.name, "vtcode-agent");
        assert_eq!(card.url, "http://localhost:8080");
        let capabilities = card.capabilities.as_ref().expect("vtcode card declares capabilities");
        assert!(capabilities.streaming);
        assert!(!capabilities.push_notifications);
    }

    #[test]
    fn test_agent_card_serialization() {
        let card = AgentCard::vtcode_default("http://localhost:8080");
        let json = serde_json::to_string_pretty(&card).expect("serialize");
        assert!(json.contains("\"protocolVersion\""));
        assert!(json.contains("vtcode-agent"));
    }
}
