//! Generic JSON-RPC-over-stdio transport for subprocess agents.
//!
//! [`StdioTransport`] handles the low-level framing of newline-delimited JSON
//! over a child process's stdin/stdout pair. It is intentionally protocol-agnostic:
//! the external ACP client and the Codex app-server client both run over it.
//!
//! ## Message routing
//!
//! The internal reader task inspects each incoming line and dispatches it as follows:
//!
//! - **Response** (has `result` or `error` field with a numeric `id`): looked up in the
//!   pending table populated by [`StdioTransport::call`] and delivered to the waiting
//!   caller via a [`tokio::sync::oneshot`] channel.
//! - **Request / notification** (anything else): forwarded to the closure registered
//!   via [`StdioTransport::set_notification_handler`].
//!
//! Stderr lines are forwarded to `tracing::debug!` under the
//! `vtcode.stdio_transport.stderr` target.
//!
//! ## Backpressure
//!
//! The write channel is bounded (capacity 64) to prevent unbounded memory growth
//! if the subprocess is slow to consume stdin. `send` uses
//! `try_send` and returns an error if the channel is full, rather than blocking
//! or growing without bound.

use std::fmt;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use vtcode_commons::line_framing::{MAX_JSON_RPC_MESSAGE_BYTES, try_send_jsonrpc_frame};
use vtcode_commons::sanitizer::{PROVIDER_DIAGNOSTIC_MAX_BYTES, sanitize_provider_diagnostic};

/// Capacity of the bounded write channel. Limits in-flight JSON-RPC messages
/// to prevent unbounded memory growth when the subprocess is slow.
const WRITE_CHANNEL_CAPACITY: usize = 64;

/// JSON-RPC "internal error".
pub(crate) const INTERNAL_ERROR: i32 = -32603;

/// Why a call or send failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum RpcError {
    /// The peer answered with a JSON-RPC error object.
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
    /// The JSON-RPC error code when the peer returned one.
    #[must_use]
    pub(crate) fn code(&self) -> Option<i32> {
        match self {
            Self::Remote { code, .. } => Some(*code),
            Self::Timeout(_) | Self::Transport(_) => None,
        }
    }
}

type PendingRequestMap = HashMap<String, oneshot::Sender<Result<Value, RpcError>>>;
type PendingRequestStore = Arc<StdMutex<PendingRequestMap>>;

/// Callback type for incoming server→client requests and notifications.
///
/// The handler receives the raw JSON-RPC message value. It should return
/// `Ok(())` on success; errors are logged as warnings by the transport.
type NotificationHandler = Arc<dyn Fn(Value) -> anyhow::Result<()> + Send + Sync>;

/// Whether outgoing messages carry the `"jsonrpc": "2.0"` member. The Codex
/// app-server protocol leaves it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VersionMember {
    Include,
    Omit,
}

/// Generic JSON-RPC-over-stdio transport for local subprocess agents.
///
/// Wraps a child process and provides:
/// - [`call`](Self::call): send a request and await its response.
/// - [`notify`](Self::notify): send a fire-and-forget notification.
/// - [`respond_value`](Self::respond_value) / [`respond_error_value`](Self::respond_error_value): reply to
///   incoming server-initiated requests.
/// - [`set_notification_handler`](Self::set_notification_handler): register the handler
///   that receives all incoming server→client messages.
///
/// The child process is killed when this struct is dropped.
pub(crate) struct StdioTransport {
    write_tx: mpsc::Sender<String>,
    pending: PendingRequestStore,
    request_counter: AtomicI64,
    notification_handler: Arc<StdMutex<Option<NotificationHandler>>>,
    child: StdMutex<Option<Child>>,
    rpc_timeout: Duration,
    version: VersionMember,
}

impl StdioTransport {
    pub(crate) fn from_child(
        child: Child,
        stdin: ChildStdin,
        stdout: ChildStdout,
        stderr: ChildStderr,
        rpc_timeout: Duration,
        version: VersionMember,
    ) -> Self {
        let (write_tx, write_rx) = mpsc::channel(WRITE_CHANNEL_CAPACITY);
        let pending = Arc::new(StdMutex::new(HashMap::new()));
        let notification_handler = Arc::new(StdMutex::new(None));

        spawn_writer(write_rx, stdin);
        spawn_stderr_logger(stderr);
        spawn_reader(stdout, Arc::clone(&pending), Arc::clone(&notification_handler));

        Self {
            write_tx,
            pending,
            request_counter: AtomicI64::new(1),
            notification_handler,
            child: StdMutex::new(Some(child)),
            rpc_timeout,
            version,
        }
    }

