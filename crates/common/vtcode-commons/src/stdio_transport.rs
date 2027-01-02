//! JSON-RPC over a child process's stdin and stdout, one message per line.
//!
//! [`StdioTransport`] knows nothing about the protocol on top of it. Its
//! reader task sends each incoming message one of two ways:
//!
//! - **Response** (a numeric `id` with `result` or `error`): to the
//!   [`StdioTransport::call`] that waits for it.
//! - **Request or notification** (anything else): to the handler set with
//!   [`StdioTransport::set_notification_handler`].
//!
//! Stderr lines go to `tracing::debug!` under `vtcode.stdio_transport.stderr`.
//!
//! The write queue is bounded. When the child is too slow to read its stdin,
//! a send fails instead of blocking or growing without limit.

use std::fmt;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use hashbrown::HashMap;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use crate::line_framing::{MAX_JSON_RPC_MESSAGE_BYTES, read_bounded_line, try_send_jsonrpc_frame};
use crate::sanitizer::{PROVIDER_DIAGNOSTIC_MAX_BYTES, sanitize_provider_diagnostic};
use crate::task_guard::TaskGuard;

const WRITE_CHANNEL_CAPACITY: usize = 64;

/// Why a JSON-RPC exchange with the child failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RpcError {
    /// The child answered with a JSON-RPC error object.
    #[error("{message} (JSON-RPC {code})")]
    Remote { code: i32, message: String },
    /// The call did not get a reply in time.
    #[error("{0} timed out")]
    Timeout(String),
    /// The connection failed: end of output, closed or full writer, or a
    /// message that could not be encoded.
    #[error("{0}")]
    Transport(String),
}

impl RpcError {
    /// The JSON-RPC error code when the child returned one.
    #[must_use]
    pub fn code(&self) -> Option<i32> {
        match self {
            Self::Remote { code, .. } => Some(*code),
            Self::Timeout(_) | Self::Transport(_) => None,
        }
    }
}

/// Whether outgoing messages carry `"jsonrpc": "2.0"`. The Codex app-server
/// protocol leaves it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionField {
    Sent,
    Omitted,
}

/// Calls that wait for a response, by `id`. `None` once the connection has
/// failed in either direction: no response can be expected any more.
type PendingCalls = Arc<Mutex<Option<HashMap<i64, oneshot::Sender<Result<Value, RpcError>>>>>>;

/// Receives every incoming message that is not a response. The reader logs an
/// error that it returns.
type NotificationHandler = Box<dyn Fn(Value) -> anyhow::Result<()> + Send + Sync>;

/// JSON-RPC connection to one child process. Dropping it kills the child and
/// stops the reader and writer tasks.
pub struct StdioTransport {
    write_tx: mpsc::Sender<String>,
    pending: PendingCalls,
    next_id: AtomicI64,
    notification_handler: Arc<OnceLock<NotificationHandler>>,
    child: Option<Child>,
    rpc_timeout: Duration,
    version_field: VersionField,
    _tasks: [TaskGuard; 2],
}

