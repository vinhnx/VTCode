//! Dispatch of agent-to-client messages.
//!
//! Notifications are delivered to the handler inline, in arrival order, so
//! transcript updates never reorder. Every agent request is answered from its
//! own task: a permission prompt waiting on the user must not stall later
//! `session/update` notifications or other requests.

use std::sync::Arc;

use agent_client_protocol::v1::schema::{
    CLIENT_METHOD_NAMES, ReadTextFileRequest, RequestPermissionRequest, RequestPermissionResponse, WriteTextFileRequest,
};
use async_trait::async_trait;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::connection::{AcpConnection, INTERNAL_ERROR, INVALID_PARAMS, Inbound, Incoming, METHOD_NOT_FOUND};
use super::fs_proxy::FsProxy;
use super::permissions::{PermissionGate, PermissionVerdict, ResolvedPermission, resolve_permission};

const LOG_TARGET: &str = "vtcode.external_acp.router";

/// Client-side behaviour the router delegates to.
#[async_trait]
pub(crate) trait ClientHandler: Send + Sync {
    /// One `session/update`, in arrival order. `update` is the raw `update`
    /// object so unknown variants survive to the mapper.
    fn session_update(&self, session_id: &str, update: Value);

    /// Ask the user about a permission request. Dropped (and resolved as
    /// cancelled) when the turn is cancelled first, so it must be cancel-safe.
    async fn request_permission(&self, request: &RequestPermissionRequest) -> PermissionVerdict;

    /// Observe the outcome actually sent to the agent.
    fn permission_resolved(&self, request: &RequestPermissionRequest, resolved: &ResolvedPermission);
}

/// Drain `incoming` until the connection closes. `fs` serves `fs/*`
/// requests; without it (the capability is not advertised) they are refused.
pub(crate) fn spawn_router(
    mut incoming: mpsc::UnboundedReceiver<Inbound>,
    connection: Arc<dyn AcpConnection>,
    handler: Arc<dyn ClientHandler>,
    permissions: Arc<PermissionGate>,
    fs: Option<Arc<FsProxy>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(message) = incoming.recv().await {
            match message {
                Inbound::Message(Incoming::Notification { method, params }) => {
                    dispatch_notification(handler.as_ref(), &method, params);
                }
                Inbound::Barrier(done) => {
                    // The receiver may have stopped waiting; that is fine.
                    let _ = done.send(());
                }
                Inbound::Message(Incoming::Request { id, method, params }) => {
                    let connection = Arc::clone(&connection);
                    let handler = Arc::clone(&handler);
                    let permissions = Arc::clone(&permissions);
                    let fs = fs.clone();
                    drop(tokio::spawn(async move {
                        let services = RequestServices {
                            handler: handler.as_ref(),
                            permissions: &permissions,
                            fs,
                        };
                        answer_request(connection.as_ref(), services, id, &method, params).await;
                    }));
                }
            }
        }
    })
}

fn dispatch_notification(handler: &dyn ClientHandler, method: &str, mut params: Value) {
    if method != CLIENT_METHOD_NAMES.session_update {
        tracing::debug!(target: LOG_TARGET, %method, "ignoring unsupported agent notification");
        return;
    }
    let Some(session_id) = params.get("sessionId").and_then(Value::as_str).map(str::to_owned) else {
        tracing::debug!(target: LOG_TARGET, "dropping session/update without a sessionId");
        return;
    };
    let update = params.get_mut("update").map(Value::take).unwrap_or(Value::Null);
    handler.session_update(&session_id, update);
}

/// What answering one agent request may use.
struct RequestServices<'a> {
    handler: &'a dyn ClientHandler,
    permissions: &'a PermissionGate,
    fs: Option<Arc<FsProxy>>,
}

type Reply = Result<Value, (i32, String)>;

async fn answer_request(
    connection: &dyn AcpConnection,
    services: RequestServices<'_>,
    id: Value,
    method: &str,
    params: Value,
) {
    let reply = match (method, services.fs) {
        (method, _) if method == CLIENT_METHOD_NAMES.session_request_permission => {
            answer_permission(services.handler, services.permissions, params).await
        }
        (method, Some(fs)) if method == CLIENT_METHOD_NAMES.fs_read_text_file => {
            answer_fs(method, params, move |request: ReadTextFileRequest| fs.read_text_file(&request)).await
        }
        (method, Some(fs)) if method == CLIENT_METHOD_NAMES.fs_write_text_file => {
            answer_fs(method, params, move |request: WriteTextFileRequest| fs.write_text_file(&request)).await
        }
        // `terminal/*`, elicitation, and `fs/*` for agents without the
        // capability are not advertised in v1.
        _ => Err((METHOD_NOT_FOUND, format!("VT Code does not support `{method}`"))),
    };
    let sent = match reply {
        Ok(result) => connection.respond(id, result),
        Err((code, message)) => connection.respond_error(id, code, &message),
    };
    if let Err(error) = sent {
        tracing::warn!(target: LOG_TARGET, %method, %error, "failed to answer agent request");
    }
}

/// Run one filesystem request off the async workers. A refused or failed
/// operation is an RPC error carrying the reason; paths come from the agent,
/// so nothing beyond the request itself is disclosed.
async fn answer_fs<Request, Response>(
    method: &str,
    params: Value,
    operation: impl FnOnce(Request) -> anyhow::Result<Response> + Send + 'static,
) -> Reply
where
    Request: DeserializeOwned + Send + 'static,
    Response: Serialize + Send + 'static,
{
    let request: Request = serde_json::from_value(params)
        .map_err(|error| (INVALID_PARAMS, format!("invalid {method} params: {error}")))?;
    let response = tokio::task::spawn_blocking(move || operation(request))
        .await
        .map_err(|error| (INTERNAL_ERROR, format!("{method} did not finish: {error}")))?
        .map_err(|error| {
            tracing::debug!(target: LOG_TARGET, %method, error = %format!("{error:#}"), "refused filesystem request");
            (INTERNAL_ERROR, format!("{error:#}"))
        })?;
    serde_json::to_value(response)
        .map_err(|error| (INTERNAL_ERROR, format!("failed to encode {method} reply: {error}")))
}

async fn answer_permission(handler: &dyn ClientHandler, permissions: &PermissionGate, params: Value) -> Reply {
    let request: RequestPermissionRequest = serde_json::from_value(params)
        .map_err(|error| (INVALID_PARAMS, format!("invalid session/request_permission params: {error}")))?;
    let turn = permissions.current();
    let verdict = tokio::select! {
        biased;
        () = turn.cancelled() => PermissionVerdict::TurnCancelled,
        verdict = handler.request_permission(&request) => verdict,
    };
    let resolved = resolve_permission(&request.options, &verdict);
    handler.permission_resolved(&request, &resolved);
    serde_json::to_value(RequestPermissionResponse::new(resolved.outcome))
        .map_err(|error| (INTERNAL_ERROR, format!("failed to encode permission outcome: {error}")))
}

#[cfg(test)]
mod tests;
