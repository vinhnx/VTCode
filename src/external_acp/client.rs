//! ACP client: protocol negotiation and capability-gated session lifecycle.
//!
//! Every lifecycle method checks the capability recorded at `initialize`
//! before sending anything: a method the agent did not advertise fails
//! locally with [`Unadvertised`] and never reaches the wire, so callers can
//! fall back (resume, then load, then a new session) without probing.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    AGENT_METHOD_NAMES, AgentCapabilities, AuthMethod, CancelNotification, CloseSessionRequest, ContentBlock,
    Implementation, InitializeRequest, InitializeResponse, LoadSessionRequest, LoadSessionResponse, McpServer,
    NewSessionRequest, NewSessionResponse, PromptRequest, PromptResponse, ResumeSessionRequest, ResumeSessionResponse,
    SessionConfigId, SessionConfigOptionValue, SetSessionConfigOptionRequest, SetSessionConfigOptionResponse,
};
use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::connection::AcpConnection;
use super::permissions::PermissionGate;
use super::preset::PresetSpec;

/// A lifecycle method or prompt content type the agent did not advertise.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{agent} does not support {feature}")]
pub(crate) struct Unadvertised {
    pub(crate) agent: &'static str,
    pub(crate) feature: &'static str,
}

/// What the agent reported during `initialize`.
#[derive(Debug, Clone)]
pub(crate) struct NegotiatedAgent {
    pub(crate) info: Option<Implementation>,
    pub(crate) capabilities: AgentCapabilities,
    pub(crate) auth_methods: Vec<AuthMethod>,
}

/// Session roots and MCP servers sent with new/load/resume.
#[derive(Debug, Clone)]
pub(crate) struct SessionRoots {
    /// Absolute working directory.
    pub(crate) cwd: PathBuf,
    pub(crate) additional_directories: Vec<PathBuf>,
    pub(crate) mcp_servers: Vec<McpServer>,
}

pub(crate) struct ExternalAcpClient {
    connection: Arc<dyn AcpConnection>,
    preset: &'static PresetSpec,
    agent: NegotiatedAgent,
    permissions: Arc<PermissionGate>,
}

impl ExternalAcpClient {
    /// Negotiate ACP v1. An agent that answers with any other protocol version
    /// is rejected: the caller drops the connection, which reaps the child.
    pub(crate) async fn initialize(
        connection: Arc<dyn AcpConnection>,
        preset: &'static PresetSpec,
        permissions: Arc<PermissionGate>,
        deadline: Duration,
    ) -> Result<Self> {
        let request = InitializeRequest::new(ProtocolVersion::V1)
            .client_capabilities(preset.client_capabilities())
            .client_info(
                Implementation::new("vtcode", env!("CARGO_PKG_VERSION"))
                    .title(vtcode_core::config::constants::app::DISPLAY_NAME.to_string()),
            );
        let response: InitializeResponse =
            call_typed(connection.as_ref(), AGENT_METHOD_NAMES.initialize, &request, Some(deadline))
                .await
                .with_context(|| format!("{} did not complete the ACP handshake", preset.display_name))?;
        if response.protocol_version != ProtocolVersion::V1 {
            bail!(
                "{} negotiated ACP protocol version {}, but VT Code supports only version 1",
                preset.display_name,
                response.protocol_version
            );
        }
        let agent = NegotiatedAgent {
            info: response.agent_info,
            capabilities: response.agent_capabilities,
            auth_methods: response.auth_methods,
        };
        Ok(Self { connection, preset, agent, permissions })
    }

    #[must_use]
    pub(crate) fn agent(&self) -> &NegotiatedAgent {
        &self.agent
    }

