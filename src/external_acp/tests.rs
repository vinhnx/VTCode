//! Process-level tests: a real child speaking ACP over stdio through the
//! transport, router, client and mapper together. The agent is
//! `tests/fixtures/acp_external/fake_agent.py`; tests skip when `python3` is
//! unavailable, matching the MCP process tests in `vtcode-core`.

use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::v1::schema::{
    ContentBlock, PermissionOptionId, RequestPermissionRequest, StopReason, TextContent,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::Notify;
use vtcode_commons::provider::ExternalAcpPresetId;
use vtcode_core::exec::events::{PermissionDecision, ThreadEvent, ThreadItemDetails, ToolCallStatus};

use super::client::{ExternalAcpClient, SessionRoots};
use super::connection::{AcpConnection, AgentLaunch, StdioConnection, spawn_agent};
use super::events::SessionUpdateMapper;
use super::fs_proxy::FsProxy;
use super::permissions::{PermissionGate, PermissionVerdict, ResolvedPermission};
use super::preset::PresetSpec;
use super::router::{ClientHandler, spawn_router};
use super::test_support::fixture_path;

const DEADLINE: Duration = Duration::from_secs(20);

struct TestHandler {
    verdict: Option<PermissionVerdict>,
    mapper: Mutex<SessionUpdateMapper>,
    events: Mutex<Vec<ThreadEvent>>,
    decisions: Mutex<Vec<PermissionDecision>>,
    permission_asked: Notify,
}

impl TestHandler {
    fn new(verdict: Option<PermissionVerdict>) -> Arc<Self> {
        Arc::new(Self {
            verdict,
            mapper: Mutex::new(SessionUpdateMapper::default()),
            events: Mutex::new(Vec::new()),
            decisions: Mutex::new(Vec::new()),
            permission_asked: Notify::new(),
        })
    }

    fn finish_turn(&self, succeeded: bool) -> Vec<ThreadEvent> {
        let tail = self.mapper.lock().expect("mapper").finish_turn(succeeded);
        let mut events = self.events.lock().expect("events");
        events.extend(tail);
        events.clone()
    }
}

#[async_trait]
impl ClientHandler for TestHandler {
    fn session_update(&self, _session_id: &str, update: Value) {
        let mapped = self.mapper.lock().expect("mapper").apply(update);
        self.events.lock().expect("events").extend(mapped);
    }

    async fn request_permission(&self, _request: &RequestPermissionRequest) -> PermissionVerdict {
        self.permission_asked.notify_one();
        match &self.verdict {
            Some(verdict) => verdict.clone(),
            None => std::future::pending().await,
        }
    }

    fn permission_resolved(&self, _request: &RequestPermissionRequest, resolved: &ResolvedPermission) {
        self.decisions.lock().expect("decisions").push(resolved.decision);
    }
}

async fn python_available() -> bool {
    tokio::process::Command::new("python3")
        .arg("--version")
        .output()
        .await
        .is_ok_and(|output| output.status.success())
}

/// `parent_env` goes through the preset allowlist like a real parent
/// environment; `agent_env` is set on the child directly (fake-agent switches).
fn launch_fake_agent(
    parent_env: &[(&str, &str)],
    agent_env: &[(&str, &str)],
) -> (Arc<StdioConnection>, tokio::sync::mpsc::UnboundedReceiver<super::connection::Inbound>) {
    let preset = PresetSpec::for_id(ExternalAcpPresetId::Antigravity);
    let mut parent: Vec<(OsString, OsString)> = std::env::vars_os().filter(|(name, _)| name == "PATH").collect();
    parent.extend(
        parent_env
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value))),
    );
    let script = fixture_path("fake_agent.py").to_string_lossy().into_owned();
    let args = vec!["-I".to_string(), script];
    let transport = spawn_agent(AgentLaunch {
        command: "python3",
        args: &args,
        cwd: Path::new(env!("CARGO_MANIFEST_DIR")),
        env: preset
            .child_env(parent)
            .into_iter()
            .chain(
                agent_env
                    .iter()
                    .map(|(name, value)| (OsString::from(name), OsString::from(value))),
            )
            .collect(),
        rpc_timeout: DEADLINE,
    })
    .expect("spawn fake agent");
    StdioConnection::attach(transport)
}

