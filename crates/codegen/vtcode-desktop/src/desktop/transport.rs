use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, BufReader, BufWriter};
use tokio::process::{Child, Command};
use tokio::sync::{Notify, mpsc};
use tokio::time::timeout;
use vtcode_desktop_protocol as protocol;
use vtcode_desktop_protocol::{InteractionRequest, RequestId, ThreadEventNotification};

use super::strings::{bundle, keys};
use super::task_requests::TaskRequest;

const CLIENT_QUEUE_CAPACITY: usize = 128;
const MAX_PENDING_REQUESTS: usize = 128;
const STDERR_TAIL_BYTES: usize = 16 * 1024;
pub(super) const UI_EVENT_CAPACITY: usize = 256;
const BACKEND_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(8);
const BACKEND_SUBCOMMAND: &str = "desktop-server";
const BACKEND_WORKSPACE_ARG: &str = "--workspace";
const BACKEND_BINARY_NAME: &str = "vtcode";
const DEV_RELEASE_BINARY: &str = "target/release/vtcode";
const DEV_DEBUG_BINARY: &str = "target/debug/vtcode";

#[derive(Debug)]
pub(crate) enum BackendCommand {
    Request { method: String, params: Value },
    Stop,
}

#[derive(Debug)]
#[allow(
    dead_code,
    reason = "transport constructs retained McpApp/ComputerPreview variants that dispatch intentionally ignores"
)]
pub(crate) enum BackendEvent {
    /// Text that extends a message already on screen.
    TextDelta(protocol::ItemTextDelta),
    /// The agent wants to use the page in the browser tab.
    Browser(protocol::browser::BrowserRequest),
    /// The answer to a request about one running task or agent.
    TaskResponse {
        request: TaskRequest,
        result: Option<Value>,
        error: Option<String>,
    },
    /// The answer to a review capture, one file of it, or its branch list.
    WorkspaceReviewResponse {
        request_id: String,
        result: Option<Value>,
        error: Option<String>,
    },
    Response {
        method: String,
        result: Option<Value>,
        error: Option<String>,
    },
    SessionHistoryResponse {
        request_id: String,
        result: Option<Value>,
        error: Option<String>,
    },
    SessionOutputResponse {
        request_id: String,
        result: Option<Value>,
        error: Option<String>,
    },
    McpAppResponse {
        request_id: String,
        result: Option<Value>,
        error: Option<String>,
    },
    ComputerPreviewResponse {
        request_id: String,
        result: Option<Value>,
        error: Option<String>,
    },
    InteractionResponded {
        identity: InteractionResponseIdentity,
        error: Option<String>,
    },
    TurnBlockedByStartupInteraction {
        session_id: String,
    },
    ThreadEvent(ThreadEventNotification),
    PrimaryAgentChanged(protocol::PrimaryAgentChanged),
    ContextUsage(protocol::ContextUsageChanged),
    Interaction(InteractionRequest),
    TurnStatus(Value),
    TurnQueueStatus(Value),
    TurnSteerResult(Value),
    UiProgress(Value),
    Subagents(protocol::SubagentsChanged),
    UpdateInstallProgress(protocol::UpdateInstallState),
    /// The service discovered models since the last `config/models` answer.
    ModelsChanged,
    Exited {
        status: Option<i32>,
        authentication_required: bool,
    },
    LaunchFailed(String),
}

#[derive(Debug)]
pub(crate) struct InteractionResponseIdentity {
    pub session_id: String,
    pub turn_id: String,
    pub interaction_id: String,
    pub cancelled: bool,
}

#[derive(Debug)]
struct PendingRequest {
    method: String,
    task: Option<TaskRequest>,
    workspace_review_request_id: Option<String>,
    interaction: Option<InteractionResponseIdentity>,
    session_history_request_id: Option<String>,
    session_output_request_id: Option<String>,
    mcp_app_request_id: Option<String>,
    computer_preview_request_id: Option<String>,
    turn_session_id: Option<String>,
}

