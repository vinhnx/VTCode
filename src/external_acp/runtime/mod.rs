//! Session runtime for external ACP agents: the inline TUI (and VT Code
//! Desktop) host behind `vtcode --provider <preset>`, the line-mode REPL it
//! falls back to without a terminal, and the one-shot `vtcode ask` path.
//!
//! The vendor agent owns its loop, tools, model and credentials; VT Code
//! launches it, relays prompts, renders its `ThreadEvent`s, answers its
//! permission requests (fail-closed) and keeps a session archive whose
//! `external_thread_id` is the ACP session id used to restore it later.

mod commands;
mod console;
mod handler;
mod host;
mod ledger;
mod render;
mod session;
mod turn;

use std::io::{IsTerminal, Write as _};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_client_protocol::v1::schema::StopReason;
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use serde_json::json;
use tokio::sync::mpsc;
use vtcode_commons::provider::ExternalAcpPresetId;
use vtcode_commons::sanitizer::{sanitize_terminal_block, sanitize_terminal_text};
use vtcode_config::AgentExternalAcpConfig;
use vtcode_core::cli::args::{AskCommandOptions, AskOutputFormat};
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::interfaces::session::{PlanningEntrySource, SessionRuntime, SessionRuntimeParams};
use vtcode_core::exec::events::ThreadEvent;
use vtcode_core::llm::provider::{FinishReason, LLMResponse};

use self::commands::{InputAction, classify_input, render_help};
use self::console::ConsoleInput;
use self::handler::PermissionPrompter;
use self::host::HostSurface;
use self::ledger::SessionLedger;
use self::render::TranscriptRenderer;
use self::session::{AgentSession, LaunchPlan};
use self::turn::{TurnAbandoned, TurnObserver, run_turn, stop_reason_notice};
use super::client::SessionRoots;
use super::connection::RpcError;
use super::preset::PresetSpec;
use crate::agent::runloop::ResumeSession;
use crate::harness_session::{HarnessArchiveOwner, should_exit_session};

/// Model recorded in archives when the agent picks its own.
const AGENT_DEFAULT_MODEL_LABEL: &str = "agent-default";

/// [`SessionRuntime`] for one external ACP preset.
pub(crate) struct ExternalAcpSessionRuntime {
    preset: ExternalAcpPresetId,
}

impl ExternalAcpSessionRuntime {
    pub(crate) const fn new(preset: ExternalAcpPresetId) -> Self {
        Self { preset }
    }
}

#[async_trait]
impl SessionRuntime<ResumeSession> for ExternalAcpSessionRuntime {
    async fn run_session(&self, params: SessionRuntimeParams<'_, ResumeSession>) -> Result<()> {
        let settings = external_acp_settings(params.vt_config.as_ref());
        if params.full_auto || params.skip_confirmations {
            // Approval policy belongs to the vendor agent; VT Code never turns
            // its permission requests into automatic approvals.
            eprintln!(
                "Full-auto and skipped confirmations do not apply to {}; its permission requests are still asked.",
                PresetSpec::for_id(self.preset).display_name
            );
        }
        let preset = PresetSpec::for_id(self.preset);
        if !matches!(params.planning_entry_source, PlanningEntrySource::None) {
            eprintln!(
                "VT Code planning mode does not apply to {}; use the agent's own modes instead.",
                preset.display_name
            );
        }
        if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            return host::run_hosted_session(
                preset,
                params.agent_config,
                params.vt_config.as_ref(),
                &settings,
                params.resume,
                HostSurface::terminal(),
            )
            .await;
        }
        run_interactive_session(preset, params.agent_config, &settings, params.resume).await
    }
}

