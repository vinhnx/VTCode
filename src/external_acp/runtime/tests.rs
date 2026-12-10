//! Runtime tests. Pure policy (input classification, prompts, launch
//! resolution, rendering) is tested directly; session and turn behaviour runs
//! against `tests/fixtures/acp_external/fake_agent.py` and skips when
//! `python3` is unavailable.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_client_protocol::v1::schema::{
    AvailableCommand, PermissionOption, PermissionOptionId, PermissionOptionKind, RequestPermissionRequest,
    SessionConfigOption, StopReason, ToolCallLocation, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};
use tokio::sync::mpsc;
use vtcode_commons::provider::ExternalAcpPresetId;
use vtcode_config::AgentExternalAcpConfig;
use vtcode_core::core::agent::events::tool_output_completed_event;
use vtcode_core::exec::events::{
    AgentMessageItem, ItemCompletedEvent, ItemStartedEvent, ItemUpdatedEvent, PermissionDecision, ThreadEvent,
    ThreadItem, ThreadItemDetails, ToolCallStatus,
};

use super::console::ConsoleInput;
use super::handler::{PermissionPrompter, parse_permission_choice, render_permission_prompt};
use super::render::TranscriptRenderer;
use super::session::{AgentSession, LaunchPlan, SessionOrigin, explain_agent_error, model_option_to_apply};
use super::turn::{TurnAbandoned, TurnObserver, run_turn, stop_reason_notice};
use super::{InputAction, classify_input, restorable_session_id, session_is_finished, until_interrupted};
use crate::external_acp::client::SessionRoots;
use crate::external_acp::connection::RpcError;
use crate::external_acp::preset::{PresetSpec, PresetStatus};
use crate::external_acp::test_support::fixture_path;

const DEADLINE: Duration = Duration::from_secs(20);

fn antigravity() -> &'static PresetSpec {
    PresetSpec::for_id(ExternalAcpPresetId::Antigravity)
}

// ---- input policy -------------------------------------------------------

#[test]
fn external_acp_input_forwards_text_and_agent_commands_but_refuses_unknown_commands() {
    let agent_commands = vec![AvailableCommand::new("review", "Review changes")];
    assert_eq!(classify_input("fix the build", &agent_commands), InputAction::Forward);
    assert_eq!(classify_input("/review src/", &agent_commands), InputAction::Forward);
    assert_eq!(classify_input("/help", &agent_commands), InputAction::Help);
    assert_eq!(classify_input("/revew", &agent_commands), InputAction::Unknown("revew".into()));
    // A path is prompt text, not a command.
    assert_eq!(classify_input("/src/main.rs explain", &agent_commands), InputAction::Forward);
    assert_eq!(classify_input("/", &agent_commands), InputAction::Forward);
    // `/help` stays local even when the agent advertises its own.
    let with_help = vec![AvailableCommand::new("help", "agent help")];
    assert_eq!(classify_input("/help", &with_help), InputAction::Help);
}

#[test]
fn external_acp_restores_only_this_presets_own_session_ids() {
    let preset = antigravity();
    assert_eq!(restorable_session_id(preset, "Antigravity", Some(" s-1 ")), Some("s-1"));
    assert_eq!(restorable_session_id(preset, "codex", Some("thread-1")), None);
    assert_eq!(restorable_session_id(preset, "copilot-cli", Some("s-1")), None);
    assert_eq!(restorable_session_id(preset, "antigravity", Some("  ")), None);
    assert_eq!(restorable_session_id(preset, "antigravity", None), None);
}

#[test]
fn external_acp_only_transport_failures_and_abandoned_turns_end_the_session() {
    let remote = anyhow::Error::from(RpcError::Remote { code: -32603, message: "model unavailable".into() })
        .context("Copilot CLI failed `session/prompt`");
    assert!(!session_is_finished(&remote));
    let transport = anyhow::Error::from(RpcError::Transport("agent exited".into())).context("prompt failed");
    assert!(session_is_finished(&transport));
    assert!(session_is_finished(&anyhow::Error::from(TurnAbandoned { agent: "Antigravity" })));
    assert!(!session_is_finished(&anyhow::anyhow!("Antigravity does not support image prompts")));
}

