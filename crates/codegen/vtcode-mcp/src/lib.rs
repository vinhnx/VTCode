#![allow(
    clippy::large_futures,
    missing_docs,
    dead_code,
    unused_imports,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
//! Model Context Protocol (MCP) client management.
//!
//! This crate adapts reference MCP client, server, and type definitions
//! from [openai/codex] to integrate them with VT Code's multi-provider
//! configuration model (Apache-2.0). Copyright 2025 OpenAI. See the
//! repository `THIRD-PARTY-NOTICES` file for the full license text and
//! attribution.
//!
//! The VT Code-specific surface (allow lists, tool indexing, status
//! reporting) is original; only the protocol interaction layer mirrors
//! Codex' `mcp-client` crate.
//!
//! [openai/codex]: https://github.com/openai/codex

mod client;
pub mod connection_pool;
pub(crate) mod conversion;
pub mod enhanced_config;
pub mod errors;
mod provider;
mod rmcp_client;
pub mod rmcp_transport;
mod sandbox_context;
pub(crate) mod schema;
pub mod tool_discovery;
pub mod tool_discovery_cache;
pub mod traits;
pub mod trust;
pub mod types;
pub(crate) mod utils;

pub use client::McpClient;

pub(crate) use connection_pool::{
    ConnectionPoolStats, McpConnectionPool, McpPoolError, PooledMcpManager, PooledMcpStats,
};
pub use errors::{
    ErrorCode, McpResult, configuration_error, initialization_timeout, provider_not_found, provider_unavailable,
    schema_invalid, tool_invocation_failed, tool_not_found,
};
pub use provider::McpProvider;
pub(crate) use rmcp_client::RmcpClient;
pub use rmcp_transport::{
    HttpTransport, create_http_transport, create_stdio_transport, create_stdio_transport_with_stderr,
};
pub use sandbox_context::McpSandboxContext;
pub(crate) use schema::{validate_against_schema, validate_tool_input};
pub use tool_discovery::{DetailLevel, ToolDiscovery, ToolDiscoveryResult};
pub use traits::{McpElicitationHandler, McpToolExecutor};
pub use trust::{MAX_UNTRUSTED_MCP_DESCRIPTION_BYTES, render_untrusted_mcp_description};
pub use types::{
    FileParamSchemaEntry, FileUploadResult, MCP_APP_DISCLOSURE_KEY, MCP_APP_SUPPRESSED_KEY, MCP_UI_EXTENSION_ID,
    MCP_UI_RESOURCE_MIME_TYPE, MCP_UI_RESOURCE_SCHEME, McpAppDisclosure, McpClientStatus, McpElicitationRequest,
    McpElicitationResponse, McpPromptDetail, McpPromptInfo, McpResourceData, McpResourceInfo, McpToolInfo,
    McpToolVisibility, McpUiResourceMeta, McpUiToolMeta, OPENAI_FILE_PARAMS_META_KEY, OPENAI_FILE_PARAMS_VALUE,
    ProvidedFilePayload, disclose_app_resource, parse_ui_resource_meta,
};
pub(crate) use utils::{
    LOCAL_TIMEZONE_ENV_VAR, TIMEZONE_ARGUMENT, TZ_ENV_VAR, apply_ui_extension_gate, build_headers,
    detect_local_timezone, ensure_timezone_argument, reject_unsupported_ui_apps_tier, schema_requires_field,
};

use anyhow::{Result, anyhow};
use hashbrown::HashMap;
pub use rmcp::model::{ElicitationAction, MetaObject, ResourceContents};
use std::ffi::OsString;
use std::fmt::Write;

