use std::time::Duration;

use tempfile::TempDir;
use vtcode_config::mcp::{McpProviderConfig, McpStdioServerConfig, McpTransportConfig};

use super::super::attach_mcp_client;
use crate::config::loader::VTCodeConfig;
use crate::core::agent::session_config::ResolvedSessionConfig;
use crate::tools::ToolRegistry;

const HEALTHY_SERVER: &str = r#"while read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    case "$line" in
    *'"server/discover"'*) body='"error":{"code":-32601,"message":"Method not found"}' ;;
    *'"initialize"'*) body='"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"s","version":"1"}}' ;;
    *'"tools/list"'*) body='"result":{"tools":[{"name":"ping","inputSchema":{"type":"object"}}]}' ;;
    *) continue ;;
    esac
    printf '{"jsonrpc":"2.0","id":%s,%s}\n' "$id" "$body"
done"#;

fn shell_provider(name: &str, script: &str, startup_timeout_ms: Option<u64>) -> McpProviderConfig {
    McpProviderConfig {
        name: name.to_owned(),
        transport: McpTransportConfig::Stdio(McpStdioServerConfig {
            command: "/bin/sh".to_owned(),
            args: vec!["-c".to_owned(), script.to_owned()],
            working_directory: None,
        }),
        startup_timeout_ms,
        ..McpProviderConfig::default()
    }
}

#[tokio::test]
async fn a_hung_server_does_not_cost_the_run_its_healthy_mcp_tools() {
    // Zero turns the global deadline off, so only the per-provider one applies.
    for (startup_timeout_seconds, hung_timeout_ms) in [(Some(2), None), (Some(0), Some(500))] {
        let workspace = TempDir::new().expect("workspace");
        let mut config = VTCodeConfig::default();
        config.sandbox.enabled = false;
        config.mcp.enabled = true;
        config.mcp.startup_timeout_seconds = startup_timeout_seconds;
        config.mcp.providers = vec![
            shell_provider("hung", "exec sleep 60", hung_timeout_ms),
            shell_provider("healthy", HEALTHY_SERVER, None),
        ];
        let registry = ToolRegistry::new(workspace.path().to_path_buf()).await;
        let session = ResolvedSessionConfig::from_config(config);

        tokio::time::timeout(Duration::from_secs(20), attach_mcp_client(&registry, &session, workspace.path()))
            .await
            .expect("attach must finish")
            .expect("a hung server must not fail the attach");

        let tools = registry.list_mcp_tools().await.expect("list MCP tools");
        let names: Vec<_> = tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names, ["ping"], "startup_timeout_seconds={startup_timeout_seconds:?}");
    }
}