impl StdioTransport {
    /// Connect to a child whose three standard streams are piped.
    ///
    /// # Errors
    /// Fails when one of the streams is not piped. The child is killed.
    pub fn from_child(mut child: Child, rpc_timeout: Duration, version_field: VersionField) -> Result<Self, RpcError> {
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            drop(child.start_kill());
            return Err(RpcError::Transport("child stdin, stdout and stderr must all be piped".to_string()));
        };
        // Detached so that the last diagnostics of a killed child are still
        // logged; it ends when stderr closes.
        drop(tokio::spawn(log_stderr(stderr)));
        let mut transport = Self::new(stdin, stdout, rpc_timeout, version_field);
        transport.child = Some(child);
        Ok(transport)
    }

    /// Connect to a peer that is already running: `output` is what it reads
    /// and `input` is what it writes. Must be called inside a Tokio runtime.
    pub fn new(
        output: impl AsyncWrite + Unpin + Send + 'static,
        input: impl AsyncRead + Unpin + Send + 'static,
        rpc_timeout: Duration,
        version_field: VersionField,
    ) -> Self {
        let (write_tx, write_rx) = mpsc::channel(WRITE_CHANNEL_CAPACITY);
        let pending: PendingCalls = Arc::new(Mutex::new(Some(HashMap::new())));
        let notification_handler = Arc::new(OnceLock::new());
        let writer = tokio::spawn(write_messages(write_rx, output, Arc::clone(&pending)));
        let reader = tokio::spawn(read_messages(input, Arc::clone(&pending), Arc::clone(&notification_handler)));
        Self {
            write_tx,
            pending,
            next_id: AtomicI64::new(1),
            notification_handler,
            child: None,
            rpc_timeout,
            version_field,
            _tasks: [
                TaskGuard::with_label(writer, "stdio-transport-writer"),
                TaskGuard::with_label(reader, "stdio-transport-reader"),
            ],
        }
    }

    /// Set the handler for incoming requests and notifications. Call it once,
    /// right after construction: messages that arrive earlier are dropped, and
    /// so is a second handler.
    pub fn set_notification_handler(&self, handler: impl Fn(Value) -> anyhow::Result<()> + Send + Sync + 'static) {
        if self.notification_handler.set(Box::new(handler)).is_err() {
            tracing::warn!(target: "vtcode.stdio_transport", "notification handler is already set");
        }
    }

    /// Send a request and wait for its response, up to the default timeout.
    ///
    /// # Errors
    /// See [`RpcError`].
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.call_with_timeout(method, params, Some(self.rpc_timeout)).await
    }

    /// Send a request with its own deadline.
    ///
    /// `None` waits until the peer replies or the connection fails: use it only
    /// for a request whose reply marks the end of open-ended work (an ACP
    /// `session/prompt` replies when the whole turn finishes). Dropping the
    /// returned future forgets the call.
    ///
    /// # Errors
    /// See [`RpcError`].
    pub async fn call_with_timeout(
        &self,
        method: &str,
        params: Value,
        deadline: Option<Duration>,
    ) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        match self.pending.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            Some(calls) => drop(calls.insert(id, tx)),
            None => return Err(RpcError::Transport(format!("{method} not sent: stdio transport is closed"))),
        }
        let _forget_on_exit = PendingCall { pending: &self.pending, id };

        self.send(json!({ "id": id, "method": method, "params": params }))?;

        let reply = match deadline {
            Some(deadline) => timeout(deadline, rx)
                .await
                .map_err(|_elapsed| RpcError::Timeout(method.to_string()))?,
            None => rx.await,
        };
        reply.map_err(|_closed| RpcError::Transport(format!("{method} response channel closed")))?
    }

    /// Send a notification, which has no response.
    ///
    /// # Errors
    /// See [`RpcError::Transport`].
    pub fn notify(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.send(json!({ "method": method, "params": params }))
    }

    /// Answer an incoming request. `id` must be the request's own.
    ///
    /// # Errors
    /// See [`RpcError::Transport`].
    pub fn respond(&self, id: impl Into<Value>, result: Value) -> Result<(), RpcError> {
        self.send(json!({ "id": id.into(), "result": result }))
    }

    /// Answer an incoming request with an error.
    ///
    /// # Errors
    /// See [`RpcError::Transport`].
    pub fn respond_error(&self, id: impl Into<Value>, code: i32, message: impl Into<String>) -> Result<(), RpcError> {
        self.send(json!({ "id": id.into(), "error": { "code": code, "message": message.into() } }))
    }

    fn send(&self, mut message: Value) -> Result<(), RpcError> {
        if self.version_field == VersionField::Sent
            && let Some(fields) = message.as_object_mut()
        {
            drop(fields.insert("jsonrpc".to_string(), "2.0".into()));
        }
        try_send_jsonrpc_frame(&self.write_tx, &message).map_err(|error| RpcError::Transport(error.to_string()))
    }
}

impl fmt::Debug for StdioTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StdioTransport")
            .field("next_id", &self.next_id)
            .field("rpc_timeout", &self.rpc_timeout)
            .finish_non_exhaustive()
    }
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            drop(child.start_kill());
        }
    }
}

