use super::McpClient;
use super::connection::ConnectTrigger;
use crate::{ElicitationAction, McpElicitationHandler, McpElicitationRequest, McpElicitationResponse};
use anyhow::Result;
use rustc_hash::FxHashMap;
use std::sync::Arc;
use std::time::Duration;
use vtcode_config::mcp::{
    McpClientConfig, McpHttpServerConfig, McpProviderConfig, McpRequirementsConfig, McpStdioServerConfig,
    McpTransportConfig, McpUiAppsTier,
};

fn base_config() -> McpClientConfig {
    McpClientConfig {
        enabled: true,
        requirements: McpRequirementsConfig {
            enforce: true,
            allowed_stdio_commands: vec!["uvx".to_string()],
            allowed_http_endpoints: vec!["https://allowed.example/mcp".to_string()],
        },
        ..McpClientConfig::default()
    }
}

#[test]
fn ui_apps_tier_reports_configured_tier() {
    assert_eq!(McpClient::new(base_config()).ui_apps_tier(), McpUiAppsTier::Off);
    let mut config = base_config();
    config.ui.apps = McpUiAppsTier::Static;
    assert_eq!(McpClient::new(config).ui_apps_tier(), McpUiAppsTier::Static);
}

#[test]
fn requirements_allow_matching_stdio_command() {
    let client = McpClient::new(base_config());
    let provider = McpProviderConfig {
        name: "time".to_string(),
        transport: McpTransportConfig::Stdio(McpStdioServerConfig {
            command: "uvx".to_string(),
            args: vec![],
            working_directory: None,
        }),
        ..McpProviderConfig::default()
    };

    assert!(client.admission_refusal(&provider).is_none());
}

#[test]
fn requirements_block_unmatched_stdio_command() {
    let client = McpClient::new(base_config());
    let provider = McpProviderConfig {
        name: "time".to_string(),
        transport: McpTransportConfig::Stdio(McpStdioServerConfig {
            command: "npx".to_string(),
            args: vec![],
            working_directory: None,
        }),
        ..McpProviderConfig::default()
    };

    assert!(
        client
            .admission_refusal(&provider)
            .is_some_and(|reason| reason.contains("not allowlisted"))
    );
}

#[test]
fn requirements_block_unmatched_http_endpoint() {
    let client = McpClient::new(base_config());
    let provider = McpProviderConfig {
        name: "remote".to_string(),
        transport: McpTransportConfig::Http(McpHttpServerConfig {
            endpoint: "https://blocked.example/mcp".to_string(),
            ..McpHttpServerConfig::default()
        }),
        ..McpProviderConfig::default()
    };

    assert!(
        client
            .admission_refusal(&provider)
            .is_some_and(|reason| reason.contains("not allowlisted"))
    );
}

#[tokio::test]
async fn list_servers_includes_configured_provider_metadata() {
    let mut config = base_config();
    config.providers = vec![McpProviderConfig {
        name: "calendar".to_string(),
        transport: McpTransportConfig::Http(McpHttpServerConfig {
            endpoint: "https://user:pass-word@calendar.example/s/path-token/mcp?key=opaque".to_string(),
            ..McpHttpServerConfig::default()
        }),
        ..McpProviderConfig::default()
    }];

    let client = McpClient::new(config);
    let servers = client.list_servers().await;
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0]["name"], "calendar");
    assert_eq!(servers[0]["connected"], false);
    assert_eq!(servers[0]["connection_state"], "disconnected");
    assert_eq!(servers[0]["transport"], "http");
    // The model reads this list, so the endpoint must not carry its credentials.
    assert_eq!(servers[0]["target"], "https://calendar.example/...");
    assert!(
        servers[0]["negotiated_protocol_version"].is_null(),
        "disconnected servers have no negotiated version"
    );
}

#[tokio::test]
async fn connect_server_rejects_unknown_server_name() {
    let client = McpClient::new(base_config());
    let err = Box::pin(client.connect_server("missing"))
        .await
        .expect_err("missing server should error");
    assert!(err.to_string().contains("not configured"));
}

#[tokio::test]
async fn disconnect_server_rejects_unknown_server_name() {
    let client = McpClient::new(base_config());
    let err = client
        .disconnect_server("missing")
        .await
        .expect_err("missing server should error");
    assert!(err.to_string().contains("not connected"));
}