/// Run an external agent session for VT Code Desktop: the host session,
/// live event stream and stop slot come from the desktop service.
pub(crate) async fn run_external_acp_desktop_session(
    preset: ExternalAcpPresetId,
    config: &CoreAgentConfig,
    vt_cfg: Option<&vtcode_config::VTCodeConfig>,
    resume: Option<ResumeSession>,
    session: vtcode_ui::tui::app::InlineSession,
    live_events: vtcode_desktop_protocol::LiveEventSender,
    stop: crate::agent::runloop::unified::stop_requests::StopHandleSlot,
) -> Result<()> {
    host::run_hosted_session(
        PresetSpec::for_id(preset),
        config,
        vt_cfg,
        &external_acp_settings(vt_cfg),
        resume,
        HostSurface::desktop(session, live_events, stop),
    )
    .await
}

/// The error for a VT Code command that cannot drive an external agent.
#[must_use]
pub(crate) fn unsupported_command_error(preset: ExternalAcpPresetId, command: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "`{command}` does not support the external ACP agent `{preset}` yet; use the interactive session or `vtcode ask --provider {preset}`."
    )
}

fn external_acp_settings(vt_cfg: Option<&vtcode_config::VTCodeConfig>) -> AgentExternalAcpConfig {
    vt_cfg.map(|config| config.agent.external_acp.clone()).unwrap_or_default()
}

fn archive_owner<'a>(preset: &'a PresetSpec, settings: &'a AgentExternalAcpConfig) -> HarnessArchiveOwner<'a> {
    HarnessArchiveOwner {
        provider_id: preset.id.as_str(),
        label: preset.display_name,
        model: settings
            .model
            .as_deref()
            .filter(|model| !model.trim().is_empty())
            .unwrap_or(AGENT_DEFAULT_MODEL_LABEL),
    }
}

fn session_roots(config: &CoreAgentConfig) -> SessionRoots {
    SessionRoots {
        cwd: config.workspace.clone(),
        additional_directories: Vec::new(),
        // VT Code's MCP servers are not forwarded in v1: their env and headers
        // can carry credentials the vendor agent must not receive.
        mcp_servers: Vec::new(),
    }
}

/// Forward each Ctrl+C as one interrupt. Listening replaces the default
/// SIGINT exit for the rest of the process, so every wait in these runtimes
/// also watches this channel.
fn spawn_interrupt_listener() -> (mpsc::UnboundedReceiver<()>, tokio::task::JoinHandle<()>) {
    let (interrupt_tx, interrupt_rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        while tokio::signal::ctrl_c().await.is_ok() {
            if interrupt_tx.send(()).is_err() {
                break;
            }
        }
    });
    (interrupt_rx, task)
}

fn can_prompt() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// Launch the agent and open (or restore) its session. Ctrl+C ends startup:
/// the handshake and a `session/load` replay wait on the agent, and once the
/// interrupt listener runs nothing else would stop a stuck agent. Dropping a
/// half-started session kills the agent process.
async fn start_session(
    preset: &'static PresetSpec,
    config: &CoreAgentConfig,
    settings: &AgentExternalAcpConfig,
    prompter: Option<PermissionPrompter>,
    restore_id: Option<&str>,
    interrupts: &mut mpsc::UnboundedReceiver<()>,
) -> Result<AgentSession> {
    let plan = LaunchPlan::resolve(preset, settings, std::env::vars_os())?;
    let startup = async {
        let mut session = AgentSession::launch(preset, plan, &config.workspace, prompter).await?;
        session.open(&session_roots(config), restore_id).await?;
        Ok(session)
    };
    until_interrupted(preset.display_name, interrupts, startup).await
}

/// How long a permission question waits for an answer before it rejects.
fn permission_timeout(settings: &AgentExternalAcpConfig) -> Duration {
    Duration::from_secs(settings.permission_timeout_secs.max(1))
}

/// Line mode asks on the terminal, when there is one to ask on.
fn console_prompter(
    console: Option<Arc<ConsoleInput>>,
    settings: &AgentExternalAcpConfig,
) -> Option<PermissionPrompter> {
    console.map(|console| PermissionPrompter::new(console, permission_timeout(settings)))
}