    /// Construct a transport with a pre-wired channel for unit tests.
    ///
    /// No subprocess is spawned and no background tasks are started. The caller
    /// can drive the mock by reading from the paired receiver.
    #[cfg(test)]
    fn new_for_testing(write_tx: mpsc::Sender<String>, rpc_timeout: Duration) -> Self {
        Self::new_for_testing_with_version(write_tx, rpc_timeout, VersionMember::Include)
    }

    #[cfg(test)]
    fn new_for_testing_with_version(
        write_tx: mpsc::Sender<String>,
        rpc_timeout: Duration,
        version: VersionMember,
    ) -> Self {
        Self {
            write_tx,
            pending: Arc::new(StdMutex::new(HashMap::new())),
            request_counter: AtomicI64::new(1),
            notification_handler: Arc::new(StdMutex::new(None)),
            child: StdMutex::new(None),
            rpc_timeout,
            version,
        }
    }

    /// Register a handler for incoming server→client requests and notifications.
    ///
    /// Must be called once after construction. Subsequent calls overwrite the
    /// previous handler. The handler receives the raw JSON message value for
    /// every incoming message that is **not** a response to a pending [`call`](Self::call).
    pub(crate) fn set_notification_handler(&self, handler: NotificationHandler) {
        if let Ok(mut guard) = self.notification_handler.lock() {
            *guard = Some(handler);
        }
    }

    /// Send a JSON-RPC request and wait for its response.
    ///
    /// Assigns a monotonically increasing `id`, inserts it into the pending
    /// table, serialises the message, and awaits the reply up to `rpc_timeout`.
    ///
    /// # Errors
    ///
    /// Returns [`RpcError::Timeout`] if the peer does not reply in time, or
    /// [`RpcError::Transport`] if the transport is shut down.
    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.call_with_timeout(method, params, Some(self.rpc_timeout)).await
    }

    /// Send a JSON-RPC request with a per-call deadline.
    ///
    /// `None` waits until the peer replies or the transport fails: use it only
    /// for requests whose reply marks the end of open-ended work (an ACP
    /// `session/prompt` replies when the whole turn finishes). Stdout EOF and
    /// read failures still resolve the call with an error, and dropping the
    /// returned future removes the pending entry.
    ///
    /// # Errors
    ///
    /// Returns [`RpcError::Timeout`] when a deadline is set and elapses, or
    /// [`RpcError::Transport`] if the transport is shut down.
    pub(crate) async fn call_with_timeout(
        &self,
        method: &str,
        params: Value,
        deadline: Option<Duration>,
    ) -> Result<Value, RpcError> {
        let id = self.request_counter.fetch_add(1, Ordering::Relaxed);
        let id_value = Value::from(id);
        let pending_key = response_id_key(&id_value);
        let (tx, rx) = oneshot::channel();
        drop(
            self.pending
                .lock()
                .map_err(|_err| RpcError::Transport("stdio transport pending mutex poisoned".into()))?
                .insert(pending_key.clone(), tx),
        );
        let _pending_guard = PendingRequestGuard::new(Arc::clone(&self.pending), pending_key.clone());

        self.send(serde_json::json!({ "id": id, "method": method, "params": params }))?;

        let response = match deadline {
            Some(deadline) => timeout(deadline, rx)
                .await
                .map_err(|_err| RpcError::Timeout(format!("{method} timed out")))?,
            None => rx.await,
        };
        response
            .map_err(|_err| RpcError::Transport(format!("{method} response channel closed")))
            .and_then(|r| r)
    }

    /// Send a JSON-RPC notification (no response expected).
    ///
    /// # Errors
    ///
    /// Returns an error if serialisation fails or the writer task has shut down.
    pub(crate) fn notify(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.send(serde_json::json!({ "method": method, "params": params }))
    }

    pub(crate) fn respond_value(&self, id: Value, result: Value) -> Result<(), RpcError> {
        self.send(serde_json::json!({ "id": id, "result": result }))
    }

    pub(crate) fn respond_error_value(&self, id: Value, code: i32, message: impl Into<String>) -> Result<(), RpcError> {
        self.send(serde_json::json!({ "id": id, "error": { "code": code, "message": message.into() } }))
    }

    fn send(&self, mut payload: Value) -> Result<(), RpcError> {
        if self.version == VersionMember::Include {
            payload["jsonrpc"] = Value::from("2.0");
        }
        try_send_jsonrpc_frame(&self.write_tx, &payload).map_err(|error| RpcError::Transport(error.to_string()))
    }
}