async fn start_session(handler: Arc<TestHandler>) -> (ExternalAcpClient, String) {
    let cwd = Path::new(env!("CARGO_MANIFEST_DIR"));
    start_session_with(handler, ExternalAcpPresetId::Antigravity, cwd, &[]).await
}

/// Start a session for `preset` in `cwd`. The router gets a filesystem proxy
/// over `cwd` exactly when the preset advertises one, as the runtime does.
async fn start_session_with(
    handler: Arc<TestHandler>,
    preset: ExternalAcpPresetId,
    cwd: &Path,
    agent_env: &[(&str, &str)],
) -> (ExternalAcpClient, String) {
    let (connection, incoming) = launch_fake_agent(&[], agent_env);
    let connection: Arc<dyn AcpConnection> = connection;
    let gate = Arc::new(PermissionGate::default());
    let preset = PresetSpec::for_id(preset);
    let fs = preset.fs_proxy.then(|| Arc::new(FsProxy::new([cwd]).expect("fs proxy")));
    drop(spawn_router(incoming, Arc::clone(&connection), handler, Arc::clone(&gate), fs));
    let client = ExternalAcpClient::initialize(connection, preset, gate, DEADLINE)
        .await
        .expect("initialize");
    let roots = SessionRoots {
        cwd: cwd.to_path_buf(),
        additional_directories: Vec::new(),
        mcp_servers: Vec::new(),
    };
    let session = client.new_session(&roots, DEADLINE).await.expect("session/new");
    (client, session.session_id.to_string())
}

fn text_prompt(text: &str) -> Vec<ContentBlock> {
    vec![ContentBlock::Text(TextContent::new(text))]
}

fn tool_status(events: &[ThreadEvent]) -> Option<ToolCallStatus> {
    events.iter().rev().find_map(|event| match event {
        ThreadEvent::ItemCompleted(completed) => match &completed.item.details {
            ThreadItemDetails::ToolInvocation(invocation) => Some(invocation.status.clone()),
            _ => None,
        },
        _ => None,
    })
}

fn completed_texts(events: &[ThreadEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::ItemCompleted(completed) => match &completed.item.details {
                ThreadItemDetails::AgentMessage(message) => Some(message.text.clone()),
                ThreadItemDetails::ToolOutput(output) => Some(output.output.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn external_acp_process_allowed_turn_runs_tool_and_streams_text() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP process test");
        return;
    }
    let handler = TestHandler::new(Some(PermissionVerdict::Selected(PermissionOptionId::new("allow"))));
    let (client, session_id) = start_session(Arc::clone(&handler)).await;

    let response = tokio::time::timeout(DEADLINE, client.prompt(&session_id, text_prompt("create notes")))
        .await
        .expect("turn finished")
        .expect("prompt");
    assert_eq!(response.stop_reason, StopReason::EndTurn);

    let events = handler.finish_turn(true);
    assert_eq!(*handler.decisions.lock().expect("decisions"), [PermissionDecision::Allow]);
    assert_eq!(tool_status(&events), Some(ToolCallStatus::Completed));
    // "Working" closes when the tool starts, the tool reports "created", and
    // the trailing " done" chunk is a new message closed at turn end. The
    // unknown `future_widget` update in between is skipped.
    assert_eq!(completed_texts(&events), ["Working", "created", " done"]);
    client.close_session(&session_id, DEADLINE).await.expect("session/close");
}

#[tokio::test]
async fn external_acp_process_cancel_answers_pending_permission_and_fails_tool() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP process test");
        return;
    }
    let handler = TestHandler::new(None);
    let (client, session_id) = start_session(Arc::clone(&handler)).await;
    let client = Arc::new(client);

    let turn = {
        let client = Arc::clone(&client);
        let session_id = session_id.clone();
        tokio::spawn(async move { client.prompt(&session_id, text_prompt("create notes")).await })
    };
    tokio::time::timeout(DEADLINE, handler.permission_asked.notified())
        .await
        .expect("permission requested");
    client.cancel(&session_id).expect("cancel");

    let response = tokio::time::timeout(DEADLINE, turn)
        .await
        .expect("turn finished")
        .expect("join")
        .expect("prompt");
    assert_eq!(response.stop_reason, StopReason::Cancelled);
    let events = handler.finish_turn(false);
    assert_eq!(*handler.decisions.lock().expect("decisions"), [PermissionDecision::Cancelled]);
    assert_eq!(tool_status(&events), Some(ToolCallStatus::Failed));
    assert_eq!(completed_texts(&events), ["Working", "denied"]);
}