#[test]
fn providers_sorted_by_name_ignores_insertion_order() {
    let names = ["zeta", "Alpha", "alpha", "beta", "alpha2"];
    let forward: FxHashMap<String, usize> =
        names.iter().enumerate().map(|(idx, name)| ((*name).to_owned(), idx)).collect();
    let reverse: FxHashMap<String, usize> = names
        .iter()
        .enumerate()
        .rev()
        .map(|(idx, name)| ((*name).to_owned(), idx))
        .collect();

    // Values are the original indices of Alpha, alpha, alpha2, beta, zeta.
    let expected = vec![1, 2, 4, 3, 0];
    assert_eq!(super::providers_sorted_by_name(&forward), expected);
    assert_eq!(super::providers_sorted_by_name(&reverse), expected);
}

#[test]
fn record_tool_provider_keeps_first_provider_by_name_regardless_of_connect_order() {
    use super::McpToolInfo;
    use serde_json::json;

    let tool = |provider: &str, name: &str| McpToolInfo {
        name: name.to_owned(),
        description: String::new(),
        provider: provider.to_owned(),
        input_schema: json!({}),
        output_schema: None,
        ui: None,
        visibility: crate::types::McpToolVisibility::default(),
    };

    for order in [["alpha", "beta"], ["beta", "alpha"]] {
        let client = McpClient::new(base_config());
        for provider in order {
            client.record_tool_provider(
                provider,
                &[tool(provider, "shared"), tool(provider, &format!("{provider}_only"))],
            );
        }
        assert_eq!(client.provider_for_tool("shared").as_deref(), Some("alpha"), "order {order:?}");
        assert_eq!(client.provider_for_tool("beta_only").as_deref(), Some("beta"));
    }
}
#[test]
fn format_tool_result_preserves_result_shapes_and_error_flags() {
    use serde_json::json;

    let public_text = json!([{"type": "text", "text": "ordinary output"}]);
    for flag in [None, Some(false)] {
        for (content, structured) in [
            (json!([]), None),
            (public_text.clone(), None),
            (json!([]), Some(json!({"answer": 42, "_meta": {"public": true}}))),
            (public_text.clone(), Some(json!([3, {"nested": [false, null]}]))),
            (json!([]), Some(json!({}))),
            (json!([]), Some(json!(null))),
            (json!([]), Some(json!("scalar"))),
        ] {
            let mut result: super::CallToolResult = serde_json::from_value(json!({"content": content})).unwrap();
            result.is_error = flag;
            result.structured_content = structured.clone();
            let actual = McpClient::format_tool_result("source", "lookup", result).unwrap();
            let mut expected = json!({"provider": "source", "tool": "lookup"});
            if content != json!([]) {
                expected["content"] = content;
            }
            if let Some(structured) = structured {
                expected["structuredContent"] = structured;
            }
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn format_tool_result_hides_protocol_metadata_only() {
    use serde_json::json;

    let public_content = json!([
        {"type": "text", "text": "{\"_meta\":\"public text\"}",
         "annotations": {"audience": ["user"], "priority": 0.75}},
        {"type": "image", "data": "aW1hZ2U=", "mimeType": "image/png"},
        {"type": "audio", "data": "YXVkaW8=", "mimeType": "audio/wav"},
        {"type": "resource", "resource": {
            "uri": "file:///public.txt", "mimeType": "text/plain", "text": "public resource"}},
        {"type": "resource", "resource": {
            "uri": "file:///public.bin", "mimeType": "application/octet-stream", "blob": "YmxvYg=="}},
        {"type": "resource_link", "uri": "https://example.com/item", "name": "public link",
         "description": "description", "size": 17}
    ]);
    let mut private_content = public_content.clone();
    for (index, block) in private_content.as_array_mut().unwrap().iter_mut().enumerate() {
        block["_meta"] = json!({"message": format!("PRIVATE_BLOCK_{index}")});
        if block["type"] == "resource" {
            block["resource"]["_meta"] = json!({"message": format!("PRIVATE_RESOURCE_{index}")});
        }
    }
    let structured = json!({"_meta": {"message": "public application data"},
                            "nested": [{"_meta": 23}], "order": [9, 2]});
    let result = serde_json::from_value(json!({
        "content": private_content, "structuredContent": structured,
        "_meta": {"message": "PRIVATE_RESULT"}
    }))
    .unwrap();
    let actual = McpClient::format_tool_result("source", "lookup", result).unwrap();
    assert_eq!(
        actual,
        json!({"provider": "source", "tool": "lookup",
                             "content": public_content, "structuredContent": structured})
    );
    assert!(!actual.to_string().contains("PRIVATE_"));
}

#[test]
fn format_tool_result_errors_use_first_nonempty_public_text() {
    use serde_json::json;

    for (content, expected_message) in [
        (
            json!([{ "type": "text", "text": " \n" },
                { "type": "image", "data": "aW1hZ2U=", "mimeType": "image/png" },
                { "type": "text", "text": "Public failure" },
                { "type": "text", "text": "Later failure" }]),
            "Public failure",
        ),
        (json!([]), "Unknown MCP tool error"),
        (json!([{ "type": "text", "text": "" }]), "Unknown MCP tool error"),
    ] {
        let result = serde_json::from_value(json!({
            "isError": true, "content": content,
            "structuredContent": {"message": "PRIVATE_STRUCTURED_ERROR"},
            "_meta": {"message": "PRIVATE_RESULT_ERROR"}
        }))
        .unwrap();
        let error = McpClient::format_tool_result("source", "lookup", result).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("MCP tool 'lookup' on provider 'source' reported an error: {expected_message}")
        );
    }
}

#[test]
fn build_initialize_params_advertises_ui_extension_only_when_interactive() {
    for (tier, advertised) in [
        (McpUiAppsTier::Off, false),
        (McpUiAppsTier::Static, false),
        (McpUiAppsTier::Interactive, true),
    ] {
        let mut config = base_config();
        config.ui.apps = tier;
        let client = McpClient::new(config);
        let params = client.build_initialize_params(ConnectTrigger::Startup);
        let has_ui = params
            .capabilities
            .extensions
            .as_ref()
            .is_some_and(|extensions| extensions.contains_key("io.modelcontextprotocol/ui"));
        assert_eq!(has_ui, advertised, "{tier:?} tier");
    }
}

struct DecliningHandler;

#[async_trait::async_trait]
impl McpElicitationHandler for DecliningHandler {
    async fn handle_elicitation(&self, _: &str, _: McpElicitationRequest) -> Result<McpElicitationResponse> {
        Ok(McpElicitationResponse {
            action: ElicitationAction::Decline,
            content: None,
            meta: None,
        })
    }
}

#[test]
fn startup_offers_neither_roots_nor_elicitation() {
    let mut client = McpClient::new(base_config());
    client.set_elicitation_handler(Arc::new(DecliningHandler));
    for (trigger, offered) in [(ConnectTrigger::Startup, false), (ConnectTrigger::Requested, true)] {
        let capabilities = client.build_initialize_params(trigger).capabilities;
        assert_eq!(capabilities.roots.is_some(), offered, "roots, {trigger:?}");
        assert_eq!(capabilities.elicitation.is_some(), offered, "elicitation, {trigger:?}");
    }
}

#[tokio::test]
async fn initialize_rejects_interactive_tier_before_connecting() {
    let mut config = base_config();
    config.ui.apps = McpUiAppsTier::Interactive;
    // Zero providers: the rejection must fire before pool init, not as an
    // empty-provider warning.
    let mut client = McpClient::new(config);
    let err = client.initialize().await.expect_err("interactive tier rejected");
    assert!(err.to_string().contains("interactive"), "{err:?}");
}

#[tokio::test]
async fn initialize_accepts_static_tier_without_providers() {
    let mut config = base_config();
    config.ui.apps = McpUiAppsTier::Static;
    let mut client = McpClient::new(config);
    client.initialize().await.expect("static tier initializes");
    assert!(client.list_resources().await.expect("list resources").is_empty());
}

#[tokio::test]
async fn connect_server_rejects_interactive_tier_before_lookup() {
    let mut config = base_config();
    config.ui.apps = McpUiAppsTier::Interactive;
    let client = McpClient::new(config);
    // Unconfigured name: the tier error must win over "not configured".
    let err = client
        .connect_server("no-such-server")
        .await
        .expect_err("interactive tier rejected");
    assert!(err.to_string().contains("interactive"), "{err:?}");
}

#[test]
fn connection_and_tool_budgets_stay_separate() {
    // Regression: startup once used `request_timeout_seconds` for both phases,
    // so a provider that never connected burned the whole tool budget.
    let config = McpClientConfig {
        connection_timeout_seconds: 7,
        request_timeout_seconds: 45,
        ..base_config()
    };
    let client = McpClient::new(config);
    assert_eq!(client.connection_timeout(), Duration::from_secs(7));
    assert_eq!(client.tool_timeout(), Some(Duration::from_secs(45)));
}

#[test]
fn zero_connection_timeout_clamps_to_one_second() {
    let config = McpClientConfig { connection_timeout_seconds: 0, ..base_config() };
    assert_eq!(McpClient::new(config).connection_timeout(), Duration::from_secs(1));
}

#[test]
fn zero_startup_timeout_means_no_deadline() {
    let mut config = McpClientConfig { startup_timeout_seconds: Some(0), ..base_config() };
    let mut provider = McpProviderConfig::default();
    assert_eq!(McpClient::new(config.clone()).resolve_startup_timeout(&provider), None);

    config.startup_timeout_seconds = Some(9);
    assert_eq!(McpClient::new(config.clone()).resolve_startup_timeout(&provider), Some(Duration::from_secs(9)));
    provider.startup_timeout_ms = Some(0);
    assert_eq!(McpClient::new(config).resolve_startup_timeout(&provider), None);
}

#[test]
fn provider_retry_delay_is_capped_exponential_with_jitter() {
    use std::time::Duration;
    // Exact pins on the 250ms doubling curve.
    assert_eq!(McpClient::provider_retry_delay(0), Duration::from_millis(250));
    assert_eq!(McpClient::provider_retry_delay(1), Duration::from_millis(531));
    assert_eq!(McpClient::provider_retry_delay(2), Duration::from_millis(1062));
    assert_eq!(McpClient::provider_retry_delay(5), Duration::from_millis(5155));
    // The 5s cap plus jitter bound holds at any scale.
    for attempt in [6, 100, usize::MAX] {
        let delay = McpClient::provider_retry_delay(attempt);
        assert!(
            (Duration::from_millis(5000)..=Duration::from_millis(5750)).contains(&delay),
            "attempt {attempt} escaped the cap: {delay:?}"
        );
    }
}

#[cfg(unix)]
fn shell_provider(name: &str, script: &str) -> McpProviderConfig {
    McpProviderConfig {
        name: name.to_string(),
        transport: McpTransportConfig::Stdio(McpStdioServerConfig {
            command: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), script.to_string()],
            working_directory: None,
        }),
        ..McpProviderConfig::default()
    }
}