/// Line mode shows launch notices on stderr, before the first turn.
fn print_launch_notices(session: &mut AgentSession) {
    for notice in session.launch_notices.drain(..) {
        eprintln!("{notice}");
    }
}

/// Run `step`, ending it with an error on the first Ctrl+C.
async fn until_interrupted<T>(
    agent: &str,
    interrupts: &mut mpsc::UnboundedReceiver<()>,
    step: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        Some(()) = interrupts.recv() => bail!("{agent} startup interrupted"),
        result = step => result,
    }
}

/// Restore target for an archived session: only this preset's own sessions
/// carry an id it can restore. A fork always starts a fresh agent session.
fn restore_id<'a>(preset: &PresetSpec, resume: Option<&'a ResumeSession>) -> Option<&'a str> {
    let resume = resume.filter(|resume| !resume.is_fork())?;
    let metadata = &resume.snapshot().metadata;
    restorable_session_id(preset, &metadata.provider, metadata.external_thread_id.as_deref())
}

#[must_use]
fn restorable_session_id<'a>(preset: &PresetSpec, provider: &str, external_id: Option<&'a str>) -> Option<&'a str> {
    if !provider.trim().eq_ignore_ascii_case(preset.id.as_str()) {
        return None;
    }
    external_id.map(str::trim).filter(|id| !id.is_empty())
}

async fn run_interactive_session(
    preset: &'static PresetSpec,
    config: &CoreAgentConfig,
    settings: &AgentExternalAcpConfig,
    resume: Option<ResumeSession>,
) -> Result<()> {
    let console = Arc::new(ConsoleInput::from_stdin());
    let (mut interrupts, interrupt_task) = spawn_interrupt_listener();
    let result = interactive_loop(preset, config, settings, resume, &console, &mut interrupts).await;
    interrupt_task.abort();
    result
}

async fn interactive_loop(
    preset: &'static PresetSpec,
    config: &CoreAgentConfig,
    settings: &AgentExternalAcpConfig,
    resume: Option<ResumeSession>,
    console: &Arc<ConsoleInput>,
    interrupts: &mut mpsc::UnboundedReceiver<()>,
) -> Result<()> {
    let label = preset.display_name;
    let owner = archive_owner(preset, settings);
    let prompt_console = can_prompt().then(|| Arc::clone(console));
    let restore = restore_id(preset, resume.as_ref());
    let prompter = console_prompter(prompt_console, settings);
    let mut session = start_session(preset, config, settings, prompter, restore, interrupts).await?;
    let mut notices = std::mem::take(&mut session.launch_notices);
    let ledger = SessionLedger::open(config, owner, &session, resume.as_ref(), &mut notices).await;
    for notice in &notices {
        eprintln!("{notice}");
    }
    let mut ledger = match ledger {
        Ok(ledger) => ledger,
        Err(error) => {
            session.close().await;
            return Err(error);
        }
    };

    println!("{}", session_banner(&session));
    println!("Type `exit` or `/exit` to end the session, `/help` for commands. Ctrl+C cancels a running turn.");
    let mut renderer = TranscriptRenderer::default();
    loop {
        print!("> ");
        let _ = std::io::stdout().flush();
        let line = tokio::select! {
            line = console.next_line() => line,
            Some(()) = interrupts.recv() => None,
        };
        let Some(input) = line else {
            println!();
            break;
        };
        let input = input.trim();
        if input.is_empty() {
            continue;
        }
        if should_exit_session(input) {
            break;
        }
        match classify_input(input, &session.handler.metadata().available_commands) {
            InputAction::Help => {
                print!("{}", render_help(label, &session.handler.metadata().available_commands));
                continue;
            }
            InputAction::Unknown(name) => {
                eprintln!(
                    "Unknown command `/{}`; it was not sent to {label}. Type /help to list commands.",
                    sanitize_terminal_text(&name, 80)
                );
                continue;
            }
            InputAction::Forward => {}
        }

        ledger.record_prompt(input);
        let mut observer = LineObserver { renderer: Some(&mut renderer) };
        let turn = run_turn(&mut session, input.to_string(), &mut observer, interrupts).await;
        print_stdout(&renderer.finish());
        match turn {
            Ok(output) => {
                if let Some(notice) = stop_reason_notice(label, output.stop_reason) {
                    eprintln!("{notice}");
                }
                ledger.record_reply(output.text);
            }
            Err(error) => {
                eprintln!("{label}: {}", sanitize_terminal_block(&format!("{error:#}")));
                if session_is_finished(&error) {
                    break;
                }
            }
        }
    }

    session.close().await;
    ledger.finish();
    Ok(())
}

