use super::*;

#[test]
fn test_mcp_config_defaults() {
    let config = McpClientConfig::default();
    assert!(!config.enabled);
    assert_eq!(config.ui.mode, McpUiMode::Compact);
    assert_eq!(config.ui.max_events, 50);
    assert!(config.ui.show_provider_names);
    assert!(config.ui.renderers.is_empty());
    assert_eq!(config.ui.apps, McpUiAppsTier::Off);
    assert_eq!(config.max_concurrent_connections, 5);
    assert_eq!(config.request_timeout_seconds, 30);
    assert_eq!(config.retry_attempts, 3);
    assert!(!config.lifecycle.allow_model_control);
    assert!(config.providers.is_empty());
    assert!(!config.requirements.enforce);
    assert!(config.requirements.allowed_stdio_commands.is_empty());
    assert!(config.requirements.allowed_http_endpoints.is_empty());
    assert!(!config.server.enabled);
    assert!(!config.allowlist.enforce);
    assert!(config.allowlist.default.tools.is_none());
}

#[test]
fn test_ui_apps_tier_advertises_only_interactive() {
    assert!(!McpUiAppsTier::Off.advertises_ui_extension());
    assert!(!McpUiAppsTier::Static.advertises_ui_extension());
    assert!(McpUiAppsTier::Interactive.advertises_ui_extension());
}

#[test]
fn test_ui_apps_tier_serde_names() {
    for (tier, name) in [
        (McpUiAppsTier::Off, "off"),
        (McpUiAppsTier::Static, "static"),
        (McpUiAppsTier::Interactive, "interactive"),
    ] {
        let value = serde_json::to_value(tier).expect("serialize tier");
        assert_eq!(value, serde_json::Value::String(name.to_string()));
        let round_trip: McpUiAppsTier = serde_json::from_value(value).expect("deserialize tier");
        assert_eq!(round_trip, tier);
        assert_eq!(tier.to_string(), name);
    }
    let ui: McpUiConfig = toml::from_str("mode = \"full\"\n").expect("partial ui table");
    assert_eq!(ui.apps, McpUiAppsTier::Off);
    let ui: McpUiConfig = toml::from_str("apps = \"static\"\n").expect("apps key");
    assert_eq!(ui.apps, McpUiAppsTier::Static);
}

#[test]
fn test_allowlist_pattern_matching() {
    let patterns = vec!["get_*".to_string(), "convert_timezone".to_string()];
    assert!(pattern_matches(&patterns, "get_current_time"));
    assert!(pattern_matches(&patterns, "convert_timezone"));
    assert!(!pattern_matches(&patterns, "delete_timezone"));
}

#[test]
fn test_allowlist_provider_override() {
    let mut config = McpAllowListConfig {
        enforce: true,
        default: McpAllowListRules {
            tools: Some(vec!["get_*".to_string()]),
            ..Default::default()
        },
        ..Default::default()
    };

    let provider_rules = McpAllowListRules {
        tools: Some(vec!["list_*".to_string()]),
        ..Default::default()
    };
    config.providers.insert("context7".to_string(), provider_rules);

    assert!(config.is_tool_allowed("context7", "list_documents"));
    assert!(!config.is_tool_allowed("context7", "get_current_time"));
    assert!(config.is_tool_allowed("other", "get_timezone"));
    assert!(!config.is_tool_allowed("other", "list_documents"));
}

#[test]
fn test_allowlist_resource_override() {
    let mut config = McpAllowListConfig {
        enforce: true,
        default: McpAllowListRules {
            resources: Some(vec!["docs/**/*".to_string()]),
            ..Default::default()
        },
        ..Default::default()
    };

    let provider_rules = McpAllowListRules {
        resources: Some(vec!["journals/*".to_string()]),
        ..Default::default()
    };
    config.providers.insert("context7".to_string(), provider_rules);

    assert!(config.is_resource_allowed("context7", "journals/2024"));
    assert!(config.is_resource_allowed("other", "docs/config/config.md"));
    assert!(config.is_resource_allowed("other", "docs/guides/zed-acp.md"));
    assert!(!config.is_resource_allowed("other", "journals/2023"));
}

/// Files written before these keys were declared unenforced must keep loading,
/// and the keys must not change what the enforced ones allow.
#[test]
fn unenforced_allowlist_keys_still_parse_without_affecting_tools() {
    let config: McpAllowListConfig = toml::from_str(
        r#"
            enforce = true

            [default]
            logging = ["mcp.tool_execution"]

            [providers.context7]
            tools = ["search_*"]
            prompts = ["plan"]
            logging = ["audit"]
            configuration = { provider = ["max_concurrent_requests"] }
        "#,
    )
    .expect("legacy allowlist parses");

    assert!(config.is_tool_allowed("context7", "search_docs"));
    assert!(!config.is_tool_allowed("context7", "plan"));
    assert!(!config.is_tool_allowed("other", "mcp.tool_execution"));
}

#[test]
fn test_mcp_ui_renderer_resolution() {
    let mut config = McpUiConfig::default();
    config.renderers.insert("context7".to_string(), McpRendererProfile::Context7);
    config
        .renderers
        .insert("sequential-thinking".to_string(), McpRendererProfile::SequentialThinking);

    assert_eq!(config.renderer_for_tool("mcp_context7_lookup"), Some(McpRendererProfile::Context7));
    assert_eq!(config.renderer_for_tool("mcp_context7lookup"), Some(McpRendererProfile::Context7));
    assert_eq!(config.renderer_for_tool("mcp_sequentialthinking_run"), Some(McpRendererProfile::SequentialThinking));
    assert_eq!(
        config.renderer_for_identifier("sequential-thinking-analyze"),
        Some(McpRendererProfile::SequentialThinking)
    );
    assert_eq!(config.renderer_for_tool("mcp_unknown"), None);
}