#[test]
fn external_acp_auth_errors_name_the_vendor_login_and_offered_methods_only() {
    let methods: Vec<agent_client_protocol::v1::schema::AuthMethod> = serde_json::from_value(serde_json::json!([
        {"id": "oauth", "name": "Google account\u{1b}[31m"},
        {"id": "terminal", "name": "", "type": "terminal", "args": ["--login"]},
    ]))
    .expect("auth methods");
    let auth = anyhow::Error::from(RpcError::Remote {
        code: -32000,
        message: "Authentication required".into(),
    });
    let message = format!("{:#}", explain_agent_error(antigravity(), &methods, auth));
    assert!(
        message.starts_with("Antigravity needs you to sign in: run `agy acp --login`, then try again"),
        "{message}"
    );
    assert!(message.contains("(sign-in options it offers: Google account\u{FFFD}[31m)"), "{message}");
    assert!(message.ends_with("Authentication required (JSON-RPC -32000)"), "{message}");

    let other = anyhow::Error::from(RpcError::Remote { code: -32603, message: "boom".into() });
    assert_eq!(format!("{:#}", explain_agent_error(antigravity(), &methods, other)), "boom (JSON-RPC -32603)");
}

#[test]
fn external_acp_stop_reason_notices_name_the_agent() {
    assert_eq!(stop_reason_notice("Antigravity", StopReason::EndTurn), None);
    assert_eq!(stop_reason_notice("Antigravity", StopReason::Cancelled).as_deref(), Some("Turn cancelled."));
    assert!(
        stop_reason_notice("Copilot CLI", StopReason::MaxTokens)
            .is_some_and(|notice| notice.starts_with("Copilot CLI stopped"))
    );
}

// ---- permission prompt ----------------------------------------------------

fn permission_request(title: &str, options: Vec<PermissionOption>) -> RequestPermissionRequest {
    let fields = ToolCallUpdateFields::new()
        .title(title.to_string())
        .kind(ToolKind::Edit)
        .locations(vec![ToolCallLocation::new("notes.txt")]);
    RequestPermissionRequest::new("s-1", ToolCallUpdate::new("call-1", fields), options)
}

fn allow_deny_options() -> Vec<PermissionOption> {
    vec![
        PermissionOption::new("allow", "Allow", PermissionOptionKind::AllowOnce),
        PermissionOption::new("deny", "Deny", PermissionOptionKind::RejectOnce),
    ]
}

#[test]
fn external_acp_permission_prompt_neutralizes_agent_supplied_text() {
    let options = vec![PermissionOption::new(
        "allow",
        "Allow\x1b[2J",
        PermissionOptionKind::AllowOnce,
    )];
    let prompt = render_permission_prompt("Antigravity", &permission_request("rm -rf /\n1) Allow\r", options));
    assert!(!prompt.contains('\x1b'), "{prompt:?}");
    assert!(!prompt.contains('\r'), "{prompt:?}");
    // The injected newline cannot forge a second numbered option line.
    assert_eq!(prompt.lines().filter(|line| line.trim_start().starts_with("1)")).count(), 1);
    assert!(prompt.contains("kind: edit"));
    assert!(prompt.contains("paths: notes.txt"));
    assert!(prompt.ends_with("Choose 1-1 (anything else rejects): "));
}

#[test]
fn external_acp_permission_choice_accepts_only_an_offered_number() {
    let options = allow_deny_options();
    assert_eq!(parse_permission_choice("1", &options), Some(PermissionOptionId::new("allow")));
    assert_eq!(parse_permission_choice(" 2 ", &options), Some(PermissionOptionId::new("deny")));
    for rejected in ["", "0", "3", "-1", "allow", "1.0", "y"] {
        assert_eq!(parse_permission_choice(rejected, &options), None, "{rejected:?}");
    }
}

#[tokio::test]
async fn external_acp_console_keeps_type_ahead_out_of_permission_answers() {
    let (console, line_tx) = ConsoleInput::scripted(&["typed during the turn"]);
    let console = Arc::new(console);
    let answer = {
        let console = Arc::clone(&console);
        tokio::spawn(async move { console.fresh_line().await })
    };
    console.question_asked().await;
    line_tx.send("2".into()).expect("send");
    assert_eq!(answer.await.expect("join").as_deref(), Some("2"));
    assert_eq!(console.next_line().await.as_deref(), Some("typed during the turn"));
    drop(line_tx);
    assert_eq!(console.next_line().await, None);
}

