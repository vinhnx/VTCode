//! Host tests: overlay and palette policy directly; the driver against the
//! fake agent through a desktop host session, which carries the same
//! commands the TUI paints plus the live `ThreadEvent` stream.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use agent_client_protocol::v1::schema::{
    AvailableCommand, PermissionOption, PermissionOptionKind, RequestPermissionRequest, ToolCallUpdate,
    ToolCallUpdateFields,
};
use serial_test::serial;
use tokio::sync::mpsc;
use vtcode_commons::ui_protocol::{InlineSegment, SubmittedInput};
use vtcode_core::config::core::PromptCachingConfig;
use vtcode_core::config::models::Provider;
use vtcode_core::config::types::{
    AgentConfig as CoreAgentConfig, ModelSelectionSource, ReasoningEffortLevel, UiSurfacePreference,
};
use vtcode_core::exec::events::{PermissionDecision, ThreadEvent, ThreadItemDetails};
use vtcode_desktop_protocol::{LiveEventReceiver, live_event_channel};
use vtcode_ui::tui::app::{
    InlineCommand, InlineEvent, InlineListSelection, TransientEvent, TransientRequest, TransientSubmission,
    new_host_session,
};

use super::chrome::slash_palette;
use super::permission::{PermissionOverlay, selection_for_kind};
use super::{HostSurface, run_hosted_session};
use crate::agent::runloop::unified::stop_requests::{fire_exit_signal, fire_stop_signal, new_stop_handle_slot};
use crate::external_acp::permissions::PermissionVerdict;
use crate::external_acp::preset::PresetSpec;
use crate::external_acp::runtime::tests::{fake_agent_settings, python_available};
use vtcode_commons::provider::ExternalAcpPresetId;

const DEADLINE: Duration = Duration::from_secs(30);

fn option(id: &str, name: &str, kind: PermissionOptionKind) -> PermissionOption {
    PermissionOption::new(id.to_string(), name.to_string(), kind)
}

fn request(options: Vec<PermissionOption>) -> RequestPermissionRequest {
    let fields = ToolCallUpdateFields::new().title("touch notes.txt".to_string());
    RequestPermissionRequest::new("s-1", ToolCallUpdate::new("call-1", fields), options)
}

// ---- overlay and palette policy --------------------------------------------

#[test]
fn external_acp_host_overlay_maps_each_option_kind_to_one_approval_selection() {
    let overlay = PermissionOverlay::build(
        "Antigravity",
        &request(vec![
            option("yes", "Allow\u{1b}[2J", PermissionOptionKind::AllowOnce),
            option("always", "Always allow", PermissionOptionKind::AllowAlways),
            option("yes-again", "Allow (duplicate)", PermissionOptionKind::AllowOnce),
            option("no", "Reject", PermissionOptionKind::RejectOnce),
            option("never", "Never", PermissionOptionKind::RejectAlways),
        ]),
    );
    let titles: Vec<&str> = overlay.request.items.iter().map(|item| item.title.as_str()).collect();
    // The duplicate kind is left out; the escape is neutralized.
    assert_eq!(titles, ["Allow\u{FFFD}[2J", "Always allow", "Reject", "Never"]);
    assert_eq!(overlay.request.title, "Antigravity permission");
    assert_eq!(overlay.request.lines[0], "Antigravity requests permission: touch notes.txt");
    // A stray Enter rejects.
    assert_eq!(overlay.request.selected, Some(InlineListSelection::ToolApprovalDenyOnce));

    let verdict = |selection| overlay.verdict(&selection);
    assert_eq!(verdict(InlineListSelection::ToolApproval(true)), PermissionVerdict::Selected("yes".into()));
    assert_eq!(verdict(InlineListSelection::ToolApprovalSession), PermissionVerdict::Selected("always".into()));
    assert_eq!(verdict(InlineListSelection::ToolApprovalDenyOnce), PermissionVerdict::Selected("no".into()));
    assert_eq!(verdict(InlineListSelection::ToolApproval(false)), PermissionVerdict::Selected("never".into()));
    assert_eq!(verdict(InlineListSelection::ToolApprovalPermanent), PermissionVerdict::Denied);
    assert_eq!(verdict(InlineListSelection::Theme("x".into())), PermissionVerdict::Denied);
}

#[test]
fn external_acp_host_overlay_without_a_reject_option_has_no_default_and_allow_only_stays_answerable() {
    let allow_only =
        PermissionOverlay::build("Gemini CLI", &request(vec![option("ok", "OK", PermissionOptionKind::AllowOnce)]));
    assert!(allow_only.has_choices());
    assert_eq!(allow_only.request.selected, None, "an allow is never preselected");
    assert!(!PermissionOverlay::build("Gemini CLI", &request(Vec::new())).has_choices());
    assert_eq!(
        selection_for_kind(PermissionOptionKind::RejectAlways),
        Some(InlineListSelection::ToolApproval(false))
    );
}