fn take_call(pending: &PendingCalls, id: i64) -> Option<oneshot::Sender<Result<Value, RpcError>>> {
    pending.lock().unwrap_or_else(PoisonError::into_inner).as_mut()?.remove(&id)
}

/// Fail every waiting call, and every later one.
fn close(pending: &PendingCalls, reason: &str) {
    let callers = pending.lock().unwrap_or_else(PoisonError::into_inner).take();
    for caller in callers.into_iter().flat_map(HashMap::into_values) {
        drop(caller.send(Err(RpcError::Transport(reason.to_string()))));
    }
}

/// Removes a call from the pending table however its wait ends.
struct PendingCall<'a> {
    pending: &'a PendingCalls,
    id: i64,
}

impl Drop for PendingCall<'_> {
    fn drop(&mut self) {
        drop(take_call(self.pending, self.id));
    }
}

async fn write_messages(
    mut messages: mpsc::Receiver<String>,
    mut output: impl AsyncWrite + Unpin,
    pending: PendingCalls,
) {
    while let Some(mut message) = messages.recv().await {
        message.push('\n');
        if output.write_all(message.as_bytes()).await.is_err() || output.flush().await.is_err() {
            tracing::warn!(target: "vtcode.stdio_transport", "stdin write failed; writer task exiting");
            close(&pending, "stdio transport stdin write failed");
            break;
        }
    }
}

async fn log_stderr(stderr: impl AsyncRead + Unpin) {
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    loop {
        match read_bounded_line(&mut reader, &mut line, PROVIDER_DIAGNOSTIC_MAX_BYTES).await {
            Ok(Some(truncated)) => {
                let diagnostic = sanitize_provider_diagnostic(&line);
                tracing::debug!(target: "vtcode.stdio_transport.stderr", truncated, "{diagnostic}");
            }
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(target: "vtcode.stdio_transport.stderr", %error, "stderr reader failed");
                break;
            }
        }
    }
}