impl PendingRequest {
    fn new(method: String, params: &Value) -> Self {
        let interaction = (method == protocol::method::INTERACTION_RESPOND)
            .then(|| {
                Some(InteractionResponseIdentity {
                    session_id: params.get(keys::SESSION_ID)?.as_str()?.to_owned(),
                    turn_id: params.get(keys::TURN_ID)?.as_str()?.to_owned(),
                    interaction_id: params.get(keys::INTERACTION_ID)?.as_str()?.to_owned(),
                    cancelled: params.get(keys::CANCELLED)?.as_bool()?,
                })
            })
            .flatten();
        let session_history_request_id = (method == protocol::method::SESSION_HISTORY)
            .then(|| params.get(keys::REQUEST_ID).and_then(Value::as_str).map(str::to_owned))
            .flatten();
        let session_output_request_id = (method == protocol::method::SESSION_OUTPUT_READ)
            .then(|| params.get(keys::REQUEST_ID).and_then(Value::as_str).map(str::to_owned))
            .flatten();
        let mcp_app_request_id = (method == protocol::method::MCP_APP_READ)
            .then(|| params.get(keys::REQUEST_ID).and_then(Value::as_str).map(str::to_owned))
            .flatten();
        let computer_preview_request_id = (method == protocol::method::COMPUTER_PREVIEW_READ)
            .then(|| params.get(keys::REQUEST_ID).and_then(Value::as_str).map(str::to_owned))
            .flatten();
        let turn_session_id = (method == protocol::method::TURN_SUBMIT)
            .then(|| params.get(keys::SESSION_ID).and_then(Value::as_str).map(str::to_owned))
            .flatten();
        Self {
            task: TaskRequest::from_params(&method, params),
            workspace_review_request_id: matches!(
                method.as_str(),
                protocol::method::WORKSPACE_REVIEW | protocol::method::WORKSPACE_REVIEW_REFS
            )
            .then(|| params.get(keys::REQUEST_ID).and_then(Value::as_str).map(str::to_owned))
            .flatten(),
            method,
            interaction,
            session_history_request_id,
            session_output_request_id,
            mcp_app_request_id,
            computer_preview_request_id,
            turn_session_id,
        }
    }

    fn finish(self, result: Option<Value>, error: Option<String>) -> BackendEvent {
        if let Some(request) = self.task {
            return BackendEvent::TaskResponse { request, result, error };
        }
        if let Some(request_id) = self.workspace_review_request_id {
            return BackendEvent::WorkspaceReviewResponse { request_id, result, error };
        }
        if let Some(request_id) = self.session_history_request_id {
            return BackendEvent::SessionHistoryResponse { request_id, result, error };
        }
        if let Some(request_id) = self.session_output_request_id {
            return BackendEvent::SessionOutputResponse { request_id, result, error };
        }
        if let Some(request_id) = self.mcp_app_request_id {
            return BackendEvent::McpAppResponse { request_id, result, error };
        }
        if let Some(request_id) = self.computer_preview_request_id {
            return BackendEvent::ComputerPreviewResponse { request_id, result, error };
        }
        match self.interaction {
            Some(identity) => BackendEvent::InteractionResponded { identity, error },
            None => BackendEvent::Response { method: self.method, result, error },
        }
    }
}

#[derive(Clone)]
pub(crate) struct BackendHandle {
    pub commands: mpsc::Sender<BackendCommand>,
}

#[derive(Clone)]
pub(crate) struct BackendEventSender {
    sender: SyncSender<BackendEvent>,
    wake: Arc<Notify>,
}

impl BackendEventSender {
    pub(crate) fn channel(capacity: usize) -> (Self, Receiver<BackendEvent>) {
        let (sender, receiver) = sync_channel(capacity);
        (Self { sender, wake: Arc::default() }, receiver)
    }

    pub(crate) fn send(&self, event: BackendEvent) -> Result<(), Box<std::sync::mpsc::SendError<BackendEvent>>> {
        self.sender.send(event).map_err(Box::new)?;
        self.wake.notify_one();
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn try_send(&self, event: BackendEvent) -> Result<(), Box<std::sync::mpsc::TrySendError<BackendEvent>>> {
        self.sender.try_send(event).map_err(Box::new)?;
        self.wake.notify_one();
        Ok(())
    }

    pub(crate) async fn notified(&self) {
        self.wake.notified().await;
    }

    pub(crate) fn wake(&self) {
        self.wake.notify_one();
    }
}

/// Borrowed JSON-RPC request envelope: serializing it never clones `params`.
#[derive(serde::Serialize)]
struct OutboundRequest<'a> {
    #[serde(rename = "jsonrpc")]
    jsonrpc: &'a str,
    #[serde(rename = "id")]
    id: &'a RequestId,
    #[serde(rename = "method")]
    method: &'a str,
    #[serde(rename = "params")]
    params: &'a Value,
}