#[tokio::test]
async fn external_acp_process_child_env_is_scrubbed_to_the_preset_allowlist() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP process test");
        return;
    }
    let (connection, _incoming) = launch_fake_agent(
        &[
            ("OPENAI_API_KEY", "sk-should-not-leak"),
            ("NODE_OPTIONS", "--require /tmp/evil.js"),
            ("GEMINI_API_KEY", "declared-for-antigravity"),
        ],
        &[],
    );
    let reply = connection
        .call("initialize", json!({"protocolVersion": 1}), Some(DEADLINE))
        .await
        .expect("initialize");
    let names: Vec<&str> = reply["_meta"]["envNames"]
        .as_array()
        .expect("env names")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(names.contains(&"GEMINI_API_KEY"), "{names:?}");
    assert!(!names.contains(&"OPENAI_API_KEY"), "{names:?}");
    assert!(!names.contains(&"NODE_OPTIONS"), "{names:?}");
}

#[tokio::test]
async fn external_acp_process_rejects_an_agent_speaking_another_protocol_version() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP process test");
        return;
    }
    let preset = PresetSpec::for_id(ExternalAcpPresetId::Antigravity);
    let (connection, _incoming) = launch_fake_agent(&[], &[("FAKE_ACP_PROTOCOL_VERSION", "2")]);
    let result = ExternalAcpClient::initialize(connection, preset, Arc::new(PermissionGate::default()), DEADLINE).await;
    let error = result.err().expect("version 2 rejected");
    assert!(error.to_string().contains("supports only version 1"), "{error:#}");
}

#[test]
fn external_acp_spawn_reports_missing_binary_with_config_guidance() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let _guard = runtime.enter();
    let error = spawn_agent(AgentLaunch {
        command: "vtcode-no-such-acp-agent-binary",
        args: &[],
        cwd: Path::new(env!("CARGO_MANIFEST_DIR")),
        env: Vec::new(),
        rpc_timeout: DEADLINE,
    })
    .expect_err("missing binary");
    assert!(error.to_string().contains("agent.external_acp.command"), "{error:#}");
}