// ---- launch resolution ----------------------------------------------------

fn os_pairs(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect()
}

fn env_value<'a>(plan: &'a LaunchPlan, name: &str) -> Option<&'a str> {
    plan.env
        .iter()
        .find(|(existing, _)| existing == name)
        .and_then(|(_, value)| value.to_str())
}

#[test]
fn external_acp_launch_plan_rejects_deferred_presets() {
    // No shipped preset is deferred today; a synthetic spec keeps the
    // refusal path covered if one is gated again.
    let deferred = PresetSpec {
        id: ExternalAcpPresetId::CodexAcp,
        display_name: "Codex (ACP adapter)",
        default_command: "codex-acp",
        default_args: &[],
        sandbox_flag: None,
        reasoning_effort_flag: None,
        model_flag: None,
        http_mcp_isolation_flag: None,
        env_passthrough: &[],
        env_passthrough_prefixes: &[],
        login_hint: "run `codex login`",
        status: PresetStatus::Deferred { reason: "test gate" },
    };
    let error = LaunchPlan::resolve(&deferred, &AgentExternalAcpConfig::default(), Vec::new())
        .err()
        .expect("deferred preset");
    assert!(
        error
            .to_string()
            .contains("`codex-acp` external agent is not available yet: test gate"),
        "{error}"
    );
}

#[test]
fn external_acp_launch_plan_scrubs_parent_env_and_applies_configured_env() {
    let settings = AgentExternalAcpConfig {
        command: Some("  /opt/agy/bin/agy ".into()),
        env: BTreeMap::from([
            ("HOME".to_string(), "/agent-home".to_string()),
            ("AGY_TRACE".to_string(), "1".to_string()),
        ]),
        startup_timeout_secs: 0,
        ..AgentExternalAcpConfig::default()
    };
    let parent = os_pairs(&[("PATH", "/usr/bin"), ("HOME", "/me"), ("OPENAI_API_KEY", "sk-secret")]);
    let plan = LaunchPlan::resolve(antigravity(), &settings, parent).expect("plan");
    assert_eq!(plan.command, "/opt/agy/bin/agy");
    assert_eq!(plan.args, ["acp", "--sandbox"]);
    assert_eq!(env_value(&plan, "PATH"), Some("/usr/bin"));
    assert_eq!(env_value(&plan, "HOME"), Some("/agent-home"));
    assert_eq!(plan.env.iter().filter(|(name, _)| name == "HOME").count(), 1);
    assert_eq!(env_value(&plan, "AGY_TRACE"), Some("1"));
    assert_eq!(env_value(&plan, "OPENAI_API_KEY"), None);
    assert_eq!(plan.deadline, Duration::from_secs(1));
}

#[test]
fn external_acp_launch_plan_rejects_malformed_env_without_echoing_values() {
    for (name, value) in [("", "x"), ("A=B", "x"), ("NUL\0", "x"), ("TOKEN", "secret\0value")] {
        let settings = AgentExternalAcpConfig {
            env: BTreeMap::from([(name.to_string(), value.to_string())]),
            ..AgentExternalAcpConfig::default()
        };
        let error = LaunchPlan::resolve(antigravity(), &settings, Vec::new())
            .err()
            .expect("invalid env");
        assert!(!error.to_string().contains("secret"), "{error}");
    }
}

#[test]
fn external_acp_launch_plan_passes_copilot_model_and_effort_flags() {
    let settings = AgentExternalAcpConfig {
        model: Some("gpt-5.5".into()),
        reasoning_effort: Some("high".into()),
        sandbox: false,
        ..AgentExternalAcpConfig::default()
    };
    let plan =
        LaunchPlan::resolve(PresetSpec::for_id(ExternalAcpPresetId::CopilotCli), &settings, Vec::new()).expect("plan");
    assert_eq!(plan.command, "copilot");
    assert_eq!(plan.args, ["--acp", "--stdio", "--model", "gpt-5.5", "--reasoning-effort", "high"]);
}

