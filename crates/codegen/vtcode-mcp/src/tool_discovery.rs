//! Tool discovery and search functionality for MCP tools.
//!
//! This module implements progressive disclosure of MCP tools to agents,
//! allowing for context-efficient tool discovery without flooding the
//! model's context with full tool schemas.
//!
//! # Example
//!
//! ```ignore
//! let discovery = ToolDiscovery::new(mcp_client);
//!
//! // Search for tools by keyword
//! let results = discovery.search_tools("file", DetailLevel::NameOnly).await?;
//!
//! // Get detailed schema for a specific tool
//! let detail = discovery.get_tool_detail("read_file").await?;
//! ```

use crate::McpToolInfo;
use crate::trust::MAX_MCP_TOOL_DESCRIPTION_CHARS;
use anyhow::Result;
use serde_json::Value;
use std::cmp::Ordering;
use std::sync::Arc;
use tracing::{debug, info};

/// Level of detail returned in tool search results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DetailLevel {
    /// Only tool name (minimal context)
    NameOnly,
    /// Name and description (default)
    NameAndDescription,
    /// Full schema including input parameters
    Full,
}

impl DetailLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NameOnly => "name-only",
            Self::NameAndDescription => "name-and-description",
            Self::Full => "full",
        }
    }
}

/// Result of a tool discovery operation.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ToolDiscoveryResult {
    pub name: String,
    pub provider: String,
    description: String,
    relevance_score: f32,
    /// Present only when detail_level is Full or NameAndDescription
    input_schema: Option<Value>,
    /// Present only when detail_level is Full and the server advertises it
    output_schema: Option<Value>,
}

impl ToolDiscoveryResult {
    /// Serialize to compact JSON based on detail level.
    pub fn to_json(&self, detail_level: DetailLevel) -> Value {
        match detail_level {
            DetailLevel::NameOnly => serde_json::json!({
                "name": self.name,
                "provider": self.provider,
            }),
            DetailLevel::NameAndDescription => serde_json::json!({
                "name": self.name,
                "provider": self.provider,
                "description": self.description,
            }),
            DetailLevel::Full => {
                let mut item = serde_json::json!({
                    "name": self.name,
                    "provider": self.provider,
                    "description": self.description,
                    "input_schema": self.input_schema,
                });
                if let Some(schema) = self.output_schema.as_ref()
                    && let Some(object) = item.as_object_mut()
                {
                    drop(object.insert("output_schema".to_string(), schema.clone()));
                }
                item
            }
        }
    }
}

/// Borrow the longest prefix of `text` within `max_chars` characters,
/// cut on a char boundary (never a byte index into UTF-8).
fn description_prefix(text: &str, max_chars: usize) -> &str {
    match text.char_indices().nth(max_chars) {
        // `index` comes from `char_indices`, so it is a proven boundary;
        // `get` keeps the slice total regardless.
        Some((index, _)) => text.get(..index).unwrap_or(text),
        None => text,
    }
}

/// Bound a server description to the shared discovery/catalog cap
/// ([`MAX_MCP_TOOL_DESCRIPTION_CHARS`]), marking truncation with an ellipsis
/// inside the same char budget. Descriptions within the cap are returned
/// unchanged (one allocation, survivors only).
fn bound_discovery_description(description: &str) -> String {
    if description.chars().count() <= MAX_MCP_TOOL_DESCRIPTION_CHARS {
        return description.to_string();
    }
    let keep = MAX_MCP_TOOL_DESCRIPTION_CHARS.saturating_sub(1);
    let mut bounded = description_prefix(description, keep).trim_end().to_string();
    bounded.push('…');
    bounded
}

/// Tool discovery service for progressive disclosure of MCP tools.
pub struct ToolDiscovery {
    mcp_client: Arc<dyn crate::McpToolExecutor>,
}

impl ToolDiscovery {
    /// Create a new tool discovery service.
    pub fn new(mcp_client: Arc<dyn crate::McpToolExecutor>) -> Self {
        Self { mcp_client }
    }

