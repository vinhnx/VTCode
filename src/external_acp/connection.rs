//! JSON-RPC connection seam between the ACP client and an agent process.
//!
//! [`AcpConnection`] is the narrow surface the client needs; [`StdioConnection`]
//! implements it over [`StdioTransport`]. Incoming agent messages are classified
//! and queued on an unbounded channel: the transport reader also delivers call
//! responses, so it must never block on a slow consumer (a bounded queue that
//! blocked the reader could deadlock a turn waiting for its own response).

use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Weak};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use vtcode_acp::{AcpError, StdioTransport, StdioTransportOptions};

/// JSON-RPC "internal error": the client could not accept a request.
pub(crate) const INTERNAL_ERROR: i32 = -32603;
/// JSON-RPC "method not found".
pub(crate) const METHOD_NOT_FOUND: i32 = -32601;
/// JSON-RPC "invalid params".
pub(crate) const INVALID_PARAMS: i32 = -32602;
/// ACP "authentication required": the agent needs the user to sign in.
pub(crate) const AUTH_REQUIRED: i32 = -32000;

/// A message the agent sent to the client.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Incoming {
    /// Agent-to-client request; must be answered with `respond`/`respond_error`
    /// echoing `id` unchanged (agents may use string ids).
    Request { id: Value, method: String, params: Value },
    /// Agent-to-client notification.
    Notification { method: String, params: Value },
}

impl Incoming {
    /// Classify a raw non-response JSON-RPC message. Messages without a string
    /// `method` are not requests or notifications and are dropped.
    fn classify(mut message: Value) -> Option<Self> {
        let method = message.get("method")?.as_str()?.to_string();
        let params = message.get_mut("params").map(Value::take).unwrap_or(Value::Null);
        Some(match message.get_mut("id").map(Value::take) {
            Some(id) if !id.is_null() => Self::Request { id, method, params },
            _ => Self::Notification { method, params },
        })
    }
}

/// What the router consumes: agent messages plus ordering barriers.
#[derive(Debug)]
pub(crate) enum Inbound {
    Message(Incoming),
    /// Completed once every message queued before it has been dispatched.
    Barrier(oneshot::Sender<()>),
}

impl From<Incoming> for Inbound {
    fn from(message: Incoming) -> Self {
        Self::Message(message)
    }
}

/// Error from a client-to-agent call.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum RpcError {
    /// The agent answered with a JSON-RPC error object.
    #[error("{message} (JSON-RPC {code})")]
    Remote { code: i32, message: String },
    /// The call did not get a reply in time.
    #[error("{0}")]
    Timeout(String),
    /// The connection failed: EOF, closed writer, or a local refusal.
    #[error("{0}")]
    Transport(String),
}

impl RpcError {
    /// The JSON-RPC error code when the agent returned one.
    #[must_use]
    pub(crate) fn code(&self) -> Option<i32> {
        match self {
            Self::Remote { code, .. } => Some(*code),
            Self::Timeout(_) | Self::Transport(_) => None,
        }
    }
}

impl From<AcpError> for RpcError {
    fn from(error: AcpError) -> Self {
        match error {
            AcpError::RemoteError { message, code, .. } => {
                Self::Remote { code: code.unwrap_or(INTERNAL_ERROR), message }
            }
            AcpError::Timeout(message) => Self::Timeout(message),
            other => Self::Transport(other.to_string()),
        }
    }
}

/// Narrow JSON-RPC surface used by the ACP client.
#[async_trait]
pub(crate) trait AcpConnection: Send + Sync {
    /// Send a request. `deadline: None` waits for the reply or a transport
    /// failure; use it only for `session/prompt`, which replies at turn end.
    async fn call(&self, method: &str, params: Value, deadline: Option<Duration>) -> Result<Value, RpcError>;
    fn notify(&self, method: &str, params: Value) -> Result<(), RpcError>;
    fn respond(&self, id: Value, result: Value) -> Result<(), RpcError>;
    fn respond_error(&self, id: Value, code: i32, message: &str) -> Result<(), RpcError>;

    /// Wait until every agent message received so far has been dispatched.
    ///
    /// A `session/prompt` reply resolves its call directly, while the turn's
    /// `session/update` notifications reach the handler through the router
    /// queue: the reply can win that race. Awaiting the barrier after the reply
    /// guarantees the handler saw every update the agent sent before it.
    async fn barrier(&self) {}
}

