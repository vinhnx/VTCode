//! MCP connection pool for efficient provider management
//!
//! This module provides connection pooling and parallel initialization
//! for MCP providers to eliminate sequential connection bottlenecks.

use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tracing::{info, warn};

use super::{McpElicitationHandler, McpProvider, McpSandboxContext, apply_ui_extension_gate};
use rmcp::model::{ClientCapabilities, InitializeRequestParams};
use vtcode_commons::MultiErrors;
use vtcode_config::mcp::{McpAllowListConfig, McpProviderConfig};

/// MCP connection pool for efficient provider management
pub(crate) struct McpConnectionPool {
    /// Connection semaphore to limit concurrent connections
    connection_semaphore: Arc<Semaphore>,
    /// Connection timeout
    connection_timeout: Duration,
}

impl McpConnectionPool {
    pub(crate) fn new(max_concurrent_connections: usize, connection_timeout_seconds: u64) -> Self {
        Self {
            connection_semaphore: Arc::new(Semaphore::new(max_concurrent_connections)),
            connection_timeout: Duration::from_secs(connection_timeout_seconds),
        }
    }

    /// Initialize multiple providers in parallel with controlled concurrency
    pub(crate) async fn initialize_providers_parallel(
        &self,
        provider_configs: Vec<McpProviderConfig>,
        elicitation_handler: Option<Arc<dyn McpElicitationHandler>>,
        sandbox_context: Option<McpSandboxContext>,
        tool_timeout: Option<Duration>,
        allowlist_snapshot: &McpAllowListConfig,
        advertise_ui_apps: bool,
    ) -> Result<Vec<(String, Arc<McpProvider>)>, McpPoolError> {
        use futures::future::join_all;

        // Create initialization tasks for each provider
        let tasks: Vec<_> = provider_configs
            .into_iter()
            .map(|config| {
                let elicitation_handler = elicitation_handler.clone();
                let sandbox_context = sandbox_context.clone();
                let allowlist_snapshot = allowlist_snapshot.clone();

                async move {
                    self.initialize_provider(
                        config,
                        elicitation_handler,
                        sandbox_context,
                        tool_timeout.unwrap_or(Duration::from_secs(30)),
                        allowlist_snapshot,
                        advertise_ui_apps,
                    )
                    .await
                }
            })
            .collect();

        // Execute all tasks in parallel
        let results = join_all(tasks).await;

        // Collect successful connections, accumulating errors
        let mut successful_providers = Vec::new();
        let mut errors: MultiErrors<McpPoolError> = MultiErrors::new();

        for result in results {
            if let Some(provider) = errors.collect_result(result) {
                successful_providers.push(provider);
            }
        }

        if !errors.is_empty() {
            warn!("Some MCP provider connections failed: {errors}");
        }

        Ok(successful_providers)
    }

    /// Initialize a single provider with connection pooling
    async fn initialize_provider(
        &self,
        config: McpProviderConfig,
        elicitation_handler: Option<Arc<dyn McpElicitationHandler>>,
        sandbox_context: Option<McpSandboxContext>,
        tool_timeout: Duration,
        allowlist_snapshot: McpAllowListConfig,
        advertise_ui_apps: bool,
    ) -> Result<(String, Arc<McpProvider>), McpPoolError> {
        // Acquire semaphore permit to limit concurrent connections
        let _permit = self
            .connection_semaphore
            .acquire()
            .await
            .map_err(|e| McpPoolError::SemaphoreError(e.to_string()))?;

        info!("Initializing MCP provider '{}'", config.name);

        // Connect to provider with timeout
        let provider = tokio::time::timeout(
            self.connection_timeout,
            McpProvider::connect(config.clone(), elicitation_handler, sandbox_context),
        )
        .await
        .map_err(|_e| McpPoolError::ConnectionTimeout(config.name.clone()))?
        .map_err(|e| McpPoolError::ConnectionError(config.name.clone(), e.to_string()))?;

        // Initialize the provider with proper parameters
        let provider_startup_timeout = self.resolve_startup_timeout(&config);
        let initialize_params = build_pool_initialize_params(advertise_ui_apps);
        let tool_timeout_opt = Some(tool_timeout);

        if let Err(err) = provider
            .initialize(initialize_params, provider_startup_timeout, tool_timeout_opt, &allowlist_snapshot)
            .await
        {
            return Err(McpPoolError::InitializationError(config.name.clone(), err.to_string()));
        }

        // Refresh tools
        if let Err(err) = provider
            .cached_tools_or_refresh_shared(&allowlist_snapshot, tool_timeout_opt)
            .await
        {
            warn!("Failed to fetch tools for provider '{}': {}", config.name, err);
        }

        info!("Successfully initialized MCP provider '{}'", config.name);

        Ok((config.name.clone(), Arc::new(provider)))
    }

    /// Resolve startup timeout based on provider configuration
    fn resolve_startup_timeout(&self, config: &McpProviderConfig) -> Option<Duration> {
        config.startup_timeout_ms.map(Duration::from_millis)
    }
}

/// Build initialize params for an MCP provider
fn build_pool_initialize_params(advertise_ui_apps: bool) -> InitializeRequestParams {
    let mut capabilities = ClientCapabilities::default();
    apply_ui_extension_gate(&mut capabilities, advertise_ui_apps);
    InitializeRequestParams::new(capabilities, super::utils::build_client_implementation())
        .with_protocol_version(super::rmcp_client::latest_protocol_version())
}

/// MCP connection pool errors
#[derive(Debug, thiserror::Error)]
pub enum McpPoolError {
    #[error("Connection timeout for provider '{0}'")]
    ConnectionTimeout(String),

    #[error("Connection error for provider '{0}': {1}")]
    ConnectionError(String, String),

    #[error("Initialization timeout for provider '{0}'")]
    InitializationTimeout(String),

    #[error("Initialization error for provider '{0}': {1}")]
    InitializationError(String, String),

    #[error("Provider not found: {0}")]
    ProviderNotFound(String),

    #[error("Tool execution error for provider '{0}': {1}")]
    ToolExecutionError(String, String),

    #[error("Semaphore error: {0}")]
    SemaphoreError(String),
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[tokio::test]
    async fn test_connection_pool_semaphore_limits() {
        let pool = McpConnectionPool::new(3, 30);

        // Acquire 3 permits
        let permit1 = pool.connection_semaphore.acquire().await.unwrap();
        let _permit2 = pool.connection_semaphore.acquire().await.unwrap();
        let _permit3 = pool.connection_semaphore.acquire().await.unwrap();

        assert_eq!(pool.connection_semaphore.available_permits(), 0);

        // Releasing one permit admits exactly one more connection.
        drop(permit1);
        let _permit4 = pool.connection_semaphore.acquire().await.unwrap();
        assert_eq!(pool.connection_semaphore.available_permits(), 0);
    }

    #[test]
    fn test_connection_pool_error_display() {
        let error = McpPoolError::ConnectionTimeout("test_provider".to_string());
        assert!(error.to_string().contains("test_provider"));

        let error = McpPoolError::InitializationError("auth".to_string(), "invalid credentials".to_string());
        assert!(error.to_string().contains("auth"));
        assert!(error.to_string().contains("invalid credentials"));
    }

    #[test]
    fn pool_initialize_params_gate_ui_extension_on_flag() {
        let advertised = build_pool_initialize_params(true);
        assert!(
            advertised
                .capabilities
                .extensions
                .as_ref()
                .is_some_and(|extensions| extensions.contains_key("io.modelcontextprotocol/ui")),
        );
        let silent = build_pool_initialize_params(false);
        assert_eq!(silent.capabilities.extensions, None);
    }
}