    /// Search for tools by keyword with configurable detail level.
    ///
    /// This implements progressive disclosure: agents can search with
    /// low detail to find relevant tools, then request full schemas
    /// only for tools they intend to use.
    ///
    /// Default discovery result cap (see [`Self::search_tools_with_limit`]).
    pub const DEFAULT_SEARCH_LIMIT: usize = 5;

    /// Search with the default cap of [`Self::DEFAULT_SEARCH_LIMIT`] items.
    pub async fn search_tools(&self, keyword: &str, detail_level: DetailLevel) -> Result<Vec<ToolDiscoveryResult>> {
        self.search_tools_with_limit(keyword, detail_level, Self::DEFAULT_SEARCH_LIMIT)
            .await
    }

    /// Search with an explicit result cap. `limit == 0` falls back to the
    /// default cap; the effective cap is clamped to 25 so one discovery call
    /// cannot flood the model context at gateway scale.
    pub async fn search_tools_with_limit(
        &self,
        keyword: &str,
        detail_level: DetailLevel,
        limit: usize,
    ) -> Result<Vec<ToolDiscoveryResult>> {
        let tools = self.mcp_client.list_mcp_tools().await?;

        debug!(keyword = keyword, count = tools.len(), "Searching tools for keyword");

        // Normalize the keyword once for the whole scan: scoring is
        // case-insensitive for every candidate, so doing it per tool would
        // repeat the identical allocation once per tool.
        let keyword_lower = keyword.to_lowercase();

        // Score by reference first. Only the truncated survivors below pay for
        // owned clones of names/descriptions/schemas; cloning every match
        // up front would discard most of that work at the 5-result cap.
        let mut scored: Vec<(&McpToolInfo, f32)> = Vec::with_capacity(tools.len() / 4);
        for tool in &tools {
            let relevance_score = self.calculate_relevance(tool, &keyword_lower);

            // Filter out tools with no relevance
            if relevance_score > 0.0 {
                scored.push((tool, relevance_score));
            }
        }

        // Sort by relevance score (highest first). Stable sort preserves the
        // original discovery order among tied scores, matching the previous
        // clone-then-sort behavior exactly.
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));

        // Cap survivors at the caller's limit (default 5) with overflow logging.
        let cap = if limit == 0 {
            Self::DEFAULT_SEARCH_LIMIT
        } else {
            limit.min(25)
        };
        let total_results = scored.len();
        if total_results > cap {
            info!(
                keyword = keyword,
                matched = total_results,
                displayed = cap,
                overflow = total_results - cap,
                detail_level = detail_level.as_str(),
                "Tool search completed with overflow"
            );
            scored.truncate(cap);
        } else {
            info!(
                keyword = keyword,
                matched = total_results,
                detail_level = detail_level.as_str(),
                "Tool search completed"
            );
        }

        // Materialize owned results for the survivors only.
        let mut results = Vec::with_capacity(scored.len());
        for (tool, relevance_score) in scored {
            // Only clone schemas when needed (Full detail level)
            let (input_schema, output_schema) = match detail_level {
                DetailLevel::Full => (Some(tool.input_schema.clone()), tool.output_schema.clone()),
                _ => (None, None),
            };

            results.push(ToolDiscoveryResult {
                name: tool.name.clone(),
                provider: tool.provider.clone(),
                description: bound_discovery_description(&tool.description),
                relevance_score,
                input_schema,
                output_schema,
            });
        }

        Ok(results)
    }

    /// Get detailed information about a specific tool.
    pub async fn get_tool_detail(&self, tool_name: &str) -> Result<Option<ToolDiscoveryResult>> {
        let tools = self.mcp_client.list_mcp_tools().await?;

        for tool in tools {
            if tool.name.eq_ignore_ascii_case(tool_name) {
                return Ok(Some(ToolDiscoveryResult {
                    name: tool.name.clone(),
                    provider: tool.provider.clone(),
                    description: bound_discovery_description(&tool.description),
                    relevance_score: 1.0,
                    input_schema: Some(tool.input_schema),
                    output_schema: tool.output_schema,
                }));
            }
        }

        Ok(None)
    }

    /// Calculate relevance score for a tool against an already-normalized keyword.
    ///
    /// Uses fuzzy matching on name and description to score relevance.
    /// `keyword_lower` must be pre-normalized with `str::to_lowercase`: callers
    /// scan many tools with the same keyword, so normalization is hoisted out
    /// of this per-tool routine. Each tool's name and description are lowered
    /// once and reused across the containment and fuzzy checks.
    fn calculate_relevance(&self, tool: &McpToolInfo, keyword_lower: &str) -> f32 {
        // Exact name match: highest score
        if tool.name.eq_ignore_ascii_case(keyword_lower) {
            return 1.0;
        }

        let name_lower = tool.name.to_lowercase();

        // Name contains keyword: high score
        if name_lower.contains(keyword_lower) {
            return 0.8;
        }

        // Score the same bounded prefix the model will see, so ranking cannot
        // promote a tool on keywords past the summary cap (and a hostile
        // 16 KiB description is not re-lowered in full per query).
        let description_lower = description_prefix(&tool.description, MAX_MCP_TOOL_DESCRIPTION_CHARS).to_lowercase();

        // Description contains keyword: medium-high score
        if description_lower.contains(keyword_lower) {
            return 0.6;
        }

        // Calculate fuzzy match score for partial matches
        let name_fuzzy = self.fuzzy_score(&name_lower, keyword_lower);
        if name_fuzzy > 0.3 {
            return 0.5 * name_fuzzy;
        }

        // Fuzzy fallback for partial description matches
        let desc_fuzzy = self.fuzzy_score(&description_lower, keyword_lower);
        if desc_fuzzy > 0.2 {
            return 0.3 * desc_fuzzy;
        }

        0.0
    }

    /// Sørensen-Dice bigram similarity score (0.0 to 1.0).
    ///
    /// Uses the battle-tested [`strsim`](https://docs.rs/strsim) implementation.
    /// Handles partial and fuzzy matches more accurately than simple subsequence
    /// matching for keywords in tool names and descriptions.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "Sørensen-Dice is normalized to the [0, 1] range, so the f32 score remains bounded."
    )]
    fn fuzzy_score(&self, haystack: &str, needle: &str) -> f32 {
        if needle.is_empty() {
            return 1.0;
        }
        if haystack.is_empty() {
            return 0.0;
        }
        strsim::sorensen_dice(haystack, needle) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mock_tool(provider: &str, name: &str, description: &str) -> McpToolInfo {
        McpToolInfo {
            name: name.to_string(),
            description: description.to_string(),
            provider: provider.to_string(),
            input_schema: json!({}),
            output_schema: None,
            ui: None,
            visibility: crate::types::McpToolVisibility::default(),
        }
    }

    #[test]
    fn fuzzy_score_exact_match() {
        let discovery = ToolDiscovery::new(Arc::new(MockMcpClient::default()));
        assert!((discovery.fuzzy_score("read_file", "read_file") - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn fuzzy_score_partial_match() {
        // Sørensen-Dice for "read_file" vs "read": 3 shared bigrams / 11 total = 0.55
        let discovery = ToolDiscovery::new(Arc::new(MockMcpClient::default()));
        let score = discovery.fuzzy_score("read_file", "read");
        assert!(score > 0.5 && score <= 1.0, "expected >0.5, got {score}");
    }

    #[test]
    fn fuzzy_score_no_match() {
        let discovery = ToolDiscovery::new(Arc::new(MockMcpClient::default()));
        assert!(discovery.fuzzy_score("read_file", "xyz").abs() < f32::EPSILON);
    }

    #[test]
    fn full_detail_json_includes_output_schema_only_when_advertised() {
        let with_schema = ToolDiscoveryResult {
            name: "ask".to_string(),
            provider: "deepwiki".to_string(),
            description: "Ask.".to_string(),
            relevance_score: 1.0,
            input_schema: Some(json!({"type": "object"})),
            output_schema: Some(json!({"type": "object"})),
        };
        assert_eq!(with_schema.to_json(DetailLevel::Full)["output_schema"], json!({"type": "object"}));

        let without_schema = ToolDiscoveryResult { output_schema: None, ..with_schema.clone() };
        let full = without_schema.to_json(DetailLevel::Full);
        assert!(full.get("output_schema").is_none(), "absent schema must stay absent");
        assert!(
            with_schema
                .to_json(DetailLevel::NameAndDescription)
                .get("output_schema")
                .is_none(),
            "compact levels must not carry schemas"
        );
    }

    #[tokio::test]
    async fn search_with_limit_honors_caller_cap_above_default() {
        // The executor clamps model-supplied limits to 1..=25; discovery must
        // honor values above the historical hard 5 instead of truncating.
        let tools: Vec<_> = (0..8)
            .map(|index| mock_tool("prov", &format!("mail_tool_{index}"), "Mail things."))
            .collect();
        let discovery = ToolDiscovery::new(Arc::new(MockMcpClient { tools }));

        let default = discovery
            .search_tools("mail", DetailLevel::NameOnly)
            .await
            .expect("default search");
        assert_eq!(default.len(), ToolDiscovery::DEFAULT_SEARCH_LIMIT);

        let widened = discovery
            .search_tools_with_limit("mail", DetailLevel::NameOnly, 8)
            .await
            .expect("widened search");
        assert_eq!(widened.len(), 8);

        // Zero falls back to the default; oversized caps clamp at 25.
        assert_eq!(
            discovery
                .search_tools_with_limit("mail", DetailLevel::NameOnly, 0)
                .await
                .expect("zero-limit search")
                .len(),
            ToolDiscovery::DEFAULT_SEARCH_LIMIT
        );
        assert_eq!(
            discovery
                .search_tools_with_limit("mail", DetailLevel::NameOnly, 1_000)
                .await
                .expect("clamped search")
                .len(),
            8
        );
    }

    #[tokio::test]
    async fn discovery_descriptions_are_bounded_to_catalog_cap() {
        // A hostile/huge server description must not reach the model past the
        // shared cap, in both search results and single-tool detail. The
        // keyword sits past the cap: scoring sees only the bounded prefix, so
        // the tool is found by its name, not by tail keywords.
        let long_description = format!("{} needle-tail", "Read mail. ".repeat(200));
        let discovery = ToolDiscovery::new(Arc::new(MockMcpClient {
            tools: vec![mock_tool("prov", "read_mail", &long_description)],
        }));

        let results = discovery
            .search_tools("read_mail", DetailLevel::NameAndDescription)
            .await
            .expect("search tools");
        assert_eq!(results.len(), 1);
        let shown = results[0].to_json(DetailLevel::NameAndDescription);
        let description = shown["description"].as_str().expect("description");
        assert!(description.chars().count() <= MAX_MCP_TOOL_DESCRIPTION_CHARS, "{description}");
        assert!(description.ends_with('…'), "{description}");
        assert!(!description.contains("needle-tail"), "{description}");

        let detail = discovery
            .get_tool_detail("read_mail")
            .await
            .expect("get detail")
            .expect("tool present");
        assert!(detail.description.chars().count() <= MAX_MCP_TOOL_DESCRIPTION_CHARS);
        assert_eq!(bound_discovery_description("short"), "short");
        assert_eq!(bound_discovery_description(&"é".repeat(600)).chars().count(), MAX_MCP_TOOL_DESCRIPTION_CHARS);
    }

    #[derive(Default)]
    struct MockMcpClient {
        tools: Vec<McpToolInfo>,
    }

    #[tokio::test]
    async fn search_tools_keyword_normalization_is_case_insensitive_and_stable() {
        // Hoisting `keyword.to_lowercase()` out of the per-tool scoring loop
        // must not change results: mixed-case queries are equivalent to their
        // lowercase form, and uppercase tool text still matches.
        let discovery = ToolDiscovery::new(Arc::new(MockMcpClient {
            tools: vec![
                mock_tool("prov", "ReadMail", "Read incoming MAIL."),
                mock_tool("prov", "send_mail", "Send a message."),
                mock_tool("prov", "calendar", "Show the calendar."),
            ],
        }));

        fn keyed(results: Vec<ToolDiscoveryResult>) -> Vec<(String, f32)> {
            results
                .into_iter()
                .map(|result| (result.name, result.relevance_score))
                .collect()
        }

        let lowercase = keyed(discovery.search_tools("mail", DetailLevel::Full).await.expect("search tools"));
        assert_eq!(lowercase.first().map(|(name, _)| name.as_str()), Some("ReadMail"));
        assert_eq!(keyed(discovery.search_tools("MAIL", DetailLevel::Full).await.expect("search tools")), lowercase);
        assert_eq!(keyed(discovery.search_tools("MaIl", DetailLevel::Full).await.expect("search tools")), lowercase);
    }

    #[tokio::test]
    async fn search_tools_keeps_highest_scores_despite_late_position_and_ties() {
        // Arrange: 8 tools scored through deterministic tiers only
        // (exact name = 1.0, name-contains = 0.8, description-contains = 0.6).
        // The best matches sit last, so keeping the first 5 would fail; the
        // 0.8 three-way tie checks stable discovery order; the lone 0.6 must
        // be truncated away. Fillers (`calendar`, `docs`) share at most one
        // bigram with "mail" (Dice <= 0.2), staying below every tier above.
        let discovery = ToolDiscovery::new(Arc::new(MockMcpClient {
            tools: vec![
                mock_tool("prov", "calendar", "Show the calendar."),
                mock_tool("prov", "docs", "Search the docs."),
                mock_tool("prov", "forward_mail", "Forward a message."),
                mock_tool("prov", "send_mail", "Send a message."),
                mock_tool("prov", "mail", "Mail things."),
                mock_tool("prov", "read_mail", "Read a message."),
                mock_tool("prov", "delete_mail", "Delete a message."),
                mock_tool("prov", "archive", "Archive old mail threads."),
            ],
        }));

        // Act.
        let results = discovery.search_tools("mail", DetailLevel::Full).await.expect("search tools");

        // Assert: truncation survivors in score order, ties in discovery order.
        let names = results.iter().map(|result| result.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names, vec!["mail", "forward_mail", "send_mail", "read_mail", "delete_mail"]);
        let scores = results.iter().map(|result| result.relevance_score).collect::<Vec<_>>();
        assert_eq!(scores, vec![1.0, 0.8, 0.8, 0.8, 0.8]);
        assert!(results.iter().all(|result| result.input_schema.is_some()));

        // Compact levels keep the same survivors without cloning schemas.
        let compact = discovery
            .search_tools("mail", DetailLevel::NameAndDescription)
            .await
            .expect("compact search");
        let compact_names = compact.iter().map(|result| result.name.as_str()).collect::<Vec<_>>();
        assert_eq!(compact_names, names);
        assert!(
            compact
                .iter()
                .all(|result| result.input_schema.is_none() && result.output_schema.is_none())
        );
    }

    #[async_trait::async_trait]
    impl crate::McpToolExecutor for MockMcpClient {
        async fn execute_mcp_tool(&self, _tool_name: &str, _args: &Value) -> Result<Value> {
            Ok(Value::Null)
        }

        async fn list_mcp_tools(&self) -> Result<Vec<McpToolInfo>> {
            Ok(self.tools.clone())
        }

        async fn has_mcp_tool(&self, _tool_name: &str) -> Result<bool> {
            Ok(false)
        }

        fn get_status(&self) -> crate::McpClientStatus {
            crate::McpClientStatus {
                enabled: true,
                provider_count: 0,
                active_connections: 0,
                configured_providers: vec![],
            }
        }
    }
}