/// Byte-counting writer that aborts serialization as soon as the frame bound
/// is exceeded, so oversized payloads never pay a full serialize + allocation.
struct CountingWriter {
    count: usize,
    limit: usize,
}

impl std::io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.count = self.count.saturating_add(buf.len());
        if self.count > self.limit {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Include JSON escaping and the largest issued request ID in the wire-size check.
pub(super) fn request_fits_frame(method: &str, params: &Value) -> bool {
    let max_id = RequestId::Number(i64::MAX);
    let request = OutboundRequest {
        jsonrpc: keys::JSONRPC_VERSION,
        id: &max_id,
        method,
        params,
    };
    let mut writer = CountingWriter { count: 0, limit: protocol::MAX_FRAME_BYTES };
    serde_json::to_writer(&mut writer, &request).is_ok()
}

pub(crate) fn launch_backend(workspace: PathBuf, ui_events: BackendEventSender) -> Result<BackendHandle, String> {
    let (commands, command_rx) = mpsc::channel(CLIENT_QUEUE_CAPACITY);

    let _transport_thread = std::thread::Builder::new()
        .name("vtcode-desktop-transport".to_string())
        .spawn(move || {
            let executable = match resolve_backend_executable() {
                Ok(executable) => executable,
                Err(error) => {
                    let _ = send_ui_event(&ui_events, BackendEvent::LaunchFailed(error));
                    return;
                }
            };
            // The transport pumps one framed stdio conversation plus a stderr
            // drain: purely sequential I/O with no blocking or CPU work, so a
            // single-threaded runtime on this dedicated thread is sufficient
            // and avoids parking worker threads.
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(runtime) => runtime,
                Err(_) => {
                    let _ = send_ui_event(
                        &ui_events,
                        BackendEvent::LaunchFailed(rust_i18n::t!("app.service.runtime_init").to_string()),
                    );
                    return;
                }
            };
            runtime.block_on(run_client(executable, workspace, command_rx, ui_events));
        })
        .map_err(|_error| rust_i18n::t!("app.service.transport_thread").to_string())?;

    Ok(BackendHandle { commands })
}

