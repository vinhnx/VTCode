//! VT Code plugin manifest implementation
//!
//! This module implements the VT Code plugin manifest format
//! with support for commands, agents, skills, hooks, MCP, and LSP servers.

use hashbrown::HashMap;

use serde::{Deserialize, Serialize};

/// Author information for plugin manifests
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PluginAuthor {
    pub(crate) name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) url: Option<String>,
}

/// VT Code plugin manifest
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PluginManifest {
    /// Required: Unique identifier (kebab-case, no spaces)
    pub(crate) name: String,

    /// Semantic version
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) version: Option<String>,

    /// Brief description of plugin purpose
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) description: Option<String>,

    /// Author information
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) author: Option<PluginAuthor>,

    /// Documentation URL
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) homepage: Option<String>,

    /// Source code URL
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) repository: Option<String>,

    /// License identifier
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) license: Option<String>,

    /// Discovery tags
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) keywords: Option<Vec<String>>,

    /// Additional command files/directories
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) commands: Option<Vec<String>>,

    /// Additional agent files
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) agents: Option<Vec<String>>,

    /// Additional skill directories
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) skills: Option<Vec<String>>,

    /// Hook config path or inline config
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hooks: Option<HookConfig>,

    /// MCP config path or inline config
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mcp_servers: Option<McpServerConfig>,

    /// Output style files/directories
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) output_styles: Option<Vec<String>>,

    /// LSP server configuration
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) lsp_servers: Option<LspServerConfig>,
}

/// Hook configuration for event handling
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum HookConfig {
    /// Path to hook configuration file
    Path(String),
    /// Inline hook configuration
    Inline(HookConfiguration),
}

/// MCP server configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum McpServerConfig {
    /// Path to MCP configuration file
    Path(String),
    /// Inline MCP server configuration
    Inline(HashMap<String, McpServerDefinition>),
}

/// LSP server configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum LspServerConfig {
    /// Path to LSP configuration file
    Path(String),
    /// Inline LSP server configuration
    Inline(HashMap<String, LspServerDefinition>),
}

/// Hook configuration structure
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HookConfiguration {
    pub(crate) hooks: HashMap<String, Vec<HookDefinition>>,
}

/// Individual hook definition
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HookDefinition {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) matcher: Option<String>,
    pub(crate) hooks: Vec<HookAction>,
}

/// Hook action types
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type")]
pub enum HookAction {
    #[serde(rename = "command")]
    Command { command: String },
    #[serde(rename = "prompt")]
    Prompt { prompt: String },
    #[serde(rename = "agent")]
    Agent { agent: String },
}

/// MCP server definition
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct McpServerDefinition {
    pub(crate) command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) args: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) env: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cwd: Option<String>,
}

/// LSP server definition
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LspServerDefinition {
    pub(crate) command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) args: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) env: Option<HashMap<String, String>>,
    pub(crate) extension_to_language: HashMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) transport: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) initialization_options: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) settings: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) workspace_folder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) startup_timeout: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) shutdown_timeout: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) restart_on_crash: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) max_restarts: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) logging_config: Option<LspLoggingConfig>,
}

/// LSP logging configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LspLoggingConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) args: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) env: Option<HashMap<String, String>>,
}