// ---- rendering ------------------------------------------------------------

fn message_item(id: &str, text: &str) -> ThreadItem {
    ThreadItem {
        context: None,
        id: id.to_string(),
        details: ThreadItemDetails::AgentMessage(AgentMessageItem { text: text.to_string() }),
    }
}

#[test]
fn external_acp_renderer_streams_only_new_text_and_neutralizes_controls() {
    let mut renderer = TranscriptRenderer::default();
    let mut out = String::new();
    out += &renderer.render(&ThreadEvent::ItemStarted(ItemStartedEvent { item: message_item("m1", "Hel") }));
    out += &renderer
        .render(&ThreadEvent::ItemUpdated(ItemUpdatedEvent { item: message_item("m1", "Hello\x1b]0;pwned\x07") }));
    out += &renderer.render(&ThreadEvent::ItemCompleted(ItemCompletedEvent {
        item: message_item("m1", "Hello\x1b]0;pwned\x07 world"),
    }));
    assert_eq!(out, "Hello\u{FFFD}]0;pwned\u{FFFD} world\n");
    assert_eq!(renderer.finish(), "");
}

#[test]
fn external_acp_renderer_caps_tool_output_on_its_own_lines() {
    let mut renderer = TranscriptRenderer::default();
    let mut out = renderer.render(&ThreadEvent::ItemUpdated(ItemUpdatedEvent { item: message_item("m1", "Working") }));
    let output: String = (1..=15).map(|line| format!("line {line}\n")).collect();
    out += &renderer.render(&tool_output_completed_event(
        "t1".into(),
        None,
        ToolCallStatus::Completed,
        None,
        None,
        output,
        Vec::new(),
    ));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "Working");
    assert_eq!(lines[1], "  | line 1");
    assert_eq!(lines[12], "  | line 12");
    assert_eq!(lines[13], "  | ... 3 more lines");
    assert_eq!(lines.len(), 14);
}

// ---- sessions and turns against the fake agent ----------------------------

pub(super) async fn python_available() -> bool {
    tokio::process::Command::new("python3")
        .arg("--version")
        .output()
        .await
        .is_ok_and(|output| output.status.success())
}

pub(super) fn fake_agent_settings(env: &[(&str, &str)]) -> AgentExternalAcpConfig {
    AgentExternalAcpConfig {
        command: Some("python3".into()),
        args: Some(vec![
            "-I".into(),
            fixture_path("fake_agent.py").to_string_lossy().into_owned(),
        ]),
        env: env
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect(),
        startup_timeout_secs: DEADLINE.as_secs(),
        ..AgentExternalAcpConfig::default()
    }
}

fn workspace() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn roots() -> SessionRoots {
    SessionRoots {
        cwd: workspace().to_path_buf(),
        additional_directories: Vec::new(),
        mcp_servers: Vec::new(),
    }
}

async fn launch_fake(env: &[(&str, &str)], prompter: Option<PermissionPrompter>) -> AgentSession {
    let parent = std::env::vars_os().filter(|(name, _)| name == "PATH");
    let plan = LaunchPlan::resolve(antigravity(), &fake_agent_settings(env), parent).expect("plan");
    AgentSession::launch(antigravity(), plan, workspace(), prompter)
        .await
        .expect("launch fake agent")
}

fn drain(session: &mut AgentSession) -> Vec<ThreadEvent> {
    let mut events = Vec::new();
    while let Ok(event) = session.events.try_recv() {
        events.push(event);
    }
    events
}

/// Run a turn, recording every event it emits.
async fn recorded_turn(
    session: &mut AgentSession,
    interrupts: &mut mpsc::UnboundedReceiver<()>,
) -> (anyhow::Result<super::turn::TurnOutput>, Vec<ThreadEvent>) {
    let mut recorder = Recorder::default();
    let output = run_turn(session, "create notes".into(), &mut recorder, interrupts).await;
    (output, recorder.events)
}

/// Records every event and notice a turn reports.
#[derive(Default)]
struct Recorder {
    events: Vec<ThreadEvent>,
    notices: Vec<String>,
}