async fn run_client(
    executable: PathBuf,
    workspace: PathBuf,
    mut commands: mpsc::Receiver<BackendCommand>,
    ui_events: BackendEventSender,
) {
    let mut child = match spawn_backend(&executable, &workspace).await {
        Ok(child) => child,
        Err(error) => {
            let _ = send_ui_event(&ui_events, BackendEvent::LaunchFailed(error));
            return;
        }
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = send_ui_event(
            &ui_events,
            BackendEvent::LaunchFailed(rust_i18n::t!("app.service.no_proto_out").to_string()),
        );
        return;
    };
    let Some(stdin) = child.stdin.take() else {
        let _ =
            send_ui_event(&ui_events, BackendEvent::LaunchFailed(rust_i18n::t!("app.service.no_proto_in").to_string()));
        return;
    };
    let stderr_capture = child.stderr.take().map(|mut stderr| {
        tokio::spawn(async move {
            let mut buffer = [0_u8; 2048];
            let mut tail = Vec::with_capacity(STDERR_TAIL_BYTES);
            loop {
                match stderr.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        let Some(chunk) = buffer.get(..read) else {
                            break;
                        };
                        tail.extend_from_slice(chunk);
                        let overflow = tail.len().saturating_sub(STDERR_TAIL_BYTES);
                        if overflow > 0 {
                            for _discarded_byte in tail.drain(..overflow) {}
                        }
                    }
                }
            }
            missing_credentials_diagnostic(&tail)
        })
    });

    let mut reader = protocol::FrameReader::new(BufReader::new(stdout));
    let mut writer = BufWriter::new(stdin);
    let mut next_request_id = 1_i64;
    let mut pending = HashMap::<RequestId, PendingRequest>::new();
    let mut stopping = false;

    loop {
        tokio::select! {
            command = commands.recv(), if !stopping => {
                match command {
                    Some(BackendCommand::Request { method, params }) => {
                        let request_context = PendingRequest::new(method.clone(), &params);
                        if pending.len() >= MAX_PENDING_REQUESTS {
                            if !send_ui_event(
                                &ui_events,
                                request_context.finish(None, Some(rust_i18n::t!("app.service.backlog_full").to_string())),
                            ) {
                                break;
                            }
                            continue;
                        }
                        let id = RequestId::Number(next_request_id);
                        let Some(next_id) = next_request_id.checked_add(1) else {
                            let _ = send_ui_event(&ui_events, BackendEvent::LaunchFailed(
                                rust_i18n::t!("app.service.id_exhausted").to_string(),
                            ));
                            break;
                        };
                        next_request_id = next_id;
                        let _replaced = pending.insert(id.clone(), request_context);
                        let request = OutboundRequest {
                            jsonrpc: keys::JSONRPC_VERSION,
                            id: &id,
                            method: &method,
                            params: &params,
                        };
                        if protocol::write_frame(&mut writer, &request).await.is_err() {
                            let _ = send_ui_event(&ui_events, BackendEvent::LaunchFailed(
                                rust_i18n::t!("app.service.not_accepting").to_string(),
                            ));
                            break;
                        }
                    }
                    Some(BackendCommand::Stop) | None => {
                        stopping = true;
                        let shutdown_id = RequestId::Number(next_request_id);
                        let empty_params = Value::Object(serde_json::Map::new());
                        let shutdown = OutboundRequest {
                            jsonrpc: keys::JSONRPC_VERSION,
                            id: &shutdown_id,
                            method: protocol::method::SHUTDOWN,
                            params: &empty_params,
                        };
                        let _shutdown_send_result = protocol::write_frame(&mut writer, &shutdown).await;
                    }
                }
            }
            frame = reader.read() => {
                match frame {
                    Ok(Some(frame)) => {
                        match decode_frame(&frame, &mut pending) {
                            Ok(Some(event)) => {
                                if !send_ui_event(&ui_events, event) {
                                    break;
                                }
                            }
                            Ok(None) => {}
                            Err(_) => {
                                let _ = send_ui_event(&ui_events, BackendEvent::LaunchFailed(
                                    rust_i18n::t!("app.service.malformed").to_string(),
                                ));
                                break;
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(_) => {
                        let _ = send_ui_event(&ui_events, BackendEvent::LaunchFailed(
                            rust_i18n::t!("app.service.bad_frame").to_string(),
                        ));
                        break;
                    }
                }
            }
        }

        if stopping {
            let status = timeout(BACKEND_SHUTDOWN_TIMEOUT, child.wait()).await;
            if !matches!(status, Ok(Ok(_))) {
                let _kill_result = child.start_kill();
            }
            break;
        }
    }

    let status = match timeout(Duration::from_millis(250), child.wait()).await {
        Ok(Ok(status)) => status.code(),
        _ => {
            let _kill_result = child.start_kill();
            let _wait_for_exit = timeout(Duration::from_secs(2), child.wait()).await;
            None
        }
    };
    let authentication_required = match stderr_capture {
        Some(capture) => timeout(Duration::from_secs(1), capture)
            .await
            .unwrap_or(Ok(false))
            .unwrap_or(false),
        None => false,
    };
    let _ = send_ui_event(&ui_events, BackendEvent::Exited { status, authentication_required });
}

async fn spawn_backend(executable: &Path, workspace: &Path) -> Result<Child, String> {
    Command::new(executable)
        .arg(BACKEND_SUBCOMMAND)
        .arg(BACKEND_WORKSPACE_ARG)
        .arg(workspace)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_error| rust_i18n::t!("app.service.cannot_start").to_string())
}

fn resolve_backend_executable() -> Result<PathBuf, String> {
    let current = std::env::current_exe().map_err(|_error| rust_i18n::t!("app.service.no_binary").to_string())?;
    let current_dir = current
        .parent()
        .ok_or_else(|| rust_i18n::t!("app.service.no_parent").to_string())?;
    let (candidates, missing_message) = match packaged_backend_candidates(current_dir) {
        Some(candidates) => (candidates, rust_i18n::t!("app.service.missing_helper").to_string()),
        None => (
            backend_development_candidates(current_dir, &manifest_workspace_root()),
            rust_i18n::t!("app.service.missing_dev_backend").to_string(),
        ),
    };

    candidates
        .into_iter()
        .map(|candidate| vtcode_commons::paths::canonicalize(&candidate).unwrap_or(candidate))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| missing_message.to_string())
}