/// Counts `session/update`s slowly, so the router lags far behind the
/// transport reader and the `session/prompt` reply always wins the race.
struct SlowCountingHandler {
    updates: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl ClientHandler for SlowCountingHandler {
    fn session_update(&self, _session_id: &str, _update: Value) {
        std::thread::sleep(Duration::from_millis(2));
        self.updates.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    async fn request_permission(&self, _request: &RequestPermissionRequest) -> PermissionVerdict {
        PermissionVerdict::Selected(PermissionOptionId::new("allow"))
    }

    fn permission_resolved(&self, _request: &RequestPermissionRequest, _resolved: &ResolvedPermission) {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn external_acp_process_prompt_returns_only_after_updates_the_reply_overtook() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP process test");
        return;
    }
    const TAIL: usize = 200;
    let (connection, incoming) = launch_fake_agent(&[], &[("FAKE_ACP_TAIL_CHUNKS", "200")]);
    let connection: Arc<dyn AcpConnection> = connection;
    let gate = Arc::new(PermissionGate::default());
    let handler = Arc::new(SlowCountingHandler { updates: std::sync::atomic::AtomicUsize::new(0) });
    drop(spawn_router(incoming, Arc::clone(&connection), handler.clone(), Arc::clone(&gate), None));
    let client =
        ExternalAcpClient::initialize(connection, PresetSpec::for_id(ExternalAcpPresetId::Antigravity), gate, DEADLINE)
            .await
            .expect("initialize");
    let roots = SessionRoots {
        cwd: env!("CARGO_MANIFEST_DIR").into(),
        additional_directories: Vec::new(),
        mcp_servers: Vec::new(),
    };
    let session_id = client
        .new_session(&roots, DEADLINE)
        .await
        .expect("session/new")
        .session_id
        .to_string();

    let response = tokio::time::timeout(DEADLINE, client.prompt(&session_id, text_prompt("create notes")))
        .await
        .expect("turn finished")
        .expect("prompt");
    assert_eq!(response.stop_reason, StopReason::EndTurn);
    // Before the reply the agent sent: "Working", future_widget, tool_call,
    // tool_call_update, " done", then the tail chunks.
    let expected = 5 + TAIL;
    assert_eq!(handler.updates.load(std::sync::atomic::Ordering::SeqCst), expected);
}

/// Run one prompt whose fake-agent script makes the given `fs/*` calls, and
/// return the agent's reply (one line per call).
async fn run_fs_script(preset: ExternalAcpPresetId, workspace: &Path, script: &Value) -> String {
    let handler = TestHandler::new(None);
    let script = script.to_string();
    let (client, session_id) =
        start_session_with(handler.clone(), preset, workspace, &[("FAKE_ACP_FS", script.as_str())]).await;
    let response = client.prompt(&session_id, text_prompt("go")).await.expect("prompt");
    assert_eq!(response.stop_reason, StopReason::EndTurn);
    handler
        .finish_turn(true)
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::ItemCompleted(completed) => match &completed.item.details {
                ThreadItemDetails::AgentMessage(message) => Some(message.text.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn external_acp_process_fs_proxy_serves_contained_calls_and_refuses_escapes() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP process test");
        return;
    }
    let scratch = tempfile::tempdir().expect("scratch");
    let base = vtcode_commons::paths::canonicalize(scratch.path()).expect("canonical scratch");
    let workspace = base.join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::write(workspace.join("notes.txt"), "alpha\nbeta\ngamma\n").expect("fixture");
    let script = json!([
        {"method": "fs/read_text_file", "path": "notes.txt", "line": 2, "limit": 1},
        {"method": "fs/write_text_file", "path": "src/new.txt", "content": "fresh"},
        {"method": "fs/write_text_file", "path": "../escape.txt", "content": "pwned"},
        {"method": "fs/write_text_file", "path": ".git/hooks/pre-commit", "content": "pwned"},
        {"method": "fs/read_text_file", "path": "src/new.txt"},
    ]);

    let reply = run_fs_script(ExternalAcpPresetId::GeminiCli, &workspace, &script).await;
    assert_eq!(
        reply,
        "fs/read_text_file ok beta\n\n\
         fs/write_text_file ok \n\
         fs/write_text_file error -32603\n\
         fs/write_text_file error -32603\n\
         fs/read_text_file ok fresh\n"
    );
    assert_eq!(std::fs::read_to_string(workspace.join("src/new.txt")).expect("written"), "fresh");
    assert!(!base.join("escape.txt").exists());
    assert!(!workspace.join(".git").exists());
}

#[tokio::test]
async fn external_acp_process_fs_calls_are_unadvertised_and_refused_without_the_proxy() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP process test");
        return;
    }
    let scratch = tempfile::tempdir().expect("scratch");
    let workspace = vtcode_commons::paths::canonicalize(scratch.path()).expect("canonical scratch");
    let script = json!([{"method": "fs/write_text_file", "path": "x.txt", "content": "x"}]);
    let reply = run_fs_script(ExternalAcpPresetId::Antigravity, &workspace, &script).await;
    assert_eq!(reply, "fs/write_text_file unadvertised\n");
    assert!(!workspace.join("x.txt").exists());
}