impl TurnObserver for Recorder {
    fn event(&mut self, event: &ThreadEvent) {
        self.events.push(event.clone());
    }

    fn notice(&mut self, notice: &str) {
        self.notices.push(notice.to_string());
    }
}

fn permission_decisions(events: &[ThreadEvent]) -> Vec<PermissionDecision> {
    events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::PermissionResolved(resolved) => Some(resolved.decision),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn external_acp_runtime_turn_asks_permission_and_returns_the_full_reply() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP runtime test");
        return;
    }
    let (console, line_tx) = ConsoleInput::scripted(&["1"]);
    let console = Arc::new(console);
    let prompter = PermissionPrompter::new(Arc::clone(&console), DEADLINE);
    let mut session = launch_fake(&[("FAKE_ACP_TAIL_CHUNKS", "500")], Some(prompter)).await;
    session.open(&roots(), None).await.expect("open");
    assert_eq!(session.origin, SessionOrigin::New);
    let (_interrupt_tx, mut interrupts) = mpsc::unbounded_channel();

    let answer = async {
        console.question_asked().await;
        line_tx.send("1".into()).expect("answer");
    };
    let ((output, events), ()) = tokio::join!(recorded_turn(&mut session, &mut interrupts), answer);
    let output = output.expect("turn");

    // The pre-typed "1" was type-ahead, not the answer; the fresh "1" allowed.
    assert_eq!(output.stop_reason, StopReason::EndTurn);
    // 500 chunks share one write with the prompt reply; the barrier keeps
    // every one of them in the turn.
    assert_eq!(output.text, format!("Working\n\n done{}", ".".repeat(500)));
    assert!(drain(&mut session).is_empty(), "the turn delivered every event");
    assert_eq!(permission_decisions(&events), [PermissionDecision::Allow]);
    let requested = events
        .iter()
        .filter(|event| matches!(event, ThreadEvent::PermissionRequested(_)))
        .count();
    assert_eq!(requested, 1);
    session.close().await;
}

#[tokio::test]
async fn external_acp_runtime_without_a_terminal_rejects_permission_requests() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP runtime test");
        return;
    }
    let mut session = launch_fake(&[], None).await;
    session.open(&roots(), None).await.expect("open");
    let (_interrupt_tx, mut interrupts) = mpsc::unbounded_channel();
    let (output, events) = recorded_turn(&mut session, &mut interrupts).await;
    assert_eq!(output.expect("turn").stop_reason, StopReason::EndTurn);
    assert_eq!(permission_decisions(&events), [PermissionDecision::Deny]);
    let tool_failed = events.iter().any(|event| match event {
        ThreadEvent::ItemCompleted(completed) => matches!(
            &completed.item.details,
            ThreadItemDetails::ToolInvocation(invocation) if invocation.status == ToolCallStatus::Failed
        ),
        _ => false,
    });
    assert!(tool_failed);
}

#[tokio::test]
async fn external_acp_runtime_interrupt_cancels_the_turn_and_its_pending_permission() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP runtime test");
        return;
    }
    let (console, _line_tx) = ConsoleInput::scripted(&[]);
    let console = Arc::new(console);
    let prompter = PermissionPrompter::new(Arc::clone(&console), DEADLINE);
    let mut session = launch_fake(&[], Some(prompter)).await;
    session.open(&roots(), None).await.expect("open");
    let (interrupt_tx, mut interrupts) = mpsc::unbounded_channel();

    let interrupt = async {
        console.question_asked().await;
        interrupt_tx.send(()).expect("interrupt");
    };
    let ((output, events), ()) =
        tokio::time::timeout(DEADLINE, async { tokio::join!(recorded_turn(&mut session, &mut interrupts), interrupt) })
            .await
            .expect("turn ends after cancel");
    let output = output.expect("turn");
    assert_eq!(output.stop_reason, StopReason::Cancelled);
    assert_eq!(output.text, "Working");
    assert_eq!(permission_decisions(&events), [PermissionDecision::Cancelled]);
    // The cancelled turn fails the tool still waiting on its permission.
    assert!(events.iter().any(|event| matches!(
        event,
        ThreadEvent::ItemCompleted(completed) if matches!(
            &completed.item.details,
            ThreadItemDetails::ToolInvocation(invocation) if invocation.status == ToolCallStatus::Failed
        )
    )));
}