fn packaged_backend_candidates(current_dir: &Path) -> Option<Vec<PathBuf>> {
    if current_dir.file_name() != Some(std::ffi::OsStr::new(bundle::MACOS_DIR)) {
        return None;
    }
    let contents_dir = current_dir.parent()?;
    if contents_dir.file_name() != Some(std::ffi::OsStr::new(bundle::CONTENTS_DIR))
        || contents_dir.parent()?.extension() != Some(std::ffi::OsStr::new(bundle::APP_EXTENSION))
    {
        return None;
    }
    Some(vec![contents_dir.join(bundle::HELPERS_VTCODE)])
}

fn backend_development_candidates(current_dir: &Path, workspace_root: &Path) -> Vec<PathBuf> {
    let mut candidates = vec![current_dir.join(BACKEND_BINARY_NAME)];
    for candidate in [
        workspace_root.join(DEV_RELEASE_BINARY),
        workspace_root.join(DEV_DEBUG_BINARY),
    ] {
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    candidates
}

fn manifest_workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..").join(".")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProtocolDecodeError;

fn decode_frame(
    frame: &[u8],
    pending: &mut HashMap<RequestId, PendingRequest>,
) -> Result<Option<BackendEvent>, ProtocolDecodeError> {
    let mut deserializer = serde_json::Deserializer::from_slice(frame);
    let decoded = serde::Deserializer::deserialize_map(&mut deserializer, FrameVisitor { pending })
        .map_err(|_error: serde_json::Error| ProtocolDecodeError)?;
    if deserializer.end().is_err() {
        return Err(ProtocolDecodeError);
    }
    decoded
}

/// One-pass frame decoder: notification `params` deserialize straight into
/// their typed payloads instead of materializing a `Value` DOM first (thread
/// events ride every streaming tick). Responses keep the DOM path — their
/// `result` stays a `Value` by contract — and a `params` that precedes
/// `method` (never produced by our writers) falls back to DOM conversion.
struct FrameVisitor<'a> {
    pending: &'a mut HashMap<RequestId, PendingRequest>,
}

fn event_from_params_value(method: &str, params: Value) -> Result<Option<BackendEvent>, ProtocolDecodeError> {
    match method {
        protocol::method::THREAD_EVENT => serde_json::from_value::<ThreadEventNotification>(params)
            .map(BackendEvent::ThreadEvent)
            .map(Some)
            .map_err(|_error| ProtocolDecodeError),
        protocol::method::INTERACTION_REQUESTED => serde_json::from_value::<InteractionRequest>(params)
            .map(BackendEvent::Interaction)
            .map(Some)
            .map_err(|_error| ProtocolDecodeError),
        protocol::method::PRIMARY_AGENT_CHANGED => serde_json::from_value::<protocol::PrimaryAgentChanged>(params)
            .map(BackendEvent::PrimaryAgentChanged)
            .map(Some)
            .map_err(|_error| ProtocolDecodeError),
        protocol::method::CONTEXT_USAGE_CHANGED => serde_json::from_value::<protocol::ContextUsageChanged>(params)
            .map(BackendEvent::ContextUsage)
            .map(Some)
            .map_err(|_error| ProtocolDecodeError),
        protocol::method::ITEM_TEXT_DELTA => serde_json::from_value::<protocol::ItemTextDelta>(params)
            .map(BackendEvent::TextDelta)
            .map(Some)
            .map_err(|_error| ProtocolDecodeError),
        protocol::method::BROWSER_REQUEST => serde_json::from_value::<protocol::browser::BrowserRequest>(params)
            .map(BackendEvent::Browser)
            .map(Some)
            .map_err(|_error| ProtocolDecodeError),
        protocol::method::TURN_STATUS => Ok(Some(BackendEvent::TurnStatus(params))),
        protocol::method::TURN_QUEUE_STATUS => Ok(Some(BackendEvent::TurnQueueStatus(params))),
        protocol::method::TURN_STEER_RESULT => Ok(Some(BackendEvent::TurnSteerResult(params))),
        protocol::method::UI_PROGRESS => Ok(Some(BackendEvent::UiProgress(params))),
        protocol::method::SUBAGENTS_CHANGED => serde_json::from_value::<protocol::SubagentsChanged>(params)
            .map(BackendEvent::Subagents)
            .map(Some)
            .map_err(|_error| ProtocolDecodeError),
        protocol::method::UPDATE_INSTALL_PROGRESS => serde_json::from_value::<protocol::UpdateInstallState>(params)
            .map(BackendEvent::UpdateInstallProgress)
            .map(Some)
            .map_err(|_error| ProtocolDecodeError),
        protocol::method::CONFIG_MODELS_CHANGED => Ok(Some(BackendEvent::ModelsChanged)),
        _ => Ok(None),
    }
}