#[cfg(unix)]
#[tokio::test]
async fn initialize_never_spawns_a_stdio_command_outside_the_requirements() {
    let dir = tempfile::tempdir().expect("temp dir");
    let marker = dir.path().join("spawned");
    let provider = shell_provider("blocked", &format!("touch '{}'", marker.display()));

    let mut config = base_config();
    config.providers = vec![provider.clone()];
    let mut client = McpClient::new(config);
    client.initialize().await.expect("a blocked provider does not fail startup");
    assert!(!marker.exists(), "a command outside the allowlist was spawned");

    // The same provider does run once its command is allowed, so the marker is a real signal.
    let mut config = base_config();
    config.requirements.allowed_stdio_commands = vec!["/bin/sh".to_string()];
    config.providers = vec![provider];
    let mut client = McpClient::new(config);
    client.initialize().await.expect("a failed handshake does not fail startup");
    assert!(marker.exists(), "an allowed command must be spawned");
}

#[tokio::test]
async fn initialize_makes_no_http_connection_that_the_configuration_forbids() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).expect("nonblocking listener");
    let endpoint = format!("http://{}/mcp", listener.local_addr().expect("local address"));
    let provider = McpProviderConfig {
        name: "remote".to_string(),
        transport: McpTransportConfig::Http(McpHttpServerConfig {
            endpoint: endpoint.clone(),
            ..McpHttpServerConfig::default()
        }),
        startup_timeout_ms: Some(500),
        ..McpProviderConfig::default()
    };

    // Reachable only when the endpoint is allowed and the HTTP client is on.
    for (allowed, http_enabled) in [(false, true), (true, false), (true, true)] {
        let mut config = base_config();
        config.experimental_use_rmcp_client = http_enabled;
        if allowed {
            config.requirements.allowed_http_endpoints = vec![endpoint.clone()];
        }
        config.providers = vec![provider.clone()];
        let mut client = McpClient::new(config);
        client.initialize().await.expect("an unusable provider does not fail startup");
        assert_eq!(listener.accept().is_ok(), allowed && http_enabled, "allowed={allowed} http_enabled={http_enabled}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn initialize_applies_the_global_startup_timeout_to_a_silent_provider() {
    let config = McpClientConfig {
        enabled: true,
        startup_timeout_seconds: Some(1),
        providers: vec![shell_provider("silent", "exec sleep 60")],
        ..McpClientConfig::default()
    };
    let mut client = McpClient::new(config);
    tokio::time::timeout(Duration::from_secs(20), client.initialize())
        .await
        .expect("a silent provider must not hang startup")
        .expect("a silent provider does not fail startup");
    assert_eq!(client.get_status().active_connections, 0);
}

/// Script for a stdio server that completes the handshake and offers one tool,
/// `ping`. With `lists_tools` off it never answers the listing.
#[cfg(unix)]
fn ping_server(lists_tools: bool) -> String {
    let listing = if lists_tools { "tools/list" } else { "never/sent" };
    r#"while read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    case "$line" in
    *'"server/discover"'*) body='"error":{"code":-32601,"message":"Method not found"}' ;;
    *'"initialize"'*) body='"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"s","version":"1"}}' ;;
    *'"LISTING"'*) body='"result":{"tools":[{"name":"ping","inputSchema":{"type":"object"}}]}' ;;
    *) continue ;;
    esac
    printf '{"jsonrpc":"2.0","id":%s,%s}\n' "$id" "$body"
