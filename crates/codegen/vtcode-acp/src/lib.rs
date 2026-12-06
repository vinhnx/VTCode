#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
//! ACP (Agent Communication Protocol) support for VT Code.
//!
//! Canonical surface is the SACP stdio agent in `zed` (`StandardAcpAdapter`,
//! `ZedAcpAdapter`). The `capabilities`/`session`/`jsonrpc` modules
//! hold wire types kept for compatibility and must not be extended
//! for new protocol work.

pub mod capabilities;
pub mod error;
pub mod jsonrpc;
pub mod permissions;
pub mod reports;
pub mod session;
pub mod tooling;
mod tooling_provider;
pub mod transport;
pub mod workspace;
mod zed;

/// Compatibility facade re-exporting the upstream
/// [`agent_client_protocol`](https://docs.rs/agent-client-protocol) v1 schema
/// types that the ACP bridge uses internally. Since SDK 5.0 each version's
/// messages live under `agent_client_protocol::v1::schema`; the version-neutral
/// `Error` lives at the crate root and `ProtocolVersion` under `agent_client_protocol::schema`.
pub(crate) mod acp {
    pub(crate) use agent_client_protocol::Error;
    pub(crate) use agent_client_protocol::schema::ProtocolVersion;
    pub(crate) use agent_client_protocol::v1::schema::*;
}

pub use error::{AcpError, AcpResult};
pub use transport::{StdioTransport, StdioTransportOptions};
pub use zed::{StandardAcpAdapter, ZedAcpAdapter, lifecycle_schema_document};

use std::sync::{Arc, OnceLock};

/// Connection context handle for in-handler notification sending.
///
/// In ACP 1.0+ the agent emits session notifications by calling
/// `cx.send_notification(...)` from inside a request handler. To preserve the
/// original "send update from any method" flow, the bridge stores the active
/// [`zed::connection::ConnectionHandle`] in a [`OnceLock`] for the lifetime of the connection.
static ACP_CONNECTION: OnceLock<Arc<zed::connection::ConnectionHandle>> = OnceLock::new();

/// Register the global ACP connection from the host protocol.
///
/// Returns `Err` with the provided connection if one has already been
/// registered. Callers may drop the returned connection or reuse it as needed.
pub(crate) fn register_acp_connection(
    connection: Arc<zed::connection::ConnectionHandle>,
) -> Result<(), Arc<zed::connection::ConnectionHandle>> {
    ACP_CONNECTION.set(connection)
}

/// Retrieve the registered ACP connection, if available.
pub fn acp_connection() -> Option<Arc<zed::connection::ConnectionHandle>> {
    ACP_CONNECTION.get().cloned()
}
