//! Provider connection, retry, timeout, and initialize-handshake helpers for [`McpClient`].

use anyhow::{Context, Result, bail};
use rmcp::model::{ClientCapabilities, InitializeRequestParams, RootsCapabilities};
use std::time::Duration;
use tracing::warn;
use url::Url;
use vtcode_commons::sanitizer::sanitize_provider_diagnostic;
use vtcode_config::mcp::{McpProviderConfig, McpTransportConfig};

use super::McpClient;
use crate::{McpProvider, RmcpClient, apply_ui_extension_gate};

/// Who asked for a provider connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ConnectTrigger {
    /// Session startup, for every enabled provider.
    Startup,
    /// An explicit `connect_server` call.
    Requested,
}

/// Describe a failed connection for the log, the transcript, and status output.
///
/// HTTP errors quote the endpoint, whose user info and query can hold
/// credentials that the pattern-based redaction does not recognize.
pub(super) fn describe_failure(provider_config: &McpProviderConfig, err: &anyhow::Error) -> String {
    let mut text = format!("{err:#}");
    if let McpTransportConfig::Http(http) = &provider_config.transport
        && !http.endpoint.is_empty()
    {
        let redacted = RmcpClient::redacted_endpoint_for_log(&http.endpoint);
        text = text.replace(&http.endpoint, &redacted);
        // The HTTP client quotes its own normalized form, with the user info moved to a header.
        if let Ok(mut url) = Url::parse(&http.endpoint) {
            text = text.replace(url.as_str(), &redacted);
            if url.set_username("").is_ok() && url.set_password(None).is_ok() {
                text = text.replace(url.as_str(), &redacted);
            }
        }
    }
    sanitize_provider_diagnostic(text)
}

impl McpClient {
    /// Connect one provider, complete its handshake, and warm its tool cache.
    ///
    /// Startup and `connect_server` both come through here, so the admission
    /// rules and timeouts cannot differ between them. Only `connect_server`
    /// retries: at startup a broken provider must not hold up the others.
    pub(super) async fn connect_and_initialize_provider(
        &self,
        provider_config: &McpProviderConfig,
        trigger: ConnectTrigger,
    ) -> Result<McpProvider> {
        if let Some(reason) = self.admission_refusal(provider_config) {
            bail!("Cannot connect MCP server '{}': {reason}", provider_config.name);
        }

        let retries = match trigger {
            ConnectTrigger::Startup => 0,
            ConnectTrigger::Requested => self.provider_retries(),
        };
        let mut attempt = 0;
        let provider = loop {
            match self.connect_and_initialize_provider_once(provider_config, trigger).await {
                Ok(provider) => break provider,
                Err(err) if attempt >= retries => return Err(err),
                Err(err) => {
                    warn!(
                        provider = provider_config.name.as_str(),
                        attempt = attempt + 1,
                        retries_remaining = retries - attempt,
                        error = describe_failure(provider_config, &err),
                        "MCP provider initialization failed; retrying"
                    );
                    tokio::time::sleep(Self::provider_retry_delay(attempt)).await;
                    attempt += 1;
                }
            }
        };

        let allowlist = self.state.read().allowlist.clone();
        // The first listing belongs to startup, so it gets the startup deadline.
        // The tool timeout can be long or off, and a server that never answers
        // here would block every later listing too.
        let listing = provider.cached_tools_or_refresh_shared(&allowlist, None);
        let listed = match self.resolve_startup_timeout(provider_config) {
            Some(deadline) => tokio::time::timeout(deadline, listing)
                .await
                .with_context(|| format!("Timed out listing the tools of MCP provider '{}'", provider_config.name))?,
            None => listing.await,
        };
        if let Err(err) = listed {
            let failure = describe_failure(provider_config, &err);
            warn!("Connected MCP server '{}' but failed to refresh tools: {failure}", provider_config.name);
        }
        Ok(provider)
    }

    async fn connect_and_initialize_provider_once(
        &self,
        provider_config: &McpProviderConfig,
        trigger: ConnectTrigger,
    ) -> Result<McpProvider> {
        let connect = McpProvider::connect(
            provider_config.clone(),
            self.elicitation_handler.clone(),
            self.sandbox_context.clone(),
        );
        let provider = tokio::time::timeout(self.connection_timeout(), connect)
            .await
            .with_context(|| format!("Timed out connecting to MCP provider '{}'", provider_config.name))?
            .with_context(|| format!("Failed to connect to MCP provider '{}'", provider_config.name))?;
        provider
            .initialize(self.build_initialize_params(trigger), self.resolve_startup_timeout(provider_config))
            .await
            .with_context(|| format!("Failed to initialize MCP provider '{}'", provider_config.name))?;
        Ok(provider)
    }

