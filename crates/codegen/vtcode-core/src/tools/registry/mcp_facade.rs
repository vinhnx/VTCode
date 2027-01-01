//! MCP client integration for ToolRegistry.

use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use tracing::{debug, warn};

use crate::mcp::{McpClient, McpToolExecutor, McpToolInfo, McpToolVisibility};
use crate::tools::circuit_breaker::CircuitBreakerConfig;
use crate::tools::mcp::build_mcp_registration;
use vtcode_commons::classify_anyhow_error;

use super::ToolRegistry;
use super::mcp_helpers::normalize_mcp_tool_identifier;
use super::registration::ToolCatalogSource;

/// MCP calls share one circuit: a dead client fails every remote tool.
pub(super) const MCP_CIRCUIT: &str = "mcp";

pub(super) const MCP_CIRCUIT_CONFIG: CircuitBreakerConfig = CircuitBreakerConfig {
    failure_threshold: 3,
    min_backoff: Duration::from_secs(10),
    max_backoff: Duration::from_secs(60),
    half_open_probes: 2,
};

/// Provider-name order keeps listings and collision ownership independent of hash order.
fn sorted_providers(index: &FxHashMap<String, Vec<String>>) -> Vec<(&String, &Vec<String>)> {
    let mut providers: Vec<_> = index.iter().collect();
    providers.sort_unstable_by(|a, b| a.0.cmp(b.0));
    providers
}

fn mcp_refresh_retry_allowed(error: &anyhow::Error) -> bool {
    vtcode_commons::detect_misconfiguration_in_anyhow(error).is_none()
}

impl ToolRegistry {
    /// Remove every MCP proxy registration from the inventory.
    ///
    /// Proxy tools hold a cloned `Arc<McpClient>` from registration time, so
    /// they outlive a client detach/replace unless explicitly removed. Leaving
    /// them behind advertises tools that the canonical `mcp::provider::tool`
    /// execution path (which requires the registry-level client) cannot run,
    /// producing the confusing "visible but not executable" state.
    fn remove_all_mcp_proxy_tools(&self) {
        let stale: Vec<String> = self
            .inventory
            .registrations_snapshot()
            .into_iter()
            .filter(|registration| registration.catalog_source() == ToolCatalogSource::Mcp)
            .map(|registration| registration.name().to_string())
            .collect();
        for name in stale {
            if let Err(err) = self.inventory.remove_tool(&name) {
                warn!(tool = %name, error = %err, "failed to remove stale MCP proxy tool");
            }
        }
    }

    /// Set the MCP client for this registry.
    pub async fn with_mcp_client(self, mcp_client: Arc<McpClient>) -> Self {
        self.remove_all_mcp_proxy_tools();
        *self.mcp_client.write() = Some(mcp_client);
        self.mcp_tool_index.write().await.clear();
        self.mcp_reverse_index.write().await.clear();
        *self.cached_available_tools.write() = None;
        self.initialized.store(false, std::sync::atomic::Ordering::Relaxed);
        self
    }