    #[must_use]
    pub(crate) fn preset(&self) -> &'static PresetSpec {
        self.preset
    }

    pub(crate) async fn new_session(&self, roots: &SessionRoots, deadline: Duration) -> Result<NewSessionResponse> {
        self.require_additional_directories(roots)?;
        let request = NewSessionRequest::new(roots.cwd.clone())
            .additional_directories(roots.additional_directories.clone())
            .mcp_servers(roots.mcp_servers.clone());
        self.call(AGENT_METHOD_NAMES.session_new, &request, Some(deadline)).await
    }

    /// Resume without replay. Requires `sessionCapabilities.resume`.
    pub(crate) async fn resume_session(
        &self,
        session_id: &str,
        roots: &SessionRoots,
        deadline: Duration,
    ) -> Result<ResumeSessionResponse> {
        self.require(self.agent.capabilities.session_capabilities.resume.is_some(), "session/resume")?;
        self.require_additional_directories(roots)?;
        let request = ResumeSessionRequest::new(session_id.to_string(), roots.cwd.clone())
            .additional_directories(roots.additional_directories.clone())
            .mcp_servers(roots.mcp_servers.clone());
        self.call(AGENT_METHOD_NAMES.session_resume, &request, Some(deadline)).await
    }

    /// Load with history replay. Requires `loadSession`. The agent streams the
    /// history as `session/update` notifications before replying, so this call
    /// has no deadline beyond transport failure, and returns only after the
    /// handler has seen the whole replay.
    pub(crate) async fn load_session(&self, session_id: &str, roots: &SessionRoots) -> Result<LoadSessionResponse> {
        self.require(self.agent.capabilities.load_session, "session/load")?;
        self.require_additional_directories(roots)?;
        let request = LoadSessionRequest::new(session_id.to_string(), roots.cwd.clone())
            .additional_directories(roots.additional_directories.clone())
            .mcp_servers(roots.mcp_servers.clone());
        let response = self.call(AGENT_METHOD_NAMES.session_load, &request, None).await;
        self.connection.barrier().await;
        response
    }

    /// Set one session config option (for example the model selector).
    /// The caller gates on the agent advertising the option in the
    /// session's `configOptions`; there is no separate capability flag.
    pub(crate) async fn set_config_option(
        &self,
        session_id: &str,
        config_id: SessionConfigId,
        value: SessionConfigOptionValue,
        deadline: Duration,
    ) -> Result<SetSessionConfigOptionResponse> {
        let request = SetSessionConfigOptionRequest::new(session_id.to_string(), config_id, value);
        self.call(AGENT_METHOD_NAMES.session_set_config_option, &request, Some(deadline))
            .await
    }

    pub(crate) async fn close_session(&self, session_id: &str, deadline: Duration) -> Result<()> {
        self.require(self.agent.capabilities.session_capabilities.close.is_some(), "session/close")?;
        let _: Value = self
            .call(AGENT_METHOD_NAMES.session_close, &CloseSessionRequest::new(session_id.to_string()), Some(deadline))
            .await?;
        Ok(())
    }

    /// Run one prompt turn. Replies only when the turn ends, so the call waits
    /// without a deadline; cancel with [`Self::cancel`]. Returns only after the
    /// handler has seen every `session/update` the agent sent before replying:
    /// the reply resolves the call directly while updates go through the
    /// router queue, so without the barrier the turn's tail could be lost.
    pub(crate) async fn prompt(&self, session_id: &str, prompt: Vec<ContentBlock>) -> Result<PromptResponse> {
        for block in &prompt {
            self.require_prompt_content(block)?;
        }
        self.permissions.begin_turn();
        let response = self
            .call(AGENT_METHOD_NAMES.session_prompt, &PromptRequest::new(session_id.to_string(), prompt), None)
            .await;
        self.connection.barrier().await;
        response
    }

    /// Cancel the running turn: notify the agent, then answer every pending
    /// permission request `cancelled`, as the protocol requires.
    pub(crate) fn cancel(&self, session_id: &str) -> Result<()> {
        let params = serde_json::to_value(CancelNotification::new(session_id.to_string()))?;
        let sent = self.connection.notify(AGENT_METHOD_NAMES.session_cancel, params);
        self.permissions.cancel_turn();
        sent.map_err(|error| anyhow!(error)).context("failed to send session/cancel")
    }

    fn require(&self, advertised: bool, feature: &'static str) -> Result<()> {
        if advertised {
            Ok(())
        } else {
            Err(Unadvertised { agent: self.preset.display_name, feature }.into())
        }
    }

    fn require_additional_directories(&self, roots: &SessionRoots) -> Result<()> {
        let supported = self.agent.capabilities.session_capabilities.additional_directories.is_some();
        self.require(roots.additional_directories.is_empty() || supported, "additional workspace directories")
    }

    fn require_prompt_content(&self, block: &ContentBlock) -> Result<()> {
        let caps = &self.agent.capabilities.prompt_capabilities;
        match block {
            ContentBlock::Text(_) | ContentBlock::ResourceLink(_) => Ok(()),
            ContentBlock::Image(_) => self.require(caps.image, "image prompts"),
            ContentBlock::Audio(_) => self.require(caps.audio, "audio prompts"),
            ContentBlock::Resource(_) => self.require(caps.embedded_context, "embedded resource prompts"),
            _ => self.require(false, "this prompt content type"),
        }
    }

    async fn call<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        method: &str,
        request: &Req,
        deadline: Option<Duration>,
    ) -> Result<Resp> {
        call_typed(self.connection.as_ref(), method, request, deadline)
            .await
            .with_context(|| format!("{} failed `{method}`", self.preset.display_name))
    }
}

async fn call_typed<Req: Serialize, Resp: DeserializeOwned>(
    connection: &dyn AcpConnection,
    method: &str,
    request: &Req,
    deadline: Option<Duration>,
) -> Result<Resp> {
    let params = serde_json::to_value(request).with_context(|| format!("failed to encode `{method}`"))?;
    let result = connection.call(method, params, deadline).await.map_err(anyhow::Error::from)?;
    serde_json::from_value(result).with_context(|| format!("agent sent a malformed `{method}` response"))
}

#[cfg(test)]
mod tests;
