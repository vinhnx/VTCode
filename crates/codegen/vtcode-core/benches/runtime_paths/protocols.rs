use std::{hint::black_box, sync::Arc, time::Duration};

use criterion::{BenchmarkId, Criterion};
use tokio::runtime::Runtime;
use vtcode_config::mcp::McpClientConfig;
use vtcode_mcp::{DetailLevel, McpClient, McpToolExecutor, ToolDiscovery};

pub(super) fn benchmarks(c: &mut Criterion) {
    let runtime = Runtime::new().expect("protocol runtime");
    let peer_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("benches/runtime_paths/mcp_peer.py");
    let python = which::which("python3").expect("python3 for local MCP peer");
    let mut group = c.benchmark_group("mcp_stdio");
    for tool_count in [8, 128, 1_024] {
        let config: McpClientConfig = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "providers": [{"name": "fixture", "command": python, "args": [peer_path, tool_count.to_string()], "transport": "stdio", "enabled": true}],
        })).expect("MCP fixture config");
        let mut client = McpClient::new(config);
        runtime.block_on(client.initialize()).expect("MCP handshake");
        let client = Arc::new(client);
        let tools = runtime.block_on(client.list_mcp_tools()).expect("initial discovery");
        assert_eq!(tools.len(), tool_count);
        let discovery = ToolDiscovery::new(client.clone());
        let _ = group.bench_function(BenchmarkId::new("cached_list", tool_count), |b| {
            b.iter(|| black_box(runtime.block_on(client.list_mcp_tools()).expect("cached discovery")))
        });
        let _ = group.bench_function(BenchmarkId::new("search", tool_count), |b| {
            b.iter(|| {
                let results = runtime
                    .block_on(discovery.search_tools("widget", DetailLevel::NameOnly))
                    .expect("search");
                assert_eq!(results.len(), 5);
                black_box(results)
            })
        });
        let args = serde_json::json!({"text": "asymmetric fixture"});
        let _ = group.bench_function(BenchmarkId::new("request", tool_count), |b| {
            b.iter(|| {
                black_box(
                    runtime
                        .block_on(client.execute_mcp_tool("widget_0000", &args))
                        .expect("MCP request"),
                )
            })
        });
        runtime.block_on(client.shutdown()).expect("stop MCP fixture peer");
    }
    group.finish();

    let config: McpClientConfig = serde_json::from_value(serde_json::json!({
        "enabled": true,
        "providers": [{"name": "fixture", "command": python, "args": [peer_path, "8", "5"], "transport": "stdio", "enabled": true}],
    })).expect("slow MCP fixture config");
    let mut client = McpClient::new(config.clone());
    runtime.block_on(client.initialize()).expect("slow MCP handshake");
    let args = serde_json::json!({"text": "slow asymmetric fixture"});
    let _ = c.bench_function("mcp_boundaries/slow_request", |b| {
        b.iter(|| {
            black_box(
                runtime
                    .block_on(client.execute_mcp_tool("widget_0000", &args))
                    .expect("slow echo"),
            )
        })
    });
    let _ = c.bench_function("mcp_boundaries/32_in_flight", |b| {
        b.iter(|| {
            runtime.block_on(async {
                let results = futures::future::join_all((0..32).map(|index| {
                    let client = &client;
                    async move {
                        let text = format!("request-{index}");
                        let result = client
                            .execute_mcp_tool("widget_0000", &serde_json::json!({"text": text}))
                            .await
                            .expect("concurrent echo");
                        assert_eq!(
                            result
                                .get("content")
                                .and_then(|content| content.get(0))
                                .and_then(|part| part.get("text"))
                                .and_then(serde_json::Value::as_str),
                            Some(text.as_str())
                        );
                        result
                    }
                }))
                .await;
                assert_eq!(results.len(), 32);
                black_box(results)
            })
        })
    });
    let _ = c.bench_function("mcp_boundaries/cancel_and_recover", |b| {
        b.iter(|| {
            runtime.block_on(async {
                assert!(
                    tokio::time::timeout(Duration::from_millis(1), client.execute_mcp_tool("widget_0000", &args))
                        .await
                        .is_err()
                );
                black_box(
                    client
                        .execute_mcp_tool("widget_0000", &args)
                        .await
                        .expect("healthy MCP request after cancellation"),
                )
            })
        })
    });
    runtime.block_on(client.shutdown()).expect("stop slow peer");
    // A disconnected peer must return an error rather than leave the caller waiting.
    let _ = c.bench_function("mcp_boundaries/disconnect", |b| {
        b.iter_batched(
            || {
                let mut client = McpClient::new(config.clone());
                runtime.block_on(client.initialize()).expect("disconnect MCP handshake");
                client
            },
            |client| {
                runtime.block_on(async {
                    let result = tokio::time::timeout(
                        Duration::from_secs(3),
                        client.execute_mcp_tool("widget_0000", &serde_json::json!({"text": "disconnect"})),
                    )
                    .await
                    .expect("disconnect notification deadline");
                    assert!(result.is_err());
                    client.shutdown().await.expect("stop disconnected peer");
                })
            },
            criterion::BatchSize::PerIteration,
        )
    });
}