    /// Attach an MCP client without consuming the registry.
    pub async fn set_mcp_client(&self, mcp_client: Arc<McpClient>) {
        self.remove_all_mcp_proxy_tools();
        *self.mcp_client.write() = Some(mcp_client);
        self.mcp_tool_index.write().await.clear();
        self.mcp_reverse_index.write().await.clear();
        *self.cached_available_tools.write() = None;
        self.initialized.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// Detach the current MCP client and clear MCP tool indexes.
    ///
    /// Also removes MCP proxy registrations from the inventory and rebuilds
    /// the tool assembly so `model_tools()` no longer advertises MCP tools
    /// that cannot be executed. Without this, a primary-agent switch (which
    /// clears the client pending re-attach) leaves stale `mcp__*` tools on
    /// the wire that fail with "MCP client not available".
    pub async fn clear_mcp_client(&self) {
        self.remove_all_mcp_proxy_tools();
        *self.mcp_client.write() = None;
        self.mcp_tool_index.write().await.clear();
        self.mcp_reverse_index.write().await.clear();
        *self.cached_available_tools.write() = None;
        self.initialized.store(false, std::sync::atomic::Ordering::Relaxed);
        self.rebuild_tool_assembly().await;
        self.tool_catalog_state.note_explicit_refresh("mcp_client_cleared");
        self.sync_policy_catalog().await;
    }

    /// Get the MCP client if available.
    pub fn mcp_client(&self) -> Option<Arc<McpClient>> {
        self.mcp_client.read().clone()
    }

    /// List all MCP tools.
    pub async fn list_mcp_tools(&self) -> Result<Vec<McpToolInfo>> {
        let index = self.mcp_tool_index.read().await;
        if index.is_empty() {
            return Ok(Vec::new());
        }

        let providers = sorted_providers(&index);

        let mut mcp_tools = Vec::new();
        for (provider, tools) in providers {
            for tool_name in tools {
                let canonical_name = format!("mcp::{provider}::{tool_name}");
                if let Some(registration) = self.inventory.get_registration(&canonical_name) {
                    mcp_tools.push(McpToolInfo {
                        name: tool_name.clone(),
                        description: registration.description().unwrap_or("").to_string(),
                        provider: provider.clone(),
                        input_schema: registration.parameter_schema().cloned().unwrap_or(Value::Null),
                        // The registry index path rebuilds from stored metadata,
                        // which carries no output schema; live discovery via
                        // `ToolDiscovery` retains it.
                        output_schema: None,
                        // Stored registration metadata carries no MCP Apps
                        // linkage either; live discovery retains it.
                        ui: None,
                        // Registered tools are model tools by construction.
                        visibility: McpToolVisibility::default(),
                    });
                }
            }
        }

        Ok(mcp_tools)
    }

    /// Check if an MCP tool exists.
    pub(crate) async fn has_mcp_tool(&self, tool_name: &str) -> bool {
        self.mcp_reverse_index.read().await.contains_key(tool_name)
    }

    /// Execute an MCP tool.
    pub(crate) async fn execute_mcp_tool(&self, tool_name: &str, args: Value) -> Result<Value> {
        let client_opt = self.mcp_client.read().clone();
        if let Some(mcp_client) = client_opt {
            mcp_client.execute_mcp_tool(tool_name, &args).await
        } else {
            Err(anyhow!(
                "MCP client not available (no active MCP connections). The requested MCP tool '{tool_name}' cannot run while disconnected. Use `/mcp repair` or `mcp connect <server>` to reconnect, then retry."
            ))
        }
    }

    pub(super) async fn resolve_mcp_tool_alias(&self, tool_name: &str) -> Option<String> {
        let normalized = normalize_mcp_tool_identifier(tool_name);
        if normalized.is_empty() {
            return None;
        }

        let index = self.mcp_tool_index.read().await;
        for tools in index.values() {
            for tool in tools {
                if normalize_mcp_tool_identifier(tool) == normalized {
                    return Some(tool.clone());
                }
            }
        }

        None
    }

    /// Refresh MCP tools (reconnect to providers and update tool lists).
    pub async fn refresh_mcp_tools(&self) -> Result<()> {
        let mcp_client_opt = self.mcp_client.read().clone();
        if let Some(mcp_client) = mcp_client_opt {
            debug!("Refreshing MCP tools for {} providers", mcp_client.get_status().provider_count);

            let (listed, last_err) = self.list_mcp_tools_with_retries(&mcp_client).await;
            let tools = match listed {
                Some(list) => list,
                None => {
                    let Some(error) = last_err else {
                        warn!("Failed to refresh MCP tools without an error payload; keeping existing cache");
                        return Ok(());
                    };
                    if let Some(guidance) = vtcode_commons::detect_misconfiguration_in_anyhow(&error) {
                        return Err(anyhow!("{error:#}: {}", guidance.user_message()))
                            .context("MCP tool refresh is blocked by configuration");
                    }
                    warn!(
                        error = %error,
                        "Failed to refresh MCP tools after retries; keeping existing cache"
                    );
                    let category = classify_anyhow_error(&error);
                    self.mcp_circuit_breaker.record_failure(MCP_CIRCUIT, category);
                    return Ok(());
                }
            };
            self.install_refreshed_mcp_tools(&mcp_client, tools).await
        } else {
            debug!("No MCP client configured, pruning stale MCP proxy tools");
            self.remove_all_mcp_proxy_tools();
            self.mcp_tool_index.write().await.clear();
            self.mcp_reverse_index.write().await.clear();
            *self.cached_available_tools.write() = None;
            self.rebuild_tool_assembly().await;
            self.tool_catalog_state.note_explicit_refresh("mcp_tool_refresh_no_client");
            self.sync_policy_catalog().await;
            Ok(())
        }
    }

    /// List MCP tools under the refresh retry budget (request half of
    /// `refresh_mcp_tools`): the listing on first success, otherwise the
    /// last error once the attempt budget is spent.
    async fn list_mcp_tools_with_retries(
        &self,
        mcp_client: &Arc<McpClient>,
    ) -> (Option<Vec<McpToolInfo>>, Option<anyhow::Error>) {
        let mut tools: Option<Vec<McpToolInfo>> = None;
        let mut last_err: Option<anyhow::Error> = None;
        // Total list attempts (initial + retries) for one refresh cycle.
        const REFRESH_MAX_ATTEMPTS: u32 = 3;
        // Same 200ms-doubling, 3s-capped budget as before, via the canonical
        // policy so the delay math has one owner.
        let retry_policy = vtcode_commons::retry::RetryPolicy::from_retries(
            REFRESH_MAX_ATTEMPTS - 1,
            Duration::from_millis(200),
            Duration::from_secs(3),
            2.0,
        )
        .with_jitter(vtcode_commons::retry::RetryPolicy::DEFAULT_JITTER);
        for attempt in 0..(REFRESH_MAX_ATTEMPTS as usize) {
            match mcp_client.list_mcp_tools().await {
                Ok(list) => {
                    tools = Some(list);
                    break;
                }
                Err(err) => {
                    let retry_allowed = mcp_refresh_retry_allowed(&err);
                    last_err = Some(err);
                    if !retry_allowed {
                        warn!(attempt = attempt + 1, "MCP tool refresh failed due to configuration; skipping retries");
                        break;
                    }
                    if attempt + 1 >= REFRESH_MAX_ATTEMPTS as usize {
                        break;
                    }
                    let backoff = retry_policy.delay_for_attempt(u32::try_from(attempt).unwrap_or(u32::MAX));
                    warn!(
                        attempt = attempt + 1,
                        delay_ms = %backoff.as_millis(),
                        "Failed to list MCP tools, retrying with backoff"
                    );
                    tokio::time::sleep(backoff).await;
                }
            }
        }
        (tools, last_err)
    }

    /// Install a freshly listed tool set (response half of `refresh_mcp_tools`):
    /// prune stale proxies, register the new set, rebuild the indexes and
    /// catalog assembly, and record breaker success.
    async fn install_refreshed_mcp_tools(&self, mcp_client: &Arc<McpClient>, tools: Vec<McpToolInfo>) -> Result<()> {
        let existing_tools: Vec<String> = {
            let index = self.mcp_tool_index.read().await;
            index
                .iter()
                .flat_map(|(provider, names)| names.iter().map(move |name| format!("mcp::{provider}::{name}")))
                .collect()
        };
        for canonical_name in existing_tools {
            if let Err(err) = self.inventory.remove_tool(&canonical_name) {
                warn!(
                    tool = %canonical_name,
                    error = %err,
                    "failed to remove stale MCP proxy tool"
                );
            }
        }

        let mut provider_map: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut seen_tools = FxHashSet::default();

        for tool in &tools {
            let canonical_name = format!("mcp::{}::{}", tool.provider, tool.name);
            if !seen_tools.insert(canonical_name) {
                continue;
            }
            let registration = match build_mcp_registration(Arc::clone(mcp_client), &tool.provider, tool, None) {
                Ok(registration) => registration,
                Err(error) => {
                    warn!(%error, "Rejected MCP proxy metadata");
                    continue;
                }
            };
            if let Err(error) = self.inventory.register_tool(registration) {
                warn!(%error, "Failed to register MCP proxy tool");
                continue;
            }
            provider_map.entry(tool.provider.clone()).or_default().push(tool.name.clone());
        }

        for tools in provider_map.values_mut() {
            tools.sort();
            tools.dedup();
        }

        *self.mcp_tool_index.write().await = provider_map;
        {
            let mut reverse_index = self.mcp_reverse_index.write().await;
            reverse_index.clear();
            let index = self.mcp_tool_index.read().await;
            // First provider by name owns a colliding tool name, matching `McpClient` routing.
            for (provider, tools) in sorted_providers(&index) {
                for tool in tools {
                    let _ = reverse_index.entry(tool.clone()).or_insert_with(|| provider.clone());
                }
            }
        }

        let mcp_index = self.mcp_tool_index.read().await;
        let std_index: hashbrown::HashMap<String, Vec<String>> =
            mcp_index.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let allowlist = {
            let gateway = self.policy_gateway.clone();
            gateway.update_mcp_tools(&std_index).await?
        };
        if let Some(allowlist) = allowlist {
            mcp_client.update_allowlist(allowlist);
        }

        *self.cached_available_tools.write() = None;
        self.rebuild_tool_assembly().await;
        self.tool_catalog_state.note_explicit_refresh("mcp_tool_refresh");
        self.sync_policy_catalog().await;
        self.mcp_circuit_breaker.record_success(MCP_CIRCUIT);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{mcp_refresh_retry_allowed, sorted_providers};
    use anyhow::anyhow;
    use rustc_hash::FxHashMap;

    #[test]
    fn mcp_refresh_skips_configuration_failures_but_retries_transient_errors() {
        assert!(!mcp_refresh_retry_allowed(&anyhow!("MCP server URL invalid: endpoint must use https")));
        assert!(mcp_refresh_retry_allowed(&anyhow!("MCP server connection reset by peer")));
    }

    #[test]
    fn sorted_providers_orders_by_name_independent_of_insertion() {
        let mut index: FxHashMap<String, Vec<String>> = FxHashMap::default();
        for name in ["zeta", "Alpha", "alpha", "beta"] {
            drop(index.insert(name.to_owned(), vec![format!("{name}_tool")]));
        }

        let names: Vec<&str> = sorted_providers(&index).iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["Alpha", "alpha", "beta", "zeta"]);
    }
}