impl<'de> serde::de::Visitor<'de> for FrameVisitor<'_> {
    type Value = Result<Option<BackendEvent>, ProtocolDecodeError>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON-RPC frame object")
    }

    fn visit_map<A>(self, mut access: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::MapAccess<'de>,
    {
        use serde::de::IgnoredAny;
        let mut jsonrpc: Option<String> = None;
        let mut method: Option<String> = None;
        let mut event: Option<BackendEvent> = None;
        let mut buffered_params: Option<Value> = None;
        let mut id_value: Option<Value> = None;
        let mut result_value: Option<Value> = None;
        let mut error_value: Option<Value> = None;
        while let Some(key) = access.next_key::<&str>()? {
            match key {
                keys::JSONRPC => {
                    let value: Value = access.next_value()?;
                    jsonrpc = value.as_str().map(str::to_owned);
                }
                keys::METHOD => {
                    // Non-string methods keep the old response-path fallthrough.
                    let value: Value = access.next_value()?;
                    method = value.as_str().map(str::to_owned);
                }
                keys::PARAMS => match method.as_deref() {
                    // Our writers emit `method` before `params`, so the typed
                    // payload parses in the same pass with no DOM.
                    Some(protocol::method::THREAD_EVENT) => {
                        event = Some(BackendEvent::ThreadEvent(access.next_value()?));
                    }
                    Some(protocol::method::ITEM_TEXT_DELTA) => {
                        event = Some(BackendEvent::TextDelta(access.next_value()?));
                    }
                    Some(protocol::method::INTERACTION_REQUESTED) => {
                        event = Some(BackendEvent::Interaction(access.next_value()?));
                    }
                    Some(protocol::method::BROWSER_REQUEST) => {
                        event = Some(BackendEvent::Browser(access.next_value()?));
                    }
                    Some(protocol::method::PRIMARY_AGENT_CHANGED) => {
                        event = Some(BackendEvent::PrimaryAgentChanged(access.next_value()?));
                    }
                    Some(protocol::method::CONTEXT_USAGE_CHANGED) => {
                        event = Some(BackendEvent::ContextUsage(access.next_value()?));
                    }
                    Some(protocol::method::SUBAGENTS_CHANGED) => {
                        event = Some(BackendEvent::Subagents(access.next_value()?));
                    }
                    Some(protocol::method::UPDATE_INSTALL_PROGRESS) => {
                        event = Some(BackendEvent::UpdateInstallProgress(access.next_value()?));
                    }
                    Some(protocol::method::CONFIG_MODELS_CHANGED) => {
                        let _ignored: IgnoredAny = access.next_value()?;
                        event = Some(BackendEvent::ModelsChanged);
                    }
                    Some(protocol::method::TURN_STATUS) => {
                        event = Some(BackendEvent::TurnStatus(access.next_value()?));
                    }
                    Some(protocol::method::TURN_QUEUE_STATUS) => {
                        event = Some(BackendEvent::TurnQueueStatus(access.next_value()?));
                    }
                    Some(protocol::method::TURN_STEER_RESULT) => {
                        event = Some(BackendEvent::TurnSteerResult(access.next_value()?));
                    }
                    Some(protocol::method::UI_PROGRESS) => {
                        event = Some(BackendEvent::UiProgress(access.next_value()?));
                    }
                    Some(_) => {
                        let _ignored: IgnoredAny = access.next_value()?;
                    }
                    None => buffered_params = Some(access.next_value()?),
                },
                keys::ID => id_value = Some(access.next_value()?),
                keys::RESULT => result_value = Some(access.next_value()?),
                keys::ERROR => error_value = Some(access.next_value()?),
                _ => {
                    let _ignored: IgnoredAny = access.next_value()?;
                }
            }
        }
        if jsonrpc.as_deref() != Some(keys::JSONRPC_VERSION) {
            return Ok(Err(ProtocolDecodeError));
        }
        if let Some(method) = method {
            // Missing `params` decodes as Null, matching the previous DOM path.
            let params = buffered_params.unwrap_or(Value::Null);
            if event.is_none() {
                return match event_from_params_value(&method, params) {
                    Ok(decoded) => Ok(Ok(decoded)),
                    Err(error) => Ok(Err(error)),
                };
            }
            return Ok(Ok(event));
        }
        // Response path (unchanged semantics): correlate by id, surface
        // typed startup-interaction and sanitized error messages.
        let Some(id_value) = id_value else {
            return Ok(Err(ProtocolDecodeError));
        };
        // The service answers an invalid/oversized frame with a null-id JSON-RPC
        // error. That is a service rejection with a real message, not a malformed
        // frame — surface it so the user sees the cause instead of a misleading
        // "malformed protocol message" and a reconnect loop.
        if id_value.is_null() {
            if let Some(message) = error_value
                .as_ref()
                .and_then(|error| error.get(keys::MESSAGE))
                .and_then(Value::as_str)
            {
                let safe = vtcode_commons::sanitizer::sanitize_provider_diagnostic(message)
                    .chars()
                    .filter(|character| !character.is_control())
                    .take(240)
                    .collect::<String>();
                return Ok(Ok(Some(BackendEvent::LaunchFailed(safe))));
            }
            return Ok(Err(ProtocolDecodeError));
        }
        let Ok(id) = serde_json::from_value::<RequestId>(id_value) else {
            return Ok(Err(ProtocolDecodeError));
        };
        let Some(request) = self.pending.remove(&id) else {
            return Ok(Err(ProtocolDecodeError));
        };
        if let Some(error) = error_value {
            if request.method == protocol::method::TURN_SUBMIT
                && error.get(keys::CODE).and_then(Value::as_i64)
                    == Some(i64::from(protocol::STARTUP_INTERACTION_PENDING_ERROR))
            {
                if let Some(session_id) = request.turn_session_id.clone() {
                    return Ok(Ok(Some(BackendEvent::TurnBlockedByStartupInteraction { session_id })));
                }
            }
            let safe_message = error
                .get(keys::MESSAGE)
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| rust_i18n::t!("app.service.request_rejected").to_string());
            let message = vtcode_commons::sanitizer::sanitize_provider_diagnostic(safe_message)
                .chars()
                .filter(|character| !character.is_control())
                .take(240)
                .collect();
            Ok(Ok(Some(request.finish(None, Some(message)))))
        } else {
            let Some(result) = result_value else {
                return Ok(Err(ProtocolDecodeError));
            };
            Ok(Ok(Some(request.finish(Some(result), None))))
        }
    }
}

fn send_ui_event(sender: &BackendEventSender, event: BackendEvent) -> bool {
    sender.send(event).is_ok()
}

fn missing_credentials_diagnostic(stderr: &[u8]) -> bool {
    let diagnostic = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    [
        "authentication not found",
        "api key not found",
        "missing api key",
        "no credentials found",
        "no authenticated fallback provider is available",
    ]
    .iter()
    .any(|marker| diagnostic.contains(marker))
}
#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;