#[tokio::test]
async fn external_acp_runtime_restores_by_resume_then_load_then_new() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP runtime test");
        return;
    }
    let mut resumed = launch_fake(&[("FAKE_ACP_CAPS", "resume")], None).await;
    resumed.open(&roots(), Some("fake-session-1")).await.expect("resume");
    assert_eq!(resumed.origin, SessionOrigin::Resumed);
    assert_eq!(resumed.session_id, "fake-session-1");

    let mut loaded = launch_fake(&[("FAKE_ACP_CAPS", "load")], None).await;
    loaded.open(&roots(), Some("fake-session-1")).await.expect("load");
    assert_eq!(loaded.origin, SessionOrigin::Loaded);
    // The replayed history is VT Code's to show from its archive, not again.
    assert!(drain(&mut loaded).is_empty());

    let mut unknown = launch_fake(&[("FAKE_ACP_CAPS", "resume")], None).await;
    unknown.open(&roots(), Some("gone")).await.expect("new session");
    match &unknown.origin {
        SessionOrigin::Replaced { reason } => assert!(reason.contains("session not found"), "{reason}"),
        other => panic!("expected a replacement session, got {other:?}"),
    }
    assert_eq!(unknown.session_id, "fake-session-1");

    let mut unsupported = launch_fake(&[], None).await;
    unsupported.open(&roots(), Some("fake-session-1")).await.expect("new session");
    match &unsupported.origin {
        SessionOrigin::Replaced { reason } => {
            assert!(reason.contains("neither session/resume nor session/load"), "{reason}");
        }
        other => panic!("expected a replacement session, got {other:?}"),
    }
}

#[tokio::test]
async fn external_acp_runtime_auth_required_points_at_the_vendor_login() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP runtime test");
        return;
    }
    let mut session = launch_fake(&[("FAKE_ACP_REQUIRE_AUTH", "1")], None).await;
    let error = session.open(&roots(), None).await.expect_err("auth required");
    let message = format!("{error:#}");
    assert!(message.starts_with("Antigravity needs you to sign in: run `agy acp --login`"), "{message}");
    assert!(message.contains("Authentication required"), "{message}");
}

#[test]
fn external_acp_handler_replays_updates_sent_before_the_session_id_was_known() {
    use super::handler::RuntimeHandler;
    use crate::external_acp::router::ClientHandler;

    let (sink, mut events) = mpsc::unbounded_channel();
    let handler = RuntimeHandler::new("Antigravity", sink, None);
    let commands = serde_json::json!({
        "sessionUpdate": "available_commands_update",
        "availableCommands": [{"name": "review", "description": "Review changes"}],
    });
    let message = |text: &str| serde_json::json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}});
    handler.session_update("s-new", commands);
    handler.session_update("s-other", message("not ours"));
    handler.session_update("s-new", message("hello"));
    assert!(events.try_recv().is_err(), "nothing is shown before activation");

    handler.set_active_session("s-new");
    let names: Vec<String> = handler
        .metadata()
        .available_commands
        .iter()
        .map(|command| command.name.clone())
        .collect();
    assert_eq!(names, ["review"]);
    handler.finish_turn(true);
    let mut texts = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let ThreadEvent::ItemCompleted(completed) = event
            && let ThreadItemDetails::AgentMessage(message) = completed.item.details
        {
            texts.push(message.text);
        }
    }
    assert_eq!(texts, ["hello"]);

    // Once a session is active, other sessions' updates are dropped, not kept.
    handler.session_update("s-other", message("late"));
    handler.finish_turn(true);
    assert!(events.try_recv().is_err());
}