#[test]
fn external_acp_host_palette_lists_vt_code_commands_first_and_labels_agent_commands() {
    let items = slash_palette(
        "Copilot CLI",
        &[
            AvailableCommand::new("review", "Review\u{1b}[31m changes"),
            AvailableCommand::new("help", "agent help"),
            AvailableCommand::new("quit", "agent quit"),
        ],
    );
    let rows: Vec<(&str, &str)> = items
        .iter()
        .map(|item| (item.name.as_str(), item.description.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("help", "VT Code: List commands"),
            ("exit", "VT Code: End the session"),
            ("review", "Copilot CLI: Review\u{FFFD}[31m changes"),
        ]
    );
}

// ---- the driver against the fake agent ------------------------------------

fn agent_config(workspace: &Path) -> CoreAgentConfig {
    CoreAgentConfig {
        model: "agent-default".to_string(),
        api_key: String::new(),
        provider: ExternalAcpPresetId::Antigravity.as_str().to_string(),
        api_key_env: Provider::Gemini.default_api_key_env().to_string(),
        workspace: workspace.to_path_buf(),
        verbose: false,
        quiet: false,
        theme: vtcode_tui_runtime::ui::theme::DEFAULT_THEME_ID.to_string(),
        reasoning_effort: ReasoningEffortLevel::default(),
        ui_surface: UiSurfacePreference::default(),
        prompt_cache: PromptCachingConfig::default(),
        model_source: ModelSelectionSource::WorkspaceConfig,
        custom_api_keys: BTreeMap::new(),
        checkpointing_enabled: false,
        checkpointing_storage_dir: None,
        checkpointing_max_snapshots: 1,
        checkpointing_max_age_days: None,
        max_conversation_turns: 10,
        model_behavior: None,
    }
}

/// Session archives go to a scratch directory for the test's duration.
struct IsolatedSessions {
    _dir: tempfile::TempDir,
    env: vtcode_commons::env_lock::EnvGuard,
    previous: Option<std::ffi::OsString>,
}

impl IsolatedSessions {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("sessions dir");
        let env = vtcode_commons::env_lock::lock();
        let previous = std::env::var_os(vtcode_core::utils::session_archive::SESSION_DIR_ENV);
        env.set_var(vtcode_core::utils::session_archive::SESSION_DIR_ENV, dir.path());
        Self { _dir: dir, env, previous }
    }
}

impl Drop for IsolatedSessions {
    fn drop(&mut self) {
        self.env
            .restore_var(vtcode_core::utils::session_archive::SESSION_DIR_ENV, self.previous.take());
    }
}

/// A desktop-surface host running the fake agent, with its command and
/// live-event streams.
struct Harness {
    input: mpsc::UnboundedSender<InlineEvent>,
    commands: mpsc::UnboundedReceiver<InlineCommand>,
    live: LiveEventReceiver,
    stop: crate::agent::runloop::unified::stop_requests::StopHandleSlot,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
    painted: Vec<String>,
    events: Vec<ThreadEvent>,
}

impl Harness {
    fn start(workspace: &Path) -> Self {
        let host = new_host_session();
        let (command_sender, commands) = mpsc::unbounded_channel();
        let receiver = host.commands;
        // The host command queue is a blocking channel.
        std::thread::spawn(move || {
            while let Ok(command) = receiver.recv() {
                if command_sender.send(command).is_err() {
                    break;
                }
            }
        });
        let (live_sender, live) = live_event_channel(1024);
        let stop = new_stop_handle_slot();
        let surface = HostSurface::desktop(host.session, live_sender, stop.clone());
        let config = agent_config(workspace);
        let task = tokio::spawn(async move {
            let preset = PresetSpec::for_id(ExternalAcpPresetId::Antigravity);
            run_hosted_session(preset, &config, None, &fake_agent_settings(&[]), None, surface).await
        });
        Self {
            input: host.input,
            commands,
            live,
            stop,
            task,
            painted: Vec::new(),
            events: Vec::new(),
        }
    }

    fn submit(&self, text: &str) {
        self.input
            .send(InlineEvent::Submit(SubmittedInput::new(text.to_string(), Vec::new())))
            .expect("host accepts input");
    }

    fn steer(&self, text: &str) {
        self.input
            .send(InlineEvent::Steer(SubmittedInput::new(text.to_string(), Vec::new())))
            .expect("host accepts steering");
    }