/// "<agent> (<name> <version>) session: <id>", neutralized for display.
fn session_banner(session: &AgentSession) -> String {
    let agent_version = session
        .client
        .agent()
        .info
        .as_ref()
        .map(|info| {
            format!(" ({} {})", sanitize_terminal_text(&info.name, 80), sanitize_terminal_text(&info.version, 40))
        })
        .unwrap_or_default();
    format!(
        "{}{agent_version} session: {}",
        session.client.preset().display_name,
        sanitize_terminal_text(&session.session_id, 200)
    )
}

/// Line mode: events print through the transcript renderer (when the caller
/// shows a transcript) and notices go to stderr.
struct LineObserver<'a> {
    renderer: Option<&'a mut TranscriptRenderer>,
}

impl TurnObserver for LineObserver<'_> {
    fn event(&mut self, event: &ThreadEvent) {
        if let Some(renderer) = self.renderer.as_deref_mut() {
            print_stdout(&renderer.render(event));
        }
    }

    fn notice(&mut self, notice: &str) {
        eprintln!("\n{notice}");
    }
}

/// Whether a turn error leaves the session unusable: the connection failed
/// or the agent ignored a cancel. Other errors (for example a model the
/// account cannot use) fail only that turn.
fn session_is_finished(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.downcast_ref::<TurnAbandoned>().is_some()
            || matches!(cause.downcast_ref::<RpcError>(), Some(RpcError::Transport(_)))
    })
}

/// The outcome of one turn in a fresh session (the `ask` and `exec` paths).
struct OneShotTurn {
    text: String,
    stop_reason: StopReason,
    model: String,
}

/// Run one turn in a fresh agent session. Permission prompts are offered on
/// the terminal only when the prompt did not consume stdin, so a piped
/// prompt can never be mistaken for a permission answer.
async fn run_one_shot_turn(
    preset: &'static PresetSpec,
    config: &CoreAgentConfig,
    vt_cfg: Option<&vtcode_config::VTCodeConfig>,
    prompt_text: String,
    prompt_from_stdin: bool,
) -> Result<OneShotTurn> {
    let settings = external_acp_settings(vt_cfg);
    let console = (!prompt_from_stdin && can_prompt()).then(|| Arc::new(ConsoleInput::from_stdin()));
    let (mut interrupts, interrupt_task) = spawn_interrupt_listener();
    let output = async {
        let prompter = console_prompter(console, &settings);
        let mut session = start_session(preset, config, &settings, prompter, None, &mut interrupts).await?;
        print_launch_notices(&mut session);
        let output = run_turn(&mut session, prompt_text, &mut LineObserver { renderer: None }, &mut interrupts).await;
        session.close().await;
        output
    }
    .await;
    interrupt_task.abort();
    let output = output?;

    if output.stop_reason == StopReason::Cancelled {
        bail!("{} turn cancelled", preset.display_name);
    }
    if let Some(notice) = stop_reason_notice(preset.display_name, output.stop_reason) {
        eprintln!("{notice}");
    }
    Ok(OneShotTurn {
        text: output.text,
        stop_reason: output.stop_reason,
        model: archive_owner(preset, &settings).model.to_string(),
    })
}