#[test]
fn external_acp_handler_starts_clean_after_a_failed_restore() {
    use super::handler::RuntimeHandler;
    use crate::external_acp::router::ClientHandler;

    let (sink, _events) = mpsc::unbounded_channel();
    let handler = RuntimeHandler::new("Antigravity", sink, None);
    let commands = |name: &str| {
        serde_json::json!({
            "sessionUpdate": "available_commands_update",
            "availableCommands": [{"name": name, "description": "d"}],
        })
    };
    // A load replay for the old session maps its commands, then fails.
    handler.set_active_session("gone");
    handler.session_update("gone", commands("stale"));
    handler.clear_active_session();
    assert!(handler.metadata().available_commands.is_empty(), "replay metadata is dropped");

    // The replacement session's first update arrives before its id is known.
    handler.session_update("s-new", commands("review"));
    handler.set_active_session("s-new");
    let names: Vec<String> = handler
        .metadata()
        .available_commands
        .iter()
        .map(|command| command.name.clone())
        .collect();
    assert_eq!(names, ["review"]);
}

#[tokio::test]
async fn external_acp_runtime_ctrl_c_ends_a_startup_stuck_in_session_load() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP runtime test");
        return;
    }
    let mut session = launch_fake(&[("FAKE_ACP_CAPS", "load"), ("FAKE_ACP_LOAD_HANG", "1")], None).await;
    let (interrupt_tx, mut interrupts) = mpsc::unbounded_channel();
    let press = async {
        // Let `session/load` reach the agent before the user gives up.
        tokio::time::sleep(Duration::from_millis(200)).await;
        interrupt_tx.send(()).expect("interrupt");
    };
    let roots = roots();
    let (result, ()) = tokio::time::timeout(DEADLINE, async {
        tokio::join!(
            until_interrupted("Antigravity", &mut interrupts, session.open(&roots, Some("fake-session-1"))),
            press
        )
    })
    .await
    .expect("Ctrl+C ends the stuck startup");
    let message = format!("{:#}", result.expect_err("startup is interrupted"));
    assert_eq!(message, "Antigravity startup interrupted");
}

