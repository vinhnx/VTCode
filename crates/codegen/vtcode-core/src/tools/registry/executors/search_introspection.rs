use super::ToolRegistry;
use crate::mcp::{DetailLevel, ToolDiscovery};
use crate::tools::mcp::model_visible_mcp_tool_name;
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

impl ToolRegistry {
    pub(super) async fn execute_search_tools(&self, args: Value) -> Result<Value> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|query| !query.is_empty())
            .ok_or_else(|| anyhow!("query is required"))?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or(5)
            .clamp(1, 25);
        let detail_level = args.get("detail_level").and_then(Value::as_str).unwrap_or("name_description");
        let session_tools = self
            .session_model_tools()
            .ok_or_else(|| anyhow!("session tool catalog is not available"))?;
        let catalog_state = self.tool_catalog_state();
        let results = catalog_state.search_tools(&session_tools, query, limit).await;
        let references = results.iter().map(|result| result.name.clone()).collect::<Vec<_>>();
        let next_epoch = catalog_state.note_tool_references(&session_tools, &references).await;
        let definitions = session_tools.read().await;
        let tools = results
            .into_iter()
            .map(|result| {
                let mut item = json!({
                    "name": result.name,
                    "score": result.score,
                });
                if detail_level != "name" {
                    item["description"] = Value::String(result.description);
                }
                if detail_level == "full"
                    && let Some(definition) = definitions
                        .iter()
                        .find(|definition| definition.function_name() == item["name"].as_str().unwrap_or_default())
                    && let Some(function) = definition.function.as_ref()
                {
                    item["parameters"] = function.parameters.clone();
                }
                item
            })
            .collect::<Vec<_>>();

        Ok(json!({
            "query": query,
            "count": tools.len(),
            "tools": tools,
            "expanded_for_next_segment": references,
            "next_catalog_epoch": next_epoch,
        }))
    }

    pub(super) async fn execute_get_errors(&self, args: Value) -> Result<Value> {
        let scope = args.get("scope").and_then(|v| v.as_str()).unwrap_or("archive");
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
        let error_patterns = crate::tools::constants::ERROR_DETECTION_PATTERNS;

        let mut error_report = json!({
            "timestamp": chrono::Utc::now().to_rfc3339(),
            "scope": scope,
            "total_errors": 0,
            "recent_errors": Vec::<Value>::new(),
        });

        if scope == "archive" || scope == "all" {
            let sessions = crate::utils::session_archive::list_recent_sessions(limit).await?;
            let mut issues = Vec::new();
            let mut total_errors = 0usize;

            for listing in sessions {
                for message in listing.snapshot.messages {
                    if message.role == crate::llm::provider::MessageRole::Assistant {
                        let text = message.content.as_text();
                        let lower = text.to_lowercase();

                        if error_patterns.iter().any(|&pat| lower.contains(pat)) {
                            total_errors += 1;
                            issues.push(json!({
                                "type": "session_error",
                                "message": text.trim(),
                                "timestamp": listing.snapshot.ended_at.to_rfc3339(),
                            }));
                        }
                    }
                }
            }

            error_report["recent_errors"] = json!(issues);
            error_report["total_errors"] = json!(total_errors);
        }

        Ok(error_report)
    }

    pub(super) async fn execute_mcp_search_tools(&self, args: Value) -> Result<Value> {
        let query = args
            .get("query")
            .or_else(|| args.get("keyword"))
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("query is required"))?;
        let detail_level = parse_detail_level(args.get("detail_level").and_then(Value::as_str).unwrap_or(""));
        let max_results = args
            .get("limit")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or(5)
            .clamp(1, 25);

        let mcp_client = self.mcp_client().ok_or_else(|| anyhow!("MCP client not available"))?;
        let discovery = ToolDiscovery::new(mcp_client.clone());
        // Pass the clamped limit through: discovery previously hard-capped at
        // 5 internally, silently ignoring any larger model-supplied limit.
        let mcp_results = discovery.search_tools_with_limit(query, detail_level, max_results).await?;

        if let Some(session_tools) = self.session_model_tools() {
            let references = mcp_results
                .iter()
                .map(|result| model_visible_mcp_tool_name(&result.provider, &result.name))
                .collect::<Vec<_>>();
            self.tool_catalog_state()
                .note_tool_references(&session_tools, &references)
                .await;
        }

        // One flat list only: each item already carries its provider. The
        // previous `by_provider` grouping re-serialized the same tools a
        // second time, doubling the discovery payload the model pays for.
        let tools: Vec<Value> = mcp_results.iter().map(|result| result.to_json(detail_level)).collect();

        let available_servers = mcp_client
            .list_servers()
            .await
            .into_iter()
            .filter(|server| server["connected"].as_bool() == Some(false))
            .collect::<Vec<_>>();

        Ok(json!({
            "query": query,
            "detail_level": detail_level.as_str(),
            "count": tools.len(),
            "tools": tools,
            "available_servers": available_servers
        }))
    }

    pub(super) async fn execute_mcp_get_tool_details(&self, args: Value) -> Result<Value> {
        let tool_name = args
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("name is required"))?;

        let mcp_client = self.mcp_client().ok_or_else(|| anyhow!("MCP client not available"))?;
        let discovery = ToolDiscovery::new(mcp_client);
        let detail = discovery.get_tool_detail(tool_name).await?;

        Ok(match detail {
            Some(tool) => json!({
                "found": true,
                "tool": tool.to_json(DetailLevel::Full),
            }),
            None => json!({
                "found": false,
                "tool": Value::Null,
            }),
        })
    }

    pub(super) async fn execute_mcp_list_servers(&self, _args: Value) -> Result<Value> {
        let mcp_client = self.mcp_client().ok_or_else(|| anyhow!("MCP client not available"))?;
        let servers = mcp_client.list_servers().await;
        Ok(json!({
            "count": servers.len(),
            "servers": servers,
        }))
    }

    pub(super) async fn execute_mcp_connect_server(&self, args: Value) -> Result<Value> {
        let server_name = args
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("name is required"))?;
        let mcp_client = self.mcp_client().ok_or_else(|| anyhow!("MCP client not available"))?;
        if !mcp_client.allow_model_lifecycle_control() {
            bail!(
                "mcp_connect_server is disabled by config. Set [mcp.lifecycle].allow_model_control = true to enable."
            );
        }
        Box::pin(mcp_client.connect_server(server_name)).await?;
        self.refresh_mcp_tools().await?;
        Ok(json!({
            "connected": true,
            "name": server_name,
        }))
    }

    pub(super) async fn execute_mcp_disconnect_server(&self, args: Value) -> Result<Value> {
        let server_name = args
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("name is required"))?;
        let mcp_client = self.mcp_client().ok_or_else(|| anyhow!("MCP client not available"))?;
        if !mcp_client.allow_model_lifecycle_control() {
            bail!(
                "mcp_disconnect_server is disabled by config. Set [mcp.lifecycle].allow_model_control = true to enable."
            );
        }
        mcp_client.disconnect_server(server_name).await?;
        self.refresh_mcp_tools().await?;
        Ok(json!({
            "disconnected": true,
            "name": server_name,
        }))
    }
}

fn parse_detail_level(raw: &str) -> DetailLevel {
    match raw {
        "name" | "name-only" => DetailLevel::NameOnly,
        "name_description" | "name-and-description" => DetailLevel::NameAndDescription,
        "full" => DetailLevel::Full,
        _ => DetailLevel::NameAndDescription,
    }
}
