//! Session runtime for external ACP agents: the line-mode REPL behind
//! `vtcode --provider <preset>` and the one-shot `vtcode ask` path.
//!
//! The vendor agent owns its loop, tools, model and credentials; VT Code
//! launches it, relays prompts, renders its `ThreadEvent`s, answers its
//! permission requests (fail-closed) and keeps a session archive whose
//! `external_thread_id` is the ACP session id used to restore it later.

mod console;
mod handler;
mod render;
mod session;
mod turn;

use std::io::{IsTerminal, Write as _};
use std::sync::Arc;
use std::time::Duration;

use agent_client_protocol::v1::schema::{AvailableCommand, StopReason};
use anyhow::{Result, bail};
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
use vtcode_core::llm::provider::{FinishReason, LLMResponse, MessageRole};
use vtcode_core::utils::session_archive::{SessionArchive, SessionMessage, history_persistence_enabled};

use self::console::ConsoleInput;
use self::handler::PermissionPrompter;
use self::render::TranscriptRenderer;
use self::session::{AgentSession, LaunchPlan, SessionOrigin};
use self::turn::{TurnAbandoned, run_turn, stop_reason_notice};
use super::client::SessionRoots;
use super::connection::RpcError;
use super::preset::PresetSpec;
use crate::agent::runloop::ResumeSession;
use crate::harness_session::{
    HarnessArchiveOwner, create_harness_archive, finalize_archive, harness_archive_metadata, persist_archive_progress,
    should_exit_session,
};