/// [`AcpConnection`] over a spawned agent's stdio.
pub(crate) struct StdioConnection {
    transport: StdioTransport,
    /// Weak, so the queue still closes (ending the router) when the
    /// transport's reader drops its sender.
    inbound: mpsc::WeakUnboundedSender<Inbound>,
}

impl StdioConnection {
    /// Wrap a transport and start classifying incoming messages onto the
    /// returned queue. Requests the queue can no longer accept (the client
    /// shut down) are answered with an error so the agent never waits forever.
    pub(crate) fn attach(transport: StdioTransport) -> (Arc<Self>, mpsc::UnboundedReceiver<Inbound>) {
        let (incoming_tx, incoming_rx) = mpsc::unbounded_channel();
        let connection = Arc::new(Self { transport, inbound: incoming_tx.downgrade() });
        let weak: Weak<Self> = Arc::downgrade(&connection);
        connection.transport.set_notification_handler(Arc::new(move |message| {
            let Some(incoming) = Incoming::classify(message) else {
                return Ok(());
            };
            if let Err(mpsc::error::SendError(Inbound::Message(Incoming::Request { id, method, .. }))) =
                incoming_tx.send(incoming.into())
                && let Some(connection) = weak.upgrade()
            {
                connection
                    .transport
                    .respond_error_value(id, INTERNAL_ERROR, format!("VT Code is no longer handling `{method}`"))
                    .map_err(|error| anyhow!(error.to_string()))?;
            }
            Ok(())
        }));
        (connection, incoming_rx)
    }
}

#[async_trait]
impl AcpConnection for StdioConnection {
    async fn call(&self, method: &str, params: Value, deadline: Option<Duration>) -> Result<Value, RpcError> {
        Ok(self.transport.call_with_timeout(method, params, deadline).await?)
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), RpcError> {
        Ok(self.transport.notify(method, params)?)
    }

    fn respond(&self, id: Value, result: Value) -> Result<(), RpcError> {
        Ok(self.transport.respond_value(id, result)?)
    }

    fn respond_error(&self, id: Value, code: i32, message: &str) -> Result<(), RpcError> {
        Ok(self.transport.respond_error_value(id, code, message)?)
    }

    async fn barrier(&self) {
        let Some(inbound) = self.inbound.upgrade() else {
            return;
        };
        let (done_tx, done_rx) = oneshot::channel();
        if inbound.send(Inbound::Barrier(done_tx)).is_ok() {
            // An error means the router stopped; nothing is left to wait for.
            let _ = done_rx.await;
        }
    }
}

/// Launch description for an agent process.
#[derive(Debug, Clone)]
pub(crate) struct AgentLaunch<'a> {
    pub(crate) command: &'a str,
    pub(crate) args: &'a [String],
    pub(crate) cwd: &'a Path,
    /// Complete child environment; the parent environment is not inherited.
    pub(crate) env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    /// Default deadline for bounded calls.
    pub(crate) rpc_timeout: Duration,
}

/// Spawn an agent with a cleared environment and wire a stdio transport.
/// The child is killed when the returned transport is dropped.
pub(crate) fn spawn_agent(launch: AgentLaunch<'_>) -> Result<StdioTransport> {
    let mut command = Command::new(launch.command);
    command
        .args(launch.args)
        .current_dir(launch.cwd)
        .env_clear()
        .envs(launch.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Own process group: a terminal Ctrl+C reaches VT Code, which cancels the
    // turn over ACP, instead of killing the agent mid-turn.
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow!(
                "`{}` was not found on PATH; install it or set `agent.external_acp.command` to its absolute path",
                launch.command
            )
        } else {
            anyhow!("failed to launch `{}`: {error}", launch.command)
        }
    })?;
    let stdin = child.stdin.take().context("agent stdin was not piped")?;
    let stdout = child.stdout.take().context("agent stdout was not piped")?;
    let stderr = child.stderr.take().context("agent stderr was not piped")?;
    Ok(StdioTransport::from_child_with_options(
        child,
        stdin,
        stdout,
        stderr,
        launch.rpc_timeout,
        StdioTransportOptions { include_jsonrpc_version: true },
    ))
}

#[cfg(test)]
mod tests;