struct PendingRequestGuard {
    pending: PendingRequestStore,
    key: String,
}

impl PendingRequestGuard {
    fn new(pending: PendingRequestStore, key: String) -> Self {
        Self { pending, key }
    }
}

impl Drop for PendingRequestGuard {
    fn drop(&mut self) {
        drop(self.pending.lock().unwrap_or_else(|error| error.into_inner()).remove(&self.key));
    }
}

impl fmt::Debug for StdioTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StdioTransport")
            .field("request_counter", &self.request_counter.load(Ordering::Relaxed))
            .field("rpc_timeout", &self.rpc_timeout)
            .finish_non_exhaustive()
    }
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock()
            && let Some(child) = child.as_mut()
        {
            drop(child.start_kill());
        }
    }
}

// ============================================================================
// Background tasks
// ============================================================================

fn spawn_writer(mut write_rx: mpsc::Receiver<String>, mut stdin: ChildStdin) {
    drop(tokio::spawn(async move {
        while let Some(payload) = write_rx.recv().await {
            if stdin.write_all(payload.as_bytes()).await.is_err()
                || stdin.write_all(b"\n").await.is_err()
                || stdin.flush().await.is_err()
            {
                tracing::warn!(
                    target: "vtcode.stdio_transport",
                    "stdin write failed; writer task exiting"
                );
                break;
            }
        }
    }));
}

fn spawn_stderr_logger(stderr: ChildStderr) {
    drop(tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        loop {
            match read_bounded_line(&mut reader, PROVIDER_DIAGNOSTIC_MAX_BYTES).await {
                Ok(Some(line)) => {
                    let diagnostic = sanitize_provider_diagnostic(&line.bytes);
                    tracing::debug!(
                        target: "vtcode.stdio_transport.stderr",
                        truncated = line.truncated,
                        "{diagnostic}"
                    );
                }
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(
                        target: "vtcode.stdio_transport.stderr",
                        error = %error,
                        "stderr reader failed"
                    );
                    break;
                }
            }
        }
    }));
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<Option<BoundedLine>> {
    let mut line = Vec::with_capacity(max_bytes.min(256));
    let truncated = vtcode_commons::line_framing::read_bounded_line(
        reader,
        &mut line,
        max_bytes,
        vtcode_commons::line_framing::LineEnding::ExcludeLf,
    )
    .await?;
    Ok(truncated.map(|truncated| BoundedLine { bytes: line, truncated }))
}

#[derive(Debug)]
struct BoundedLine {
    bytes: Vec<u8>,
    truncated: bool,
}

fn fail_pending_calls(pending: &PendingRequestStore, message: &str) {
    let pending_calls = pending
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .drain()
        .map(|(_, sender)| sender)
        .collect::<Vec<_>>();
    for sender in pending_calls {
        drop(sender.send(Err(RpcError::Transport(message.to_string()))));
    }
}

fn spawn_reader(
    stdout: ChildStdout,
    pending: PendingRequestStore,
    notification_handler: Arc<StdMutex<Option<NotificationHandler>>>,
) {
    drop(tokio::spawn(async move {
        let mut reader = BufReader::new(stdout);
        loop {
            let line = match read_bounded_line(&mut reader, MAX_JSON_RPC_MESSAGE_BYTES).await {
                Ok(Some(line)) => line,
                Ok(None) => {
                    fail_pending_calls(&pending, "stdio transport stdout reached EOF");
                    break;
                }
                Err(error) => {
                    tracing::warn!("stdio transport: stdout read failed: {error}");
                    fail_pending_calls(&pending, "stdio transport stdout read failed");
                    break;
                }
            };
            if line.truncated {
                tracing::warn!(
                    target: "vtcode.stdio_transport",
                    "stdout JSON-RPC frame exceeded {MAX_JSON_RPC_MESSAGE_BYTES} byte limit; discarded"
                );
                continue;
            }
            if line.bytes.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let message: Value = match serde_json::from_slice(&line.bytes) {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!("stdio transport: JSON decode failed: {e}");
                    continue;
                }
            };

            // Dispatch JSON-RPC responses to pending callers.
            // Extract tx before releasing the lock so `tx.send` runs lock-free.
            if let Some(id) = response_id(&message) {
                let result = extract_rpc_result(&message);
                let tx = pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&response_id_key(&id));
                if let Some(tx) = tx {
                    drop(tx.send(result));
                }
                continue;
            }

            // Clone the handler Arc out of the lock so the lock is released
            // before the handler runs (prevents re-entrancy / call-site latency).
            if let Some(handler) = notification_handler.lock().unwrap_or_else(|e| e.into_inner()).as_ref().cloned()
                && let Err(e) = handler(message)
            {
                tracing::warn!("stdio transport: notification handler error: {e}");
            }
        }
    }));
}