async fn read_messages(
    input: impl AsyncRead + Unpin,
    pending: PendingCalls,
    notification_handler: Arc<OnceLock<NotificationHandler>>,
) {
    let mut reader = BufReader::new(input);
    let mut line = Vec::new();
    let close_reason = loop {
        match read_bounded_line(&mut reader, &mut line, MAX_JSON_RPC_MESSAGE_BYTES).await {
            Ok(Some(false)) => {}
            Ok(Some(true)) => {
                tracing::warn!(
                    target: "vtcode.stdio_transport",
                    "stdout JSON-RPC frame exceeded {MAX_JSON_RPC_MESSAGE_BYTES} byte limit; discarded"
                );
                continue;
            }
            Ok(None) => break "stdio transport stdout reached EOF",
            Err(error) => {
                tracing::warn!(target: "vtcode.stdio_transport", %error, "stdout read failed");
                break "stdio transport stdout read failed";
            }
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let message: Value = match serde_json::from_slice(&line) {
            Ok(message) => message,
            Err(error) => {
                tracing::warn!(target: "vtcode.stdio_transport", %error, "JSON decode failed");
                continue;
            }
        };

        if let Some(id) = response_id(&message) {
            if let Some(caller) = take_call(&pending, id) {
                drop(caller.send(rpc_result(message)));
            }
        } else if let Some(handler) = notification_handler.get()
            && let Err(error) = handler(message)
        {
            tracing::warn!(target: "vtcode.stdio_transport", %error, "notification handler failed");
        }
    };

    close(&pending, close_reason);
}

/// The `id` of a response to one of our calls, which all have numeric ids.
fn response_id(message: &Value) -> Option<i64> {
    (message.get("result").is_some() || message.get("error").is_some())
        .then(|| message.get("id")?.as_i64())
        .flatten()
}

/// The outcome that a JSON-RPC response carries.
///
/// # Errors
/// [`RpcError::Remote`] when the response has an `error` object.
pub fn rpc_result(mut message: Value) -> Result<Value, RpcError> {
    let Some(error) = message.get("error") else {
        return Ok(message.get_mut("result").map_or(Value::Null, Value::take));
    };
    let code = error.get("code").and_then(Value::as_i64).unwrap_or_default();
    Err(RpcError::Remote {
        code: i32::try_from(code).unwrap_or(if code < 0 { i32::MIN } else { i32::MAX }),
        message: error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown error")
            .to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, DuplexStream, Lines};

    /// The child's side of a connection.
    struct Peer {
        input: Lines<BufReader<DuplexStream>>,
        output: DuplexStream,
    }

    impl Peer {
        async fn received(&mut self) -> Value {
            let line = self.input.next_line().await.unwrap().expect("a message");
            serde_json::from_str(&line).unwrap()
        }

        async fn send(&mut self, line: &str) {
            self.output.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        }
    }

    fn connect(rpc_timeout: Duration, version_field: VersionField) -> (StdioTransport, Peer) {
        let (output, peer_input) = tokio::io::duplex(4096);
        let (peer_output, input) = tokio::io::duplex(4096);
        let peer = Peer {
            input: BufReader::new(peer_input).lines(),
            output: peer_output,
        };
        (StdioTransport::new(output, input, rpc_timeout, version_field), peer)
    }

    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn only_a_numeric_id_with_result_or_error_is_a_response() {
        for (message, expected) in [
            (json!({ "method": "some/notification", "params": {} }), None),
            (json!({ "id": 7, "method": "permission.request", "params": {} }), None),
            (json!({ "id": 3, "result": { "ok": true } }), Some(3)),
            (json!({ "id": 3, "result": null }), Some(3)),
            (json!({ "id": 5, "error": { "code": -32600, "message": "bad" } }), Some(5)),
            (json!({ "id": "3", "result": {} }), None),
        ] {
            assert_eq!(response_id(&message), expected, "{message}");
        }
    }

    #[test]
    fn remote_error_codes_outside_i32_saturate() {
        for (code, expected) in [
            (json!(-32000), -32000),
            (json!(i64::MAX), i32::MAX),
            (json!(i64::MIN), i32::MIN),
        ] {
            let error = rpc_result(json!({ "error": { "code": code, "message": "denied" } })).unwrap_err();
            assert_eq!(error, RpcError::Remote { code: expected, message: "denied".into() });
        }
        let bare = rpc_result(json!({ "error": {} })).unwrap_err();
        assert_eq!(bare.to_string(), "unknown error (JSON-RPC 0)");
    }

    #[tokio::test]
    async fn calls_match_replies_that_arrive_out_of_order() {
        let (transport, mut peer) = connect(LONG, VersionField::Sent);
        let replies = async {
            let first = peer.received().await;
            let second = peer.received().await;
            assert_eq!(first, json!({ "jsonrpc": "2.0", "id": 1, "method": "a", "params": { "x": 1 } }));
            assert_eq!(second["id"], 2);
            peer.send("not json").await;
            peer.send("").await;
            peer.send(r#"{"id":2,"error":{"code":-32000,"message":"no"}}"#).await;
            peer.send(r#"{"id":1,"result":"yes"}"#).await;
        };
        let (a, b, ()) =
            tokio::join!(transport.call("a", json!({ "x": 1 })), transport.call("b", Value::Null), replies);
        assert_eq!(a, Ok(json!("yes")));
        assert_eq!(b.unwrap_err().code(), Some(-32000));
    }

    #[tokio::test]
    async fn incoming_requests_reach_the_handler_and_keep_their_id() {
        let (transport, mut peer) = connect(LONG, VersionField::Sent);
        let (seen_tx, mut seen) = mpsc::unbounded_channel();
        transport.set_notification_handler(move |message| Ok(seen_tx.send(message)?));

        peer.send(r#"{"id":"request-1","method":"ask"}"#).await;
        let request = seen.recv().await.unwrap();
        transport.respond(request["id"].clone(), json!({ "ok": true })).unwrap();
        transport.respond_error(9, -32601, "method not found").unwrap();

        assert_eq!(peer.received().await, json!({ "jsonrpc": "2.0", "id": "request-1", "result": { "ok": true } }));
        assert_eq!(
            peer.received().await,
            json!({ "jsonrpc": "2.0", "id": 9, "error": { "code": -32601, "message": "method not found" } })
        );
    }

    #[tokio::test]
    async fn version_field_can_be_omitted() {
        let (transport, mut peer) = connect(LONG, VersionField::Omitted);
        transport.notify("initialized", json!({})).unwrap();
        assert_eq!(peer.received().await, json!({ "method": "initialized", "params": {} }));
    }

    #[tokio::test]
    async fn timed_out_call_is_forgotten() {
        let (transport, _peer) = connect(Duration::from_millis(5), VersionField::Sent);
        let error = transport.call("slow", Value::Null).await.unwrap_err();
        assert_eq!(error.to_string(), "slow timed out");
        assert!(transport.pending.lock().unwrap().as_ref().unwrap().is_empty());
    }

    #[tokio::test]
    async fn end_of_output_fails_every_waiting_call_even_without_a_deadline() {
        let (transport, mut peer) = connect(Duration::from_millis(1), VersionField::Sent);
        let hang_up = async {
            for method in ["session/prompt", "session/load"] {
                assert_eq!(peer.received().await["method"], method);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            drop(peer);
        };
        let (first, second, ()) = tokio::join!(
            transport.call_with_timeout("session/prompt", Value::Null, None),
            transport.call_with_timeout("session/load", Value::Null, None),
            hang_up
        );
        let eof = RpcError::Transport("stdio transport stdout reached EOF".into());
        assert_eq!((first, second), (Err(eof.clone()), Err(eof)));

        // A later call cannot be answered, so it must not wait.
        let late = transport.call_with_timeout("session/prompt", Value::Null, None).await;
        assert!(matches!(late, Err(RpcError::Transport(message)) if message.contains("closed")));
    }

    #[tokio::test]
    async fn failed_write_fails_a_waiting_call_while_the_output_stays_open() {
        let (transport, peer) = connect(LONG, VersionField::Sent);
        let Peer { input, output: _still_open } = peer;
        drop(input);
        let call = transport.call_with_timeout("session/prompt", Value::Null, None);
        let error = timeout(LONG, call).await.expect("the call must not wait forever").unwrap_err();
        assert_eq!(error, RpcError::Transport("stdio transport stdin write failed".into()));
    }

    #[tokio::test]
    async fn dropping_the_transport_closes_both_streams_of_a_running_peer() {
        let (transport, Peer { mut input, mut output }) = connect(LONG, VersionField::Sent);
        drop(transport);
        assert_eq!(timeout(LONG, input.next_line()).await.expect("writer must stop").unwrap(), None);
        let reader_stopped = async { while output.write_all(b"\n").await.is_ok() {} };
        timeout(LONG, reader_stopped).await.expect("reader must stop");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn child_without_piped_streams_is_killed() {
        let (mut alive, stdout) = tokio::net::UnixStream::pair().unwrap();
        let child = tokio::process::Command::new("sleep")
            .arg("60")
            .stdin(std::process::Stdio::piped())
            .stdout(std::os::fd::OwnedFd::from(stdout.into_std().unwrap()))
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let error = StdioTransport::from_child(child, LONG, VersionField::Sent).unwrap_err();
        assert!(error.to_string().contains("must all be piped"), "{error}");
        // The stream closes only when the child that holds its other end exits.
        let mut byte = [0];
        let read = timeout(LONG, tokio::io::AsyncReadExt::read(&mut alive, &mut byte));
        assert_eq!(read.await.expect("child must exit").unwrap(), 0);
    }

    #[tokio::test]
    async fn full_write_queue_is_an_error() {
        let (transport, _peer) = connect(LONG, VersionField::Sent);
        // The writer task cannot run before this test yields.
        for _ in 0..WRITE_CHANNEL_CAPACITY {
            transport.notify("ping", Value::Null).unwrap();
        }
        let error = transport.notify("ping", Value::Null).unwrap_err();
        assert!(error.to_string().contains("write channel full"), "{error}");
    }
}