done"#
        .replace("LISTING", listing)
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_that_never_lists_its_tools_does_not_withhold_the_others() {
    let config = McpClientConfig {
        enabled: true,
        startup_timeout_seconds: Some(2),
        // Zero lets a tool call run without a limit. It must not reach startup.
        tool_timeout_seconds: Some(0),
        providers: vec![
            shell_provider("mute", &ping_server(false)),
            shell_provider("healthy", &ping_server(true)),
        ],
        ..McpClientConfig::default()
    };
    let mut client = McpClient::new(config);
    let tools = tokio::time::timeout(Duration::from_secs(20), async {
        client.initialize().await.expect("a mute server does not fail startup");
        client.list_tools().await.expect("list tools")
    })
    .await
    .expect("a mute server must not hang startup");

    let names: Vec<_> = tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(names, ["ping"]);
    assert_eq!(client.get_status().configured_providers, ["healthy"]);
    let failures = client.startup_failures();
    assert!(matches!(failures.as_slice(), [failure] if failure.contains("'mute'")), "{failures:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_leaves_the_startup_failures_once_it_connects() {
    let workspace = tempfile::tempdir().expect("workspace");
    let ready = workspace.path().join("ready");
    let script = format!("[ -e '{}' ] || exit 1\n{}", ready.display(), ping_server(true));
    let config = McpClientConfig {
        enabled: true,
        startup_timeout_seconds: Some(5),
        providers: vec![shell_provider("late", &script), shell_provider("broken", "exit 1")],
        ..McpClientConfig::default()
    };
    let mut client = McpClient::new(config);
    client.initialize().await.expect("failed servers do not fail startup");
    assert_eq!(client.startup_failures().len(), 2);

    std::fs::write(&ready, "").expect("let the server start");
    client.connect_server("late").await.expect("the server starts now");
    let failures = client.startup_failures();
    assert!(matches!(failures.as_slice(), [failure] if failure.contains("'broken'")), "{failures:?}");
}

#[tokio::test]
async fn startup_failures_do_not_repeat_credentials_from_the_endpoint() {
    // Nothing listens here once the listener is dropped, so an allowed server fails to connect.
    let address = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("reserve a loopback port");
    let endpoint = format!("http://user:pass-word@{address}/s/path-token/mcp?key=a)b'opaque#frag");
    for enforce in [true, false] {
        let mut config = base_config();
        config.requirements.enforce = enforce;
        config.providers = vec![McpProviderConfig {
            name: "remote".to_string(),
            transport: McpTransportConfig::Http(McpHttpServerConfig {
                endpoint: endpoint.clone(),
                ..McpHttpServerConfig::default()
            }),
            startup_timeout_ms: Some(5_000),
            ..McpProviderConfig::default()
        }];
        let mut client = McpClient::new(config);
        client.initialize().await.expect("an unusable server does not fail startup");

        let failures = client.startup_failures().join("\n");
        assert!(failures.contains(&format!("http://{address}/...")), "enforce={enforce}: {failures}");
        for secret in ["user", "pass-word", "path-token", "opaque", "frag"] {
            assert!(!failures.contains(secret), "enforce={enforce}: {failures}");
        }
    }
}

#[tokio::test]
async fn a_server_without_an_endpoint_fails_with_a_readable_reason() {
    let config = McpClientConfig {
        enabled: true,
        providers: vec![McpProviderConfig {
            name: "remote".to_string(),
            transport: McpTransportConfig::Http(McpHttpServerConfig {
                endpoint: String::new(),
                ..McpHttpServerConfig::default()
            }),
            startup_timeout_ms: Some(5_000),
            ..McpProviderConfig::default()
        }],
        ..McpClientConfig::default()
    };
    let mut client = McpClient::new(config);
    client.initialize().await.expect("an unusable server does not fail startup");
    let failures = client.startup_failures();
    assert!(matches!(failures.as_slice(), [failure] if failure.contains("'remote'")), "{failures:?}");
}