// ============================================================================
// Helpers
// ============================================================================

/// Returns the `id` if the message is a JSON-RPC *response* (has `result` or `error`).
fn response_id(message: &Value) -> Option<Value> {
    if message.get("result").is_some() || message.get("error").is_some() {
        message.get("id").cloned()
    } else {
        None
    }
}

fn response_id_key(id: &Value) -> String {
    serde_json::to_string(id).unwrap_or_else(|_| "null".to_string())
}

fn extract_rpc_result(message: &Value) -> Result<Value, RpcError> {
    if let Some(error) = message.get("error") {
        let code = error.get("code").and_then(Value::as_i64);
        let detail = error.get("message").and_then(Value::as_str).unwrap_or("unknown error");
        Err(RpcError::Remote {
            code: code.and_then(|code| i32::try_from(code).ok()).unwrap_or(INTERNAL_ERROR),
            message: detail.to_owned(),
        })
    } else {
        Ok(message.get("result").cloned().unwrap_or(Value::Null))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_id_requires_result_or_error() {
        // Pure notification: no result/error
        assert!(
            response_id(&serde_json::json!({
                "jsonrpc": "2.0",
                "method": "some/notification",
                "params": {}
            }))
            .is_none()
        );

        // Server-initiated request with id but no result
        assert!(
            response_id(&serde_json::json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "permission.request",
                "params": {}
            }))
            .is_none()
        );

        // Response has result
        assert_eq!(
            response_id(&serde_json::json!({
                "jsonrpc": "2.0",
                "id": 3,
                "result": { "ok": true }
            })),
            Some(Value::from(3))
        );

        // Error response
        assert_eq!(
            response_id(&serde_json::json!({
                "jsonrpc": "2.0",
                "id": 5,
                "error": { "code": -32601, "message": "method not found" }
            })),
            Some(Value::from(5))
        );
    }

    #[test]
    fn extract_rpc_result_propagates_error() {
        let result = extract_rpc_result(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32600, "message": "invalid request" }
        }));
        assert_eq!(result, Err(RpcError::Remote { code: -32600, message: "invalid request".into() }));
        let codeless = extract_rpc_result(&serde_json::json!({ "id": 1, "error": { "message": "x" } }));
        assert_eq!(codeless.unwrap_err().code(), Some(INTERNAL_ERROR));
    }

    #[test]
    fn extract_rpc_result_returns_result_value() {
        let result = extract_rpc_result(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "sessionId": "abc" }
        }))
        .unwrap();
        assert_eq!(result["sessionId"], "abc");
    }

    #[test]
    fn notify_serialises_payload_to_write_channel() {
        let (tx, mut rx) = mpsc::channel(WRITE_CHANNEL_CAPACITY);
        let transport = StdioTransport::new_for_testing(tx, Duration::from_secs(5));

        transport
            .notify("session/cancel", serde_json::json!({ "sessionId": "s1" }))
            .unwrap();

        let raw = rx.try_recv().expect("notification payload");
        let payload: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(payload["method"], "session/cancel");
        assert_eq!(payload["params"]["sessionId"], "s1");
        assert!(payload.get("id").is_none(), "notifications must not have id");
    }

    #[test]
    fn respond_writes_jsonrpc_result() {
        let (tx, mut rx) = mpsc::channel(WRITE_CHANNEL_CAPACITY);
        let transport = StdioTransport::new_for_testing(tx, Duration::from_secs(5));

        transport
            .respond_value(Value::from(42), serde_json::json!({ "ok": true }))
            .unwrap();

        let raw = rx.try_recv().unwrap();
        let payload: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(payload["jsonrpc"], "2.0");
        assert_eq!(payload["id"], 42);
        assert_eq!(payload["result"]["ok"], true);
    }

    #[test]
    fn respond_error_writes_jsonrpc_error() {
        let (tx, mut rx) = mpsc::channel(WRITE_CHANNEL_CAPACITY);
        let transport = StdioTransport::new_for_testing(tx, Duration::from_secs(5));

        transport
            .respond_error_value(Value::from(9), -32601, "method not found")
            .unwrap();

        let raw = rx.try_recv().unwrap();
        let payload: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(payload["id"], 9);
        assert_eq!(payload["error"]["code"], -32601);
        assert_eq!(payload["error"]["message"], "method not found");
    }

    #[test]
    fn respond_value_supports_string_ids() {
        let (tx, mut rx) = mpsc::channel(WRITE_CHANNEL_CAPACITY);
        let transport = StdioTransport::new_for_testing(tx, Duration::from_secs(5));

        transport
            .respond_value(Value::String("request-1".to_string()), serde_json::json!({ "ok": true }))
            .unwrap();

        let raw = rx.try_recv().unwrap();
        let payload: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(payload["id"], "request-1");
        assert_eq!(payload["result"]["ok"], true);
    }

    #[test]
    fn can_omit_jsonrpc_field_for_codex_mode() {
        let (tx, mut rx) = mpsc::channel(WRITE_CHANNEL_CAPACITY);
        let transport = StdioTransport::new_for_testing_with_version(tx, Duration::from_secs(5), VersionMember::Omit);

        transport.notify("initialized", serde_json::json!({})).unwrap();

        let raw = rx.try_recv().unwrap();
        let payload: Value = serde_json::from_str(&raw).unwrap();
        assert!(payload.get("jsonrpc").is_none());
        assert_eq!(payload["method"], "initialized");
    }

    #[tokio::test]
    async fn call_timeout_removes_pending_request() {
        let (tx, mut rx) = mpsc::channel(WRITE_CHANNEL_CAPACITY);
        let transport = StdioTransport::new_for_testing(tx, Duration::from_millis(1));

        let result = transport.call("slow", Value::Null).await;

        assert!(matches!(result, Err(RpcError::Timeout(_))));
        drop(rx.recv().await);
        assert!(transport.pending.lock().unwrap_or_else(|error| error.into_inner()).is_empty());
    }

    #[tokio::test]
    async fn call_without_deadline_outlives_rpc_timeout_until_pending_fails() {
        let (tx, mut rx) = mpsc::channel(WRITE_CHANNEL_CAPACITY);
        let transport = Arc::new(StdioTransport::new_for_testing(tx, Duration::from_millis(1)));
        let caller = Arc::clone(&transport);
        let call = tokio::spawn(async move { caller.call_with_timeout("session/prompt", Value::Null, None).await });

        drop(rx.recv().await);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!call.is_finished(), "an unbounded call must not use rpc_timeout");

        fail_pending_calls(&transport.pending, "stdio transport stdout reached EOF");
        let result = call.await.expect("call task");
        assert_eq!(result.unwrap_err().to_string(), "stdio transport stdout reached EOF");
    }

    #[tokio::test]
    async fn bounded_line_cap_excludes_lf_but_retains_cr() -> std::io::Result<()> {
        let mut reader = BufReader::with_capacity(1, b"abc\nxy\r\n".as_slice());
        let first = read_bounded_line(&mut reader, 3).await?.expect("first line");
        assert_eq!(first.bytes, b"abc");
        assert!(!first.truncated);
        let second = read_bounded_line(&mut reader, 3).await?.expect("second line");
        assert_eq!(second.bytes, b"xy\r");
        assert!(!second.truncated);
        Ok(())
    }

    #[tokio::test]
    async fn bounded_line_reader_drains_oversized_frames() -> std::io::Result<()> {
        let mut data = vec![b'x'; PROVIDER_DIAGNOSTIC_MAX_BYTES + 32];
        data.extend_from_slice(b"\nnext\n");
        let mut reader = BufReader::new(data.as_slice());

        let first = read_bounded_line(&mut reader, PROVIDER_DIAGNOSTIC_MAX_BYTES)
            .await?
            .expect("first line");
        assert!(first.truncated);
        assert_eq!(first.bytes.len(), PROVIDER_DIAGNOSTIC_MAX_BYTES);

        let second = read_bounded_line(&mut reader, PROVIDER_DIAGNOSTIC_MAX_BYTES)
            .await?
            .expect("second line");
        assert!(!second.truncated);
        assert_eq!(second.bytes, b"next");
        Ok(())
    }

    #[tokio::test]
    async fn fail_pending_calls_wakes_all_waiters_and_clears_map() {
        let pending = Arc::new(StdMutex::new(HashMap::new()));
        let (first_tx, first_rx) = oneshot::channel();
        let (second_tx, second_rx) = oneshot::channel();
        drop(pending.lock().unwrap().insert("1".into(), first_tx));
        drop(pending.lock().unwrap().insert("2".into(), second_tx));

        fail_pending_calls(&pending, "stdout closed");

        assert!(pending.lock().unwrap().is_empty());
        assert_eq!(first_rx.await.unwrap().unwrap_err().to_string(), "stdout closed");
        assert_eq!(second_rx.await.unwrap().unwrap_err().to_string(), "stdout closed");
    }
}