    /// Wait for the next permission overlay, recording painted text.
    async fn next_overlay(&mut self) -> vtcode_ui::tui::app::ListOverlayRequest {
        tokio::time::timeout(DEADLINE, async {
            loop {
                let command = self.commands.recv().await.expect("host is running");
                if let InlineCommand::ShowTransient { request } = command {
                    if let TransientRequest::List(list) = *request {
                        return list;
                    }
                } else {
                    self.record(&command);
                }
            }
        })
        .await
        .expect("a permission overlay is shown")
    }

    /// Wait for a live event matching `done`, keeping every event.
    async fn events_until(&mut self, done: impl Fn(&ThreadEvent) -> bool) {
        tokio::time::timeout(DEADLINE, async {
            loop {
                let event = self.live.recv().await.expect("live stream open").event().clone();
                let finished = done(&event);
                self.events.push(event);
                if finished {
                    return;
                }
            }
        })
        .await
        .expect("the expected live event arrives");
    }

    fn drain_painted(&mut self) {
        while let Ok(command) = self.commands.try_recv() {
            self.record(&command);
        }
    }

    fn record(&mut self, command: &InlineCommand) {
        let text =
            |segments: &[InlineSegment]| segments.iter().map(|segment| segment.text.as_str()).collect::<String>();
        match command {
            InlineCommand::AppendLine { segments, .. } => self.painted.push(text(segments)),
            InlineCommand::Diagnostic(diagnostic) => self.painted.push(diagnostic.summary.clone()),
            InlineCommand::ReplaceLast { lines, .. } => self.painted.extend(lines.iter().map(|line| text(line))),
            InlineCommand::AppendLines { lines } => {
                self.painted.extend(lines.iter().map(|line| text(&line.segments)));
            }
            _ => {}
        }
    }

    async fn exit(mut self) -> (Vec<ThreadEvent>, Vec<String>) {
        let _ = self.input.send(InlineEvent::Exit);
        fire_exit_signal(&self.stop);
        tokio::time::timeout(DEADLINE, &mut self.task)
            .await
            .expect("host exits")
            .expect("host task")
            .expect("host session");
        while let Some(event) = self.live.recv().await {
            self.events.push(event.event().clone());
        }
        self.drain_painted();
        (self.events, self.painted)
    }
}

fn answer(harness: &Harness, selection: InlineListSelection) {
    harness
        .input
        .send(InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(selection))))
        .expect("host accepts the answer");
}

fn is_turn_end(event: &ThreadEvent) -> bool {
    matches!(event, ThreadEvent::TurnCompleted(_) | ThreadEvent::TurnFailed(_))
}

fn kinds(events: &[ThreadEvent]) -> Vec<&'static str> {
    events
        .iter()
        .filter_map(|event| match event {
            ThreadEvent::ThreadStarted(_) => Some("thread.started"),
            ThreadEvent::TurnStarted(_) => Some("turn.started"),
            ThreadEvent::PermissionRequested(_) => Some("permission.requested"),
            ThreadEvent::PermissionResolved(_) => Some("permission.resolved"),
            ThreadEvent::TurnCompleted(_) => Some("turn.completed"),
            ThreadEvent::TurnFailed(_) => Some("turn.failed"),
            ThreadEvent::ThreadCompleted(_) => Some("thread.completed"),
            _ => None,
        })
        .collect()
}

/// Concatenate every canonical `events.jsonl` under the isolated session
/// root and the workspace session tree (the run id is fresh per session).
fn session_event_log_text(isolated_root: &Path, workspace: &Path) -> String {
    fn collect(dir: &Path, out: &mut String) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect(&path, out);
            } else if path.file_name().is_some_and(|name| name == "events.jsonl") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push_str(&text);
                }
            }
        }
    }
    let mut text = String::new();
    collect(isolated_root, &mut text);
    collect(&workspace.join(".vtcode").join("sessions"), &mut text);
    text
}