/// Model recorded in archives when the agent picks its own.
const AGENT_DEFAULT_MODEL_LABEL: &str = "agent-default";
const COMMAND_DESCRIPTION_MAX_CHARS: usize = 120;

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
        run_interactive_session(
            PresetSpec::for_id(self.preset),
            params.agent_config,
            &settings,
            params.planning_entry_source,
            params.resume,
        )
        .await
    }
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
    console: Option<Arc<ConsoleInput>>,
    restore_id: Option<&str>,
    interrupts: &mut mpsc::UnboundedReceiver<()>,
) -> Result<AgentSession> {
    let plan = LaunchPlan::resolve(preset, settings, std::env::vars_os())?;
    let prompter = console
        .map(|console| PermissionPrompter::new(console, Duration::from_secs(settings.permission_timeout_secs.max(1))));
    let startup = async {
        let mut session = AgentSession::launch(preset, plan, &config.workspace, prompter).await?;
        session.open(&session_roots(config), restore_id).await?;
        Ok(session)
    };
    until_interrupted(preset.display_name, interrupts, startup).await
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
    planning_entry_source: PlanningEntrySource,
    resume: Option<ResumeSession>,
) -> Result<()> {
    let label = preset.display_name;
    if !matches!(planning_entry_source, PlanningEntrySource::None) {
        eprintln!("VT Code planning mode does not apply to {label}; use the agent's own modes instead.");
    }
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
    let mut session = start_session(preset, config, settings, prompt_console, restore, interrupts).await?;
    if let SessionOrigin::Replaced { reason } = &session.origin {
        eprintln!(
            "Could not restore the {label} session ({}); started a new one. Earlier turns stay in VT Code's archive, but {label} will not see them.",
            sanitize_terminal_text(reason, 300)
        );
    }

    let history_enabled = history_persistence_enabled();
    let (mut archive, mut messages) = match &resume {
        None => (create_harness_archive(config, owner, &session.session_id, history_enabled, None).await?, Vec::new()),
        Some(resume) if resume.is_fork() => {
            eprintln!("{label} starts the fork as a new session; it will not see the earlier turns.");
            let messages = if resume.summarize_fork() {
                Vec::new()
            } else {
                resume.history().iter().map(SessionMessage::from).collect()
            };
            let suffix = resume.custom_suffix().map(ToOwned::to_owned);
            (create_harness_archive(config, owner, &session.session_id, history_enabled, suffix).await?, messages)
        }
        Some(resume) => (
            history_enabled.then(|| {
                SessionArchive::resume_from_listing(
                    resume.listing(),
                    harness_archive_metadata(config, owner, &session.session_id),
                )
            }),
            resume.history().iter().map(SessionMessage::from).collect(),
        ),
    };
    let mut turn_number = messages.len() / 2;

    let agent_version = session
        .client
        .agent()
        .info
        .as_ref()
        .map(|info| {
            format!(" ({} {})", sanitize_terminal_text(&info.name, 80), sanitize_terminal_text(&info.version, 40))
        })
        .unwrap_or_default();
    println!("{label}{agent_version} session: {}", sanitize_terminal_text(&session.session_id, 200));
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

        messages.push(SessionMessage::new(MessageRole::User, input.to_string()));
        let mut render = |event: &ThreadEvent| print_stdout(&renderer.render(event));
        let turn = run_turn(&mut session, input.to_string(), &mut render, interrupts).await;
        print_stdout(&renderer.finish());
        match turn {
            Ok(output) => {
                if let Some(notice) = stop_reason_notice(label, output.stop_reason) {
                    eprintln!("{notice}");
                }
                messages.push(SessionMessage::new(MessageRole::Assistant, output.text));
                turn_number += 1;
                if let Some(warning) = persist_archive_progress(archive.as_ref(), &messages, turn_number, label) {
                    tracing::warn!("{warning}");
                }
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
    if let Some(warning) = finalize_archive(archive.take(), messages, label) {
        tracing::warn!("{warning}");
    }
    Ok(())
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

/// How the REPL treats a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum InputAction {
    /// Send to the agent as a prompt.
    Forward,
    /// VT Code's local `/help`.
    Help,
    /// A `/command` neither VT Code nor the agent offers; never sent.
    Unknown(String),
}

/// VT Code's own commands run locally; a `/command` the agent advertised is
/// forwarded as prompt text; any other `/name` is refused locally so a typo
/// never reaches the agent as a prompt. Text such as `/path/to/file` is not
/// a command and is forwarded.
#[must_use]
pub(super) fn classify_input(input: &str, agent_commands: &[AvailableCommand]) -> InputAction {
    let Some(rest) = input.trim_start().strip_prefix('/') else {
        return InputAction::Forward;
    };
    let name = rest.split_whitespace().next().unwrap_or_default();
    let is_command_name = !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'));
    if !is_command_name {
        return InputAction::Forward;
    }
    if name == "help" {
        return InputAction::Help;
    }
    if agent_commands.iter().any(|command| command.name == name) {
        return InputAction::Forward;
    }
    InputAction::Unknown(name.to_string())
}

fn render_help(label: &str, agent_commands: &[AvailableCommand]) -> String {
    let mut help =
        String::from("VT Code commands:\n  /help  show this list\n  /exit  end the session (also /quit, exit, quit)\n");
    if agent_commands.is_empty() {
        help.push_str(&format!("{label} has not advertised any commands.\n"));
        return help;
    }
    help.push_str(&format!("{label} commands (sent to the agent):\n"));
    for command in agent_commands {
        help.push_str(&format!(
            "  /{}  {}\n",
            sanitize_terminal_text(&command.name, 60),
            sanitize_terminal_text(&command.description, COMMAND_DESCRIPTION_MAX_CHARS)
        ));
    }
    help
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
    let settings = external_acp_settings(vt_cfg);
    let console = can_prompt().then(|| Arc::new(ConsoleInput::from_stdin()));
    let (mut interrupts, interrupt_task) = spawn_interrupt_listener();
    let output = async {
        let mut session = start_session(preset, &config, &settings, console, None, &mut interrupts).await?;
        let output = run_turn(&mut session, prompt_text, &mut |_: &ThreadEvent| {}, &mut interrupts).await;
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
    if let Some(AskOutputFormat::Json) = options.output_format {
        let model = archive_owner(preset, &settings).model.to_string();
        let response = LLMResponse {
            content: Some(output.text),
            model: model.clone(),
            tool_calls: None,
            usage: None,
            finish_reason: finish_reason(output.stop_reason),
            reasoning: None,
            reasoning_details: None,
            organization_id: None,
            request_id: None,
            tool_references: Vec::new(),
            compaction: None,
        };
        let payload = json!({
            "response": response,
            "provider": { "kind": preset.id.as_str(), "model": model },
        });
        let mut stdout = std::io::stdout().lock();
        serde_json::to_writer_pretty(&mut stdout, &payload)?;
        writeln!(stdout)?;
        return Ok(());
    }
    if std::io::stdout().is_terminal() {
        println!("{}", sanitize_terminal_block(&output.text));
    } else {
        println!("{}", output.text);
    }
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