    /// Bounds the connect phase. It clamps to one second so that `0` cannot
    /// produce an instantly-failing deadline.
    pub(super) fn connection_timeout(&self) -> Duration {
        Duration::from_secs(self.config.connection_timeout_seconds.max(1))
    }

    /// Why the configuration forbids connecting this provider, if it does.
    pub(super) fn admission_refusal(&self, provider_config: &McpProviderConfig) -> Option<String> {
        if let Some(reason) = self.requirement_mismatch_reason(provider_config) {
            return Some(reason);
        }
        let http_disabled = matches!(provider_config.transport, McpTransportConfig::Http(_))
            && !self.config.experimental_use_rmcp_client;
        http_disabled.then(|| "HTTP servers need `experimental_use_rmcp_client = true`".to_owned())
    }

    pub(super) fn startup_timeout(&self) -> Option<Duration> {
        match self.config.startup_timeout_seconds {
            Some(0) => None,
            Some(value) => Some(Duration::from_secs(value)),
            None => self.request_timeout(),
        }
    }

    fn requirement_mismatch_reason(&self, provider_config: &McpProviderConfig) -> Option<String> {
        let requirements = &self.config.requirements;
        if !requirements.enforce {
            return None;
        }

        match &provider_config.transport {
            McpTransportConfig::Stdio(stdio) => {
                if requirements
                    .allowed_stdio_commands
                    .iter()
                    .any(|allowed| allowed == &stdio.command)
                {
                    None
                } else {
                    Some(format!("stdio command '{}' is not allowlisted", stdio.command))
                }
            }
            McpTransportConfig::Http(http) => {
                if requirements
                    .allowed_http_endpoints
                    .iter()
                    .any(|allowed| allowed == &http.endpoint)
                {
                    None
                } else {
                    let endpoint = RmcpClient::redacted_endpoint_for_log(&http.endpoint);
                    Some(format!("HTTP endpoint '{endpoint}' is not allowlisted"))
                }
            }
        }
    }

    pub(super) fn resolve_startup_timeout(&self, provider_config: &McpProviderConfig) -> Option<Duration> {
        if let Some(timeout_ms) = provider_config.startup_timeout_ms {
            if timeout_ms == 0 {
                None
            } else {
                Some(Duration::from_millis(timeout_ms))
            }
        } else {
            self.startup_timeout()
        }
    }

    pub(super) fn provider_retries(&self) -> usize {
        self.config.retry_attempts.try_into().unwrap_or(usize::MAX)
    }

    #[must_use]
    pub(super) fn provider_retry_delay(attempt_idx: usize) -> Duration {
        // Canonical 250ms-to-5s curve with the standard jitter: concurrent
        // provider reconnects must not retry in lockstep.
        let attempt = u32::try_from(attempt_idx).unwrap_or(u32::MAX);
        vtcode_commons::retry::RetryPolicy::from_retries(
            u32::MAX,
            Duration::from_millis(250),
            Duration::from_secs(5),
            2.0,
        )
        .with_jitter(vtcode_commons::retry::RetryPolicy::DEFAULT_JITTER)
        .delay_for_attempt(attempt)
    }

    pub(super) fn tool_timeout(&self) -> Option<Duration> {
        match self.config.tool_timeout_seconds {
            Some(0) => None,
            Some(value) => Some(Duration::from_secs(value)),
            None => self.request_timeout(),
        }
    }

    pub(super) fn request_timeout(&self) -> Option<Duration> {
        if self.config.request_timeout_seconds == 0 {
            None
        } else {
            Some(Duration::from_secs(self.config.request_timeout_seconds))
        }
    }

    /// Startup does not offer `roots` or `elicitation`: the first would give every
    /// configured server the workspace path, and the interactive handler declines
    /// all requests in TUI mode, so servers do better with their own fallback.
    pub(super) fn build_initialize_params(&self, trigger: ConnectTrigger) -> InitializeRequestParams {
        let mut capabilities = ClientCapabilities::default();
        let requested = trigger == ConnectTrigger::Requested;
        if requested {
            let mut roots_cap = RootsCapabilities::default();
            roots_cap.list_changed = Some(true);
            capabilities.roots = Some(roots_cap);
        }

        if requested && self.elicitation_handler.is_some() {
            // Elicitation is now a first-class capability in rmcp
            capabilities.elicitation = Some(
                rmcp::model::ElicitationCapability::new()
                    .with_form(rmcp::model::FormElicitationCapability::new().with_schema_validation(true)),
            );
        }

        apply_ui_extension_gate(&mut capabilities, self.config.ui.apps.advertises_ui_extension());

        InitializeRequestParams::new(capabilities, crate::utils::build_client_implementation())
            .with_protocol_version(crate::rmcp_client::latest_protocol_version())
    }
}