/// MCP protocol version constants
///
/// The opening-offer version comes from the typed rmcp counterpart
/// (`rmcp_client::latest_protocol_version`); this list is the wire-visible
/// vocabulary for config validation and is pinned to rmcp's known versions by
/// `supported_protocol_versions_cover_known_rmcp_versions_newest_first`.
pub(crate) const SUPPORTED_PROTOCOL_VERSIONS: &[&str] =
    &["2026-07-28", "2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Convert any serializable type to rmcp model type via JSON serialization
pub(crate) fn convert_to_rmcp<T, U>(value: T) -> Result<U>
where
    T: serde::Serialize,
    U: serde::de::DeserializeOwned,
{
    let json = serde_json::to_value(value)?;
    serde_json::from_value(json).map_err(|err| anyhow!(err))
}

pub(crate) fn create_env_for_mcp_server(extra_env: Option<HashMap<OsString, OsString>>) -> HashMap<OsString, OsString> {
    DEFAULT_ENV_VARS
        .iter()
        .filter_map(|var| std::env::var_os(var).map(|value| (OsString::from(*var), value)))
        .chain(extra_env.unwrap_or_default())
        .collect()
}

/// Validate MCP configuration settings
pub fn validate_mcp_config(config: &vtcode_config::mcp::McpClientConfig) -> Result<()> {
    // Validate server configuration if enabled
    if config.server.enabled {
        // Validate port range
        if config.server.port == 0 {
            return Err(anyhow::anyhow!("Invalid server port: {}", config.server.port));
        }

        // Validate bind address
        if config.server.bind_address.is_empty() {
            return Err(anyhow::anyhow!("Server bind address cannot be empty"));
        }

        // Validate security settings if auth is enabled
        if config.security.auth_enabled && config.security.api_key_env.is_none() {
            return Err(anyhow::anyhow!("API key environment variable must be set when auth is enabled"));
        }
    }

    // Validate timeouts
    if let Some(startup_timeout) = config.startup_timeout_seconds
        && startup_timeout > 300
    {
        // Max 5 minutes
        return Err(anyhow::anyhow!("Startup timeout cannot exceed 300 seconds"));
    }

    if let Some(tool_timeout) = config.tool_timeout_seconds
        && tool_timeout > 3600
    {
        // Max 1 hour
        return Err(anyhow::anyhow!("Tool timeout cannot exceed 3600 seconds"));
    }

    // Validate provider configurations
    for provider in &config.providers {
        if provider.name.is_empty() {
            return Err(anyhow::anyhow!("MCP provider name cannot be empty"));
        }

        // Validate max_concurrent_requests
        if provider.max_concurrent_requests == 0 {
            return Err(anyhow::anyhow!(
                "Max concurrent requests must be greater than 0 for provider '{}'",
                provider.name
            ));
        }
    }

    Ok(())
}

#[cfg(unix)]
const DEFAULT_ENV_VARS: &[&str] = &[
    "HOME",
    "LOGNAME",
    "PATH",
    "SHELL",
    "USER",
    "__CF_USER_TEXT_ENCODING",
    "LANG",
    "LC_ALL",
    "TERM",
    "TMPDIR",
    "TZ",
];

#[cfg(windows)]
const DEFAULT_ENV_VARS: &[&str] = &[
    // Core path resolution
    "PATH",
    "PATHEXT",
    // Shell and system roots
    "COMSPEC",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    // User context and profiles
    "USERNAME",
    "USERDOMAIN",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    // Program locations
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "PROGRAMDATA",
    // App data and caches
    "LOCALAPPDATA",
    "APPDATA",
    // Temp locations
    "TEMP",
    "TMP",
    // Common shells/pwsh hints
    "POWERSHELL",
    "PWSH",
];

// Helper functions for file-based tool discovery

/// Sanitize a string for use in a filename
pub(crate) fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Format a tool description as Markdown
pub(crate) fn format_tool_markdown(tool: &McpToolInfo) -> String {
    let mut content = String::new();
    let _format_result = write!(content, "# {}\n\n", tool.name);
    let _format_result = write!(content, "**Provider**: {}\n\n", tool.provider);
    content.push_str("## Description\n\n");
    content.push_str(&tool.description);
    content.push_str("\n\n");

    content.push_str("## Input Schema\n\n");
    content.push_str("```json\n");
    content
        .push_str(&serde_json::to_string_pretty(&tool.input_schema).unwrap_or_else(|_| tool.input_schema.to_string()));
    content.push_str("\n```\n\n");

    if let Some(output_schema) = tool.output_schema.as_ref() {
        content.push_str("## Output Schema\n\n");
        content.push_str("```json\n");
        content.push_str(&serde_json::to_string_pretty(output_schema).unwrap_or_else(|_| output_schema.to_string()));
        content.push_str("\n```\n\n");
    }

    // Extract required fields if present
    if let Some(obj) = tool.input_schema.as_object() {
        if let Some(required) = obj.get("required").and_then(|v| v.as_array())
            && !required.is_empty()
        {
            content.push_str("## Required Parameters\n\n");
            for req in required {
                if let Some(name) = req.as_str() {
                    let _format_result = writeln!(content, "- `{name}`");
                }
            }
            content.push('\n');
        }

        // Extract properties descriptions
        if let Some(props) = obj.get("properties").and_then(|v| v.as_object())
            && !props.is_empty()
        {
            content.push_str("## Parameters\n\n");
            for (param_name, param_schema) in props {
                let param_type = param_schema.get("type").and_then(|t| t.as_str()).unwrap_or("any");
                let param_desc = param_schema.get("description").and_then(|d| d.as_str()).unwrap_or("");
                let _format_result = write!(content, "### `{param_name}`\n\n");
                let _format_result = writeln!(content, "- **Type**: {param_type}");
                if !param_desc.is_empty() {
                    let _format_result = writeln!(content, "- **Description**: {param_desc}");
                }
                content.push('\n');
            }
        }
    }

    content.push_str("---\n");
    content.push_str("*Generated automatically for dynamic context discovery.*\n");

    content
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::{LOCAL_TIMEZONE_ENV_VAR, TIMEZONE_ARGUMENT, clear_test_env_override, set_test_env_override};
    use hashbrown::HashMap;
    use rmcp::model::ElicitationAction;
    use serde_json::{Map, Value, json};

    #[cfg(unix)]
    use serial_test::serial;

    #[cfg(unix)]
    use std::os::unix::ffi::OsStringExt;

    struct EnvGuard {
        key: &'static str,
    }

    impl EnvGuard {
        fn set(key: &'static str, value: &str) -> Self {
            set_test_env_override(key, Some(value));
            Self { key }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            clear_test_env_override(self.key);
        }
    }

    #[test]
    fn schema_detection_handles_required_entries() {
        let schema = json!({
            "type": "object",
            "required": [TIMEZONE_ARGUMENT],
            "properties": {
                TIMEZONE_ARGUMENT: { "type": "string" }
            }
        });

        assert!(schema_requires_field(&schema, TIMEZONE_ARGUMENT));
        assert!(!schema_requires_field(&schema, "location"));
    }

    #[test]
    fn ensure_timezone_injects_from_override_env() {
        let _guard = EnvGuard::set(LOCAL_TIMEZONE_ENV_VAR, "Etc/UTC");
        let mut arguments = Map::new();

        ensure_timezone_argument(&mut arguments, true).unwrap();

        assert_eq!(arguments.get(TIMEZONE_ARGUMENT).and_then(Value::as_str), Some("Etc/UTC"));
    }

    #[test]
    fn ensure_timezone_does_not_override_existing_value() {
        let mut arguments = Map::new();
        drop(arguments.insert(TIMEZONE_ARGUMENT.to_string(), Value::String("America/New_York".to_owned())));

        ensure_timezone_argument(&mut arguments, true).unwrap();

        assert_eq!(arguments.get(TIMEZONE_ARGUMENT).and_then(Value::as_str), Some("America/New_York"));
    }

    #[test]
    fn create_env_merges_configured_values() {
        let mut extra_env = HashMap::new();
        drop(extra_env.insert(OsString::from("A"), OsString::from("1")));
        drop(extra_env.insert(OsString::from("B"), OsString::from("2")));

        let env = create_env_for_mcp_server(Some(extra_env));

        assert_eq!(env.get(&OsString::from("A")), Some(&OsString::from("1")));
        assert_eq!(env.get(&OsString::from("B")), Some(&OsString::from("2")));
    }

    #[test]
    #[cfg(unix)]
    #[serial]
    fn create_env_preserves_non_utf8_path() {
        let env_guard = vtcode_commons::env_lock::lock();
        let original_path = std::env::var_os("PATH");
        let non_utf8_path = OsString::from_vec(b"/tmp/alpha:\xFFbeta".to_vec());

        env_guard.set_var("PATH", &non_utf8_path);

        let env = create_env_for_mcp_server(None);

        env_guard.restore_var("PATH", original_path);

        assert_eq!(env.get(&OsString::from("PATH")), Some(&non_utf8_path));
    }

    #[tokio::test]
    async fn convert_to_rmcp_round_trip() {
        use rmcp::model::{ClientCapabilities, Implementation, InitializeRequestParams, RootsCapabilities};

        let mut capabilities = ClientCapabilities::default();
        let mut roots = RootsCapabilities::default();
        roots.list_changed = Some(true);
        capabilities.roots = Some(roots);
        let params = InitializeRequestParams::new(capabilities, Implementation::new("vtcode", "1.0"))
            .with_protocol_version(rmcp::model::ProtocolVersion::V_2026_07_28);

        let converted: InitializeRequestParams = convert_to_rmcp(params.clone()).unwrap();
        // Verify the conversion succeeded by checking the name
        assert_eq!(converted.client_info.name, "vtcode");
        assert_eq!(converted.client_info.version, "1.0");
    }

    #[test]
    fn supported_protocol_versions_cover_known_rmcp_versions_newest_first() {
        let known: Vec<String> = rmcp::model::ProtocolVersion::KNOWN_VERSIONS
            .iter()
            .map(|version| version.to_string())
            .collect();
        let mut known_newest_first = known.clone();
        known_newest_first.reverse();

        assert_eq!(
            SUPPORTED_PROTOCOL_VERSIONS,
            known_newest_first.as_slice(),
            "supported MCP versions must track rmcp's known versions, newest first"
        );
    }

    #[test]
    fn shared_protocol_version_strings_match_typed_rmcp_versions() {
        use crate::rmcp_client::{latest_protocol_version, legacy_fallback_protocol_version, stable_protocol_version};
        use vtcode_config::mcp::{MCP_LEGACY_PROTOCOL_VERSION, MCP_STABLE_PROTOCOL_VERSION};

        // The config crate cannot depend on rmcp, so its wire strings and the
        // typed rmcp versions live in different crates. Pin them here so a
        // single-sided bump fails the build instead of silently changing the
        // version offered to one transport class only.
        assert_eq!(MCP_STABLE_PROTOCOL_VERSION, stable_protocol_version().as_str());
        assert_eq!(MCP_LEGACY_PROTOCOL_VERSION, legacy_fallback_protocol_version().as_str());
        assert_eq!(SUPPORTED_PROTOCOL_VERSIONS[0], latest_protocol_version().as_str());
    }

    #[test]
    fn validate_elicitation_payload_rejects_invalid_content() {
        use crate::rmcp_client::{build_elicitation_validator, validate_elicitation_payload};

        let schema = json!({
            "type": "object",
            "properties": {
                "name": { "type": "string" }
            },
            "required": ["name"]
        });
        let validator = build_elicitation_validator("test", &schema).expect("schema should compile");

        let result = validate_elicitation_payload(
            "test",
            Some(&validator),
            &ElicitationAction::Accept,
            Some(&json!({ "name": 42 })),
        );

        assert!(result.is_err());
    }

    #[test]
    fn validate_elicitation_payload_accepts_valid_content() {
        use crate::rmcp_client::{build_elicitation_validator, validate_elicitation_payload};

        let schema = json!({
            "type": "object",
            "properties": {
                "email": { "type": "string", "format": "email" }
            },
            "required": ["email"]
        });
        let validator = build_elicitation_validator("test", &schema).expect("schema should compile");

        let result = validate_elicitation_payload(
            "test",
            Some(&validator),
            &ElicitationAction::Accept,
            Some(&json!({ "email": "user@example.com" })),
        );

        result.unwrap();
    }

    #[tokio::test]
    async fn provider_max_concurrency_defaults_to_one() {
        use crate::provider::McpProvider;
        use vtcode_config::mcp::{McpProviderConfig, McpStdioServerConfig, McpTransportConfig};

        let config = McpProviderConfig {
            name: "test".into(),
            transport: McpTransportConfig::Stdio(McpStdioServerConfig {
                command: "cat".into(),
                args: vec![],
                working_directory: None,
            }),
            env: HashMap::new(),
            enabled: true,
            max_concurrent_requests: 0,
            startup_timeout_ms: None,
            sandbox: None,
        };

        let provider = McpProvider::connect(config, None, None, false).await.unwrap();
        assert_eq!(provider.semaphore.available_permits(), 1);
    }

    #[test]
    fn directory_to_file_uri_generates_file_scheme() {
        use crate::rmcp_client::directory_to_file_uri;

        let temp_dir = std::env::temp_dir();
        let uri = directory_to_file_uri(temp_dir.as_path()).expect("should create file uri for temp directory");
        assert!(uri.starts_with("file://"));
    }
}