/// The JSON envelope both one-shot commands emit with `--json`.
fn oneshot_json_payload(preset: &PresetSpec, turn: &OneShotTurn) -> serde_json::Value {
    let response = LLMResponse {
        content: Some(turn.text.clone()),
        model: turn.model.clone(),
        tool_calls: None,
        usage: None,
        finish_reason: finish_reason(turn.stop_reason),
        reasoning: None,
        reasoning_details: None,
        organization_id: None,
        request_id: None,
        tool_references: Vec::new(),
        compaction: None,
    };
    json!({
        "response": response,
        "provider": { "kind": preset.id.as_str(), "model": turn.model },
    })
}

fn print_oneshot_text(text: &str) {
    if std::io::stdout().is_terminal() {
        println!("{}", sanitize_terminal_block(text));
    } else {
        println!("{text}");
    }
}

/// `vtcode ask --provider <preset>`: one turn in a fresh session.
pub(crate) async fn handle_external_acp_ask_command(
    preset: ExternalAcpPresetId,
    config: CoreAgentConfig,
    prompt: Vec<String>,
    vt_cfg: Option<&vtcode_config::VTCodeConfig>,
    options: AskCommandOptions,
) -> Result<()> {
    let prompt_text = prompt.join(" ").trim().to_string();
    if prompt_text.is_empty() {
        bail!("Prompt is empty. Provide text after `vtcode ask`.");
    }
    let preset = PresetSpec::for_id(preset);
    let turn = run_one_shot_turn(preset, &config, vt_cfg, prompt_text, false).await?;

    if let Some(AskOutputFormat::Json) = options.output_format {
        let mut stdout = std::io::stdout().lock();
        serde_json::to_writer_pretty(&mut stdout, &oneshot_json_payload(preset, &turn))?;
        writeln!(stdout)?;
        return Ok(());
    }
    print_oneshot_text(&turn.text);
    Ok(())
}

/// Output shaping for `vtcode exec --provider <preset>`.
pub(crate) struct ExternalAcpExecOptions {
    pub json: bool,
    pub last_message_file: Option<PathBuf>,
    pub prompt_from_stdin: bool,
}

/// `vtcode exec --provider <preset> "<prompt>"`: the `ask` path with exec
/// output shaping. The vendor agent owns tool execution and permissions;
/// without a terminal its permission requests are rejected, never approved.
pub(crate) async fn handle_external_acp_exec_command(
    preset: ExternalAcpPresetId,
    config: CoreAgentConfig,
    vt_cfg: Option<&vtcode_config::VTCodeConfig>,
    prompt: String,
    options: ExternalAcpExecOptions,
) -> Result<()> {
    let prompt_text = prompt.trim().to_string();
    if prompt_text.is_empty() {
        bail!("Prompt is empty. Provide a prompt argument or pipe stdin.");
    }
    let preset = PresetSpec::for_id(preset);
    let turn = run_one_shot_turn(preset, &config, vt_cfg, prompt_text, options.prompt_from_stdin).await?;

    if let Some(path) = &options.last_message_file {
        std::fs::write(path, &turn.text)
            .with_context(|| format!("failed to write last-message file `{}`", path.display()))?;
    }
    if options.json {
        let mut stdout = std::io::stdout().lock();
        serde_json::to_writer_pretty(&mut stdout, &oneshot_json_payload(preset, &turn))?;
        writeln!(stdout)?;
        return Ok(());
    }
    print_oneshot_text(&turn.text);
    Ok(())
}

fn print_stdout(text: &str) {
    if text.is_empty() {
        return;
    }
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}

fn finish_reason(stop_reason: StopReason) -> FinishReason {
    match stop_reason {
        StopReason::MaxTokens | StopReason::MaxTurnRequests => FinishReason::Length,
        StopReason::Refusal => FinishReason::Refusal,
        _ => FinishReason::Stop,
    }
}

#[cfg(test)]
mod tests;