fn completed_messages(events: &[ThreadEvent]) -> Vec<String> {
    events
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
#[serial]
async fn external_acp_host_streams_a_turn_and_answers_the_permission_overlay() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP host test");
        return;
    }
    let _sessions = IsolatedSessions::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let mut harness = Harness::start(workspace.path());

    // A local command still closes its turn for the desktop host.
    harness.submit("/help");
    harness.events_until(is_turn_end).await;
    harness.submit("create notes");
    let overlay = harness.next_overlay().await;
    let titles: Vec<&str> = overlay.items.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["Allow", "Deny"]);
    assert_eq!(overlay.selected, Some(InlineListSelection::ToolApprovalDenyOnce));
    answer(&harness, InlineListSelection::ToolApproval(true));
    harness.events_until(is_turn_end).await;
    let (events, painted) = harness.exit().await;

    assert_eq!(
        kinds(&events),
        [
            "thread.started",
            "turn.started",
            "turn.completed",
            "turn.started",
            "permission.requested",
            "permission.resolved",
            "turn.completed",
            "thread.completed",
        ]
    );
    let resolved = events.iter().find_map(|event| match event {
        ThreadEvent::PermissionResolved(resolved) => Some(resolved.decision),
        _ => None,
    });
    assert_eq!(resolved, Some(PermissionDecision::Allow));
    assert_eq!(completed_messages(&events), ["Working", " done"]);
    let transcript = painted.join("\n");
    for expected in [
        "VT Code commands:",
        "create notes",
        "Working",
        "touch notes.txt",
        "done",
    ] {
        assert!(transcript.contains(expected), "missing {expected:?} in:\n{transcript}");
    }

    // The same lifecycle reached the canonical session event log.
    let log = session_event_log_text(_sessions._dir.path(), workspace.path());
    assert!(log.contains("thread.started"), "event log missing thread.started:\n{log}");
    assert!(log.contains("fake-session-1"), "event log missing the agent thread id:\n{log}");
    assert!(log.contains("turn.completed"), "event log missing turn.completed:\n{log}");
}

#[tokio::test]
#[serial]
async fn external_acp_host_stop_cancels_the_turn_and_closes_its_permission_overlay() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP host test");
        return;
    }
    let _sessions = IsolatedSessions::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let mut harness = Harness::start(workspace.path());

    harness.submit("create notes");
    harness.next_overlay().await;
    // The desktop stop button: published handles, turns marked ready.
    assert!(fire_stop_signal(&harness.stop), "the host published its stop handles");
    harness.events_until(is_turn_end).await;
    let closed = tokio::time::timeout(DEADLINE, async {
        loop {
            match harness.commands.recv().await {
                Some(InlineCommand::CloseTransient) | None => return,
                Some(command) => harness.record(&command),
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "the overlay of the cancelled request is closed");
    let (events, painted) = harness.exit().await;

    assert_eq!(
        kinds(&events),
        [
            "thread.started",
            "turn.started",
            "permission.requested",
            "permission.resolved",
            "turn.failed",
            "thread.completed",
        ]
    );
    let resolved = events.iter().find_map(|event| match event {
        ThreadEvent::PermissionResolved(resolved) => Some(resolved.decision),
        _ => None,
    });
    assert_eq!(resolved, Some(PermissionDecision::Cancelled));
    let failed = events.iter().find_map(|event| match event {
        ThreadEvent::TurnFailed(failed) => Some(failed.message.clone()),
        _ => None,
    });
    assert_eq!(failed.as_deref(), Some("Turn cancelled."));
    assert!(painted.iter().any(|line| line.contains("Cancelling the turn")), "{painted:?}");
}

/// ACP has no mid-turn steering message: a prompt submitted while a turn
/// runs (the TUI's Steer action) queues and becomes the next turn, in
/// order, instead of being sent concurrently or dropped.
#[tokio::test]
#[serial]
async fn external_acp_host_steered_prompt_queues_and_runs_after_the_turn() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP host test");
        return;
    }
    let _sessions = IsolatedSessions::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let mut harness = Harness::start(workspace.path());

    harness.submit("create notes");
    harness.next_overlay().await;
    harness.steer("create notes");
    answer(&harness, InlineListSelection::ToolApproval(true));
    harness.events_until(is_turn_end).await;

    // The queued prompt starts its own turn and asks permission again.
    harness.next_overlay().await;
    answer(&harness, InlineListSelection::ToolApproval(true));
    harness.events_until(is_turn_end).await;
    let (events, _painted) = harness.exit().await;

    assert_eq!(
        kinds(&events),
        [
            "thread.started",
            "turn.started",
            "permission.requested",
            "permission.resolved",
            "turn.completed",
            "turn.started",
            "permission.requested",
            "permission.resolved",
            "turn.completed",
            "thread.completed",
        ]
    );
    assert_eq!(completed_messages(&events), ["Working", " done", "Working", " done"]);
}

#[tokio::test]
#[serial]
async fn external_acp_host_cleared_queue_starts_no_turn() {
    if !python_available().await {
        eprintln!("python3 not available, skipping external ACP host test");
        return;
    }
    let _sessions = IsolatedSessions::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let mut harness = Harness::start(workspace.path());

    harness.submit("create notes");
    harness.next_overlay().await;
    harness.steer("create notes");
    harness.steer("create notes");
    harness.input.send(InlineEvent::ClearQueue).expect("host accepts the clear");
    answer(&harness, InlineListSelection::ToolApproval(true));
    harness.events_until(is_turn_end).await;
    let (events, _painted) = harness.exit().await;

    let turns = kinds(&events).iter().filter(|kind| **kind == "turn.started").count();
    assert_eq!(turns, 1, "a cleared prompt must not run");
}