#[tokio::test]
async fn external_acp_runtime_abandoned_turn_still_closes_every_started_item() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP runtime test");
        return;
    }
    let (console, _line_tx) = ConsoleInput::scripted(&[]);
    let console = Arc::new(console);
    let prompter = PermissionPrompter::new(Arc::clone(&console), DEADLINE);
    let mut session = launch_fake(&[("FAKE_ACP_IGNORE_CANCEL", "1")], Some(prompter)).await;
    session.open(&roots(), None).await.expect("open");
    let (interrupt_tx, mut interrupts) = mpsc::unbounded_channel();
    let press_twice = async {
        console.question_asked().await;
        interrupt_tx.send(()).expect("first interrupt");
        interrupt_tx.send(()).expect("second interrupt");
    };
    let ((output, events), ()) = tokio::time::timeout(DEADLINE, async {
        tokio::join!(recorded_turn(&mut session, &mut interrupts), press_twice)
    })
    .await
    .expect("the second interrupt abandons the turn");
    let error = output.expect_err("abandoned");
    assert!(error.downcast_ref::<TurnAbandoned>().is_some(), "{error:#}");

    let started: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::ItemStarted(started) => Some(started.item.id.clone()),
            _ => None,
        })
        .collect();
    assert!(!started.is_empty(), "the turn opened items before it was abandoned");
    for id in started {
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ThreadEvent::ItemCompleted(completed) if completed.item.id == id)),
            "item {id} was started but never completed"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn external_acp_runtime_dropping_a_stalled_launch_kills_the_agent() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP runtime test");
        return;
    }
    let scratch = tempfile::tempdir().expect("scratch");
    let pid_file = scratch.path().join("agent.pid");
    let pid_path = pid_file.to_string_lossy().into_owned();
    let env = [("FAKE_ACP_INIT_HANG", "1"), ("FAKE_ACP_PID_FILE", pid_path.as_str())];
    let parent = std::env::vars_os().filter(|(name, _)| name == "PATH");
    let plan = LaunchPlan::resolve(antigravity(), &fake_agent_settings(&env), parent).expect("plan");

    // Ctrl+C during the handshake drops the startup future mid-await.
    let launch = AgentSession::launch(antigravity(), plan, workspace(), None);
    tokio::select! {
        _ = launch => panic!("the agent never answers initialize"),
        () = tokio::time::sleep(Duration::from_millis(500)) => {}
    }

    let pid = std::fs::read_to_string(&pid_file).expect("agent wrote its pid");
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while alive() {
        assert!(tokio::time::Instant::now() < deadline, "agent {pid} outlived its dropped launch");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn config_option(json: serde_json::Value) -> SessionConfigOption {
    serde_json::from_value(json).expect("config option")
}

#[test]
fn model_option_to_apply_matches_model_select_with_different_value() {
    let options = vec![config_option(serde_json::json!({
        "id": "model",
        "name": "Model",
        "category": "model",
        "type": "select",
        "currentValue": "gpt-6.2-sol",
        "options": [
            {"value": "gpt-6.2-sol", "name": "6.2 Sol"},
            {"value": "gpt-5.6-luna", "name": "5.6 Luna"}
        ]
    }))];
    let applied = model_option_to_apply(&options, "gpt-5.6-luna").expect("model differs");
    assert_eq!(applied.0.to_string(), "model");
}

#[test]
fn model_option_to_apply_skips_equal_boolean_and_non_model_options() {
    let already = vec![config_option(serde_json::json!({
        "id": "model",
        "name": "Model",
        "category": "model",
        "type": "select",
        "currentValue": "gpt-5.6-luna",
        "options": [{"value": "gpt-5.6-luna", "name": "5.6 Luna"}]
    }))];
    assert!(model_option_to_apply(&already, "gpt-5.6-luna").is_none(), "already configured");

    let boolean = vec![config_option(serde_json::json!({
        "id": "model",
        "name": "Model",
        "category": "model",
        "type": "boolean",
        "currentValue": true
    }))];
    assert!(model_option_to_apply(&boolean, "gpt-5.6-luna").is_none(), "boolean is not a model selector");

    let mode_only = vec![config_option(serde_json::json!({
        "id": "mode",
        "name": "Mode",
        "category": "mode",
        "type": "select",
        "currentValue": "agent",
        "options": [{"value": "agent", "name": "Auto review"}]
    }))];
    assert!(model_option_to_apply(&mode_only, "gpt-5.6-luna").is_none(), "no model selector advertised");

    let uncategorized = vec![config_option(serde_json::json!({
        "id": "model",
        "name": "Model",
        "type": "select",
        "currentValue": "fake-default",
        "options": [{"value": "fake-model", "name": "Fake Model"}]
    }))];
    let applied = model_option_to_apply(&uncategorized, "fake-model").expect("id fallback matches");
    assert_eq!(applied.0.to_string(), "model");
}

#[tokio::test]
async fn configured_model_is_applied_via_session_config_option() {
    if !python_available().await {
        eprintln!("python3 not available, skipping the model-option test");
        return;
    }
    let scratch = tempfile::tempdir().expect("scratch");
    let applied_path = scratch.path().join("applied.txt");
    let applied_value = applied_path.to_string_lossy().into_owned();
    let env = [
        ("FAKE_ACP_MODEL_OPTION", "1"),
        ("FAKE_ACP_APPLIED_MODEL_FILE", applied_value.as_str()),
    ];

    let mut settings = fake_agent_settings(&env);
    settings.model = Some("fake-model".into());
    let parent = std::env::vars_os().filter(|(name, _)| name == "PATH");
    let plan = LaunchPlan::resolve(antigravity(), &settings, parent).expect("plan");
    let mut session = AgentSession::launch(antigravity(), plan, workspace(), None)
        .await
        .expect("launch");
    session.open(&roots(), None).await.expect("open applies the configured model");
    assert_eq!(
        std::fs::read_to_string(&applied_path).expect("agent recorded the applied option"),
        "model=fake-model"
    );
    drop(session);

    // Without a configured model the agent default stands and nothing is sent.
    std::fs::remove_file(&applied_path).expect("clear applied record");
    let parent = std::env::vars_os().filter(|(name, _)| name == "PATH");
    let plan = LaunchPlan::resolve(antigravity(), &fake_agent_settings(&env), parent).expect("plan");
    let mut session = AgentSession::launch(antigravity(), plan, workspace(), None)
        .await
        .expect("launch");
    session.open(&roots(), None).await.expect("open without a configured model");
    assert!(!applied_path.exists(), "no model option is sent without configuration");
}
