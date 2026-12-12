//! Tests shared by the MCP integration test binaries. Each binary that
//! needs them declares `mod common;`, so these run once per binary exactly
//! as the formerly duplicated copies did.

use hashbrown::HashMap;
use vtcode_core::config::mcp::{
    McpClientConfig, McpProviderConfig, McpStdioServerConfig, McpTransportConfig, McpUiMode,
};

#[test]
fn test_mcp_config_defaults() {
    let config = McpClientConfig::default();

    assert!(!config.enabled);
    assert_eq!(config.ui.mode, McpUiMode::Compact);
    assert_eq!(config.ui.max_events, 50);
    assert!(config.ui.show_provider_names);
    assert_eq!(config.max_concurrent_connections, 5);
    assert_eq!(config.request_timeout_seconds, 30);
    assert_eq!(config.retry_attempts, 3);
    assert!(config.startup_timeout_seconds.is_none());
    assert!(config.tool_timeout_seconds.is_none());
    assert!(config.experimental_use_rmcp_client);
    assert!(config.providers.is_empty());
}

#[test]
fn test_provider_environment_variables() {
    let mut env_vars = HashMap::new();
    drop(env_vars.insert("API_KEY".to_string(), "secret_key".to_string()));
    drop(env_vars.insert("DEBUG".to_string(), "true".to_string()));

    let provider_config = McpProviderConfig {
        name: "test_provider".to_string(),
        transport: McpTransportConfig::Stdio(McpStdioServerConfig {
            command: "test_command".to_string(),
            args: vec![],
            working_directory: None,
        }),
        env: env_vars,
        enabled: true,
        max_concurrent_requests: 1,
        startup_timeout_ms: None,
        sandbox: None,
    };

    assert_eq!(provider_config.env.len(), 2);
    assert_eq!(provider_config.env.get("API_KEY"), Some(&"secret_key".to_string()));
    assert_eq!(provider_config.env.get("DEBUG"), Some(&"true".to_string()));
}
