//! Full-screen host for external ACP agents: the inline TUI on a terminal and
//! the VT Code Desktop host session.
//!
//! Both surfaces share one driver. It paints the agent's `ThreadEvent`s into
//! the transcript, forwards the same events (plus turn lifecycle) to a
//! desktop live stream, answers permission requests through the approval
//! overlay, and maps stop requests (Ctrl+C, the desktop stop button) onto
//! the runtime's interrupt channel: the first cancels the turn, a second
//! abandons a turn the agent does not wind down and ends the session.

mod chrome;
mod lifecycle;
mod painter;
mod permission;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow};
use tokio::sync::{Notify, mpsc};
use vtcode_commons::sanitizer::sanitize_terminal_text;
use vtcode_commons::ui_protocol::ProgressPhase;
use vtcode_config::AgentExternalAcpConfig;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::exec::events::{ThreadCompletionSubtype, ThreadEvent, ThreadStartedEvent, TurnStartedEvent};
use vtcode_desktop_protocol::LiveEventSender;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{InlineEvent, InlineHandle, InlineSession, TransientEvent, TransientSubmission};

use self::chrome::{slash_palette, status_line};
use self::lifecycle::{thread_completed, turn_completed, turn_end_event, turn_failed};
use self::painter::{Painter, SharedPainter};
use self::permission::PermissionDesk;
use super::handler::{HostPermissionRequest, PermissionPrompter};
use super::ledger::SessionLedger;
use super::session::AgentSession;
use super::turn::{TurnOutput, run_turn, stop_reason_notice};
use super::{
    InputAction, archive_owner, classify_input, permission_timeout, render_help, restore_id, session_banner,
    session_is_finished, start_session,
};
use crate::agent::runloop::ResumeSession;
use crate::agent::runloop::unified::run_loop_context::TurnRunId;
use crate::agent::runloop::unified::session_setup::{SessionUiLaunchOptions, initialize_session_shell};
use crate::agent::runloop::unified::state::CtrlCState;
use crate::agent::runloop::unified::stop_requests::{
    StopHandleSlot, mark_host_turns_ready, publish_stop_handles, request_local_exit, wait_for_stop,
};
use crate::agent::runloop::unified::{HarnessEventEmitter, resolve_event_log_path};
use crate::external_acp::preset::PresetSpec;
use crate::harness_session::should_exit_session;

/// How long an exit waits for a cancelled turn before abandoning it.
const EXIT_GRACE: Duration = Duration::from_secs(2);
/// How long teardown waits for the TUI task to restore the terminal.
const TUI_EXIT_TIMEOUT: Duration = Duration::from_millis(1500);

/// Where the host draws.
pub(super) struct HostSurface {
    /// A pre-created host session (VT Code Desktop); `None` spawns the TUI.
    session: Option<InlineSession>,
    live: Option<LiveEventSender>,
    stop: Option<StopHandleSlot>,
}

impl HostSurface {
    pub(super) const fn terminal() -> Self {
        Self { session: None, live: None, stop: None }
    }

    pub(super) const fn desktop(session: InlineSession, live: LiveEventSender, stop: StopHandleSlot) -> Self {
        Self {
            session: Some(session),
            live: Some(live),
            stop: Some(stop),
        }
    }
}

/// Run one session on `surface` until the user exits or the agent goes away.
pub(super) async fn run_hosted_session(
    preset: &'static PresetSpec,
    config: &CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    settings: &AgentExternalAcpConfig,
    resume: Option<ResumeSession>,
    surface: HostSurface,
) -> Result<()> {
    let HostSurface { session, live, stop } = surface;
    // Settings controls belong to the unified runloop; nothing reads them here.
    let (settings_sender, _settings_receiver) = mpsc::unbounded_channel();
    let shell = initialize_session_shell(
        config,
        vt_cfg,
        SessionUiLaunchOptions {
            session_archive: None,
            full_auto: false,
            // The vendor agent owns approval policy; its questions are always asked.
            skip_confirmations: false,
            steering_sender: None,
            stop_slot: stop.clone(),
            settings_sender,
            host_session: session,
        },
    )
    .await?;
    if let Some(slot) = &stop {
        publish_stop_handles(slot, &shell.ctrl_c_state, &shell.ctrl_c_notify);
    }
    let terminal_enabled = shell.terminal_enabled;
    let (permission_sender, permissions) = mpsc::unbounded_channel();
    let (interrupt_sender, mut interrupts) = mpsc::unbounded_channel();
    let mut host = Host {
        preset,
        painter: SharedPainter(Arc::new(Mutex::new(Painter::new(shell.handle.clone(), live)))),
        handle: shell.handle,
        ui: shell.session,
        ui_closed: false,
        state: shell.ctrl_c_state,
        notify: shell.ctrl_c_notify,
        desk: PermissionDesk::default(),
        permissions,
        interrupt_sender,
        queued: VecDeque::new(),
    };
    let prompter = PermissionPrompter::host(permission_sender, permission_timeout(settings));
    let result = host
        .run(config, vt_cfg, settings, resume, prompter, stop.as_ref(), &mut interrupts)
        .await;
    if let Err(error) = &result {
        host.painter
            .with(|painter| painter.line(MessageStyle::Error, &format!("{error:#}")));
    }
    host.teardown(terminal_enabled).await;
    result
}

struct Host {
    preset: &'static PresetSpec,
    painter: SharedPainter,
    handle: InlineHandle,
    ui: InlineSession,
    /// The UI input channel closed: the host went away.
    ui_closed: bool,
    state: Arc<CtrlCState>,
    notify: Arc<Notify>,
    desk: PermissionDesk,
    permissions: mpsc::UnboundedReceiver<HostPermissionRequest>,
    /// Feeds the runtime's interrupt channel: one send per stop request.
    interrupt_sender: mpsc::UnboundedSender<()>,
    /// Prompts submitted while a turn ran; each becomes a later turn.
    queued: VecDeque<vtcode_ui::tui::queue::QueueEntrySnapshot>,
}

/// How a turn ended, from the host's side.
struct TurnRun {
    result: Result<TurnOutput>,
    /// The user asked to end the session while the turn ran.
    exit_requested: bool,
}

impl Host {
    async fn run(
        &mut self,
        config: &CoreAgentConfig,
        vt_cfg: Option<&VTCodeConfig>,
        settings: &AgentExternalAcpConfig,
        resume: Option<ResumeSession>,
        prompter: PermissionPrompter,
        stop: Option<&StopHandleSlot>,
        interrupts: &mut mpsc::UnboundedReceiver<()>,
    ) -> Result<()> {
        let label = self.preset.display_name;
        self.handle.set_message_labels(Some(label.to_string()), None);
        self.paint(MessageStyle::Info, &format!("Starting {label}..."));
        let restore = restore_id(self.preset, resume.as_ref());
        let mut agent = {
            let _progress = self.handle.begin_progress(ProgressPhase::Initializing);
            tokio::select! {
                biased;
                () = wait_for_stop(&self.state, &self.notify) => Err(anyhow!("{label} startup interrupted")),
                started = start_session(
                    self.preset, config, settings, Some(prompter), restore, interrupts,
                ) => started,
            }?
        };
        if let Some(slot) = stop {
            mark_host_turns_ready(slot);
        }
        let mut notices = std::mem::take(&mut agent.launch_notices);
        let ledger =
            SessionLedger::open(config, archive_owner(self.preset, settings), &agent, resume.as_ref(), &mut notices)
                .await;
        for notice in &notices {
            self.paint(MessageStyle::Warning, notice);
        }
        let mut ledger = match ledger {
            Ok(ledger) => ledger,
            Err(error) => {
                agent.close().await;
                return Err(error);
            }
        };
        let emitter = match open_host_event_log(config, vt_cfg).await {
            Ok(emitter) => emitter,
            Err(error) => {
                agent.close().await;
                return Err(error);
            }
        };
        self.painter.with(|painter| painter.set_log_emitter(emitter));
        self.painter.with(|painter| {
            painter.publish(&ThreadEvent::ThreadStarted(ThreadStartedEvent { thread_id: agent.session_id.clone() }));
        });
        self.paint(MessageStyle::Info, &session_banner(&agent));
        self.paint(
            MessageStyle::Info,
            "Type /help for commands, /exit to end the session. Ctrl+C cancels a running turn.",
        );

        let mut turns = 0_usize;
        let mut subtype = ThreadCompletionSubtype::Success;
        loop {
            self.refresh_session_chrome(&agent);
            let Some(input) = self.next_input().await else {
                break;
            };
            if should_exit_session(&input) {
                self.publish_local_turn();
                break;
            }
            let metadata = agent.handler.metadata();
            match classify_input(&input, &metadata.available_commands) {
                InputAction::Help => {
                    self.painter.with(|painter| {
                        painter.line(MessageStyle::Info, render_help(label, &metadata.available_commands).trim_end())
                    });
                    self.publish_local_turn();
                    continue;
                }
                InputAction::Unknown(name) => {
                    self.paint(
                        MessageStyle::Warning,
                        &format!(
                            "Unknown command `/{}`; it was not sent to {label}. Type /help to list commands.",
                            sanitize_terminal_text(&name, 80)
                        ),
                    );
                    self.publish_local_turn();
                    continue;
                }
                InputAction::Forward => {}
            }

            self.paint(MessageStyle::User, &sanitize_terminal_text(&input, usize::MAX));
            ledger.record_prompt(&input);
            self.painter
                .with(|painter| painter.publish(&ThreadEvent::TurnStarted(TurnStartedEvent::default())));
            let run = {
                let _progress = self.handle.begin_progress(ProgressPhase::WaitingForModel);
                self.drive_turn(&mut agent, input, interrupts).await
            };
            self.painter.with(Painter::finish_turn);
            match run.result {
                Ok(output) => {
                    turns += 1;
                    let notice = stop_reason_notice(label, output.stop_reason);
                    if let Some(notice) = &notice {
                        self.paint(MessageStyle::Info, notice);
                    }
                    let end = turn_end_event(output.stop_reason, notice);
                    ledger.record_reply(output.text);
                    self.painter.with(|painter| painter.publish(&end));
                }
                Err(error) => {
                    let message = format!("{error:#}");
                    self.paint(MessageStyle::Error, &format!("{label}: {message}"));
                    self.painter.with(|painter| painter.publish(&turn_failed(message)));
                    if session_is_finished(&error) {
                        subtype = ThreadCompletionSubtype::ErrorDuringExecution;
                        break;
                    }
                }
            }
            if run.exit_requested {
                subtype = ThreadCompletionSubtype::Cancelled;
                break;
            }
        }

        self.desk.reject_all(&self.handle);
        let session_id = agent.session_id.clone();
        agent.close().await;
        ledger.finish();
        self.painter.with(|painter| {
            painter.publish(&thread_completed(session_id, subtype, turns));
        });
        if let Some(emitter) = self.painter.with(Painter::take_log_emitter)
            && let Err(error) = emitter.finish().await
        {
            tracing::warn!(target: "vtcode.external_acp.host", %error, "failed to finalize session event log");
        }
        Ok(())
    }

    /// Wait for the next prompt while no turn runs. `None` ends the session.
    async fn next_input(&mut self) -> Option<String> {
        if let Some(prompt) = self.queued.pop_front() {
            self.show_queue();
            return Some(prompt.label);
        }
        loop {
            if self.state.is_exit_requested() {
                return None;
            }
            if self.state.is_cancel_requested() {
                // Nothing runs, so there is nothing to cancel.
                self.state.mark_cancel_handled();
            }
            if self.ui_closed {
                return None;
            }
            tokio::select! {
                biased;
                () = self.notify.notified() => {}
                Some(request) = self.permissions.recv() => self.desk.push(request, &self.handle),
                () = self.desk.active_abandoned() => self.desk.drop_abandoned(&self.handle),
                event = self.ui.next_event() => match event {
                    Some(InlineEvent::Submit(input) | InlineEvent::QueueSubmit(input) | InlineEvent::Steer(input)) => {
                        if let Some(text) = self.accept_input(input) {
                            return Some(text);
                        }
                    }
                    Some(InlineEvent::RejectedSteerFallback { input, .. }) => {
                        if let Some(text) = self.accept_input(input) {
                            return Some(text);
                        }
                    }
                    Some(event) => self.on_ui_event(event),
                    None => self.on_ui_closed(),
                },
            }
        }
    }

    /// Run one turn while answering permission requests, queueing new
    /// prompts and turning stop requests into interrupts.
    async fn drive_turn(
        &mut self,
        agent: &mut AgentSession,
        prompt: String,
        interrupts: &mut mpsc::UnboundedReceiver<()>,
    ) -> TurnRun {
        let mut observer = SharedPainter(Arc::clone(&self.painter.0));
        let mut exit_requested = false;
        let mut abandon_at: Option<tokio::time::Instant> = None;
        let turn = run_turn(agent, prompt, &mut observer, interrupts);
        tokio::pin!(turn);
        loop {
            tokio::select! {
                biased;
                result = &mut turn => return TurnRun { result, exit_requested },
                () = self.notify.notified() => {
                    if self.state.is_exit_requested() {
                        if !exit_requested {
                            exit_requested = true;
                            let _ = self.interrupt_sender.send(());
                            abandon_at = Some(tokio::time::Instant::now() + EXIT_GRACE);
                        }
                    } else if self.state.is_cancel_requested() {
                        self.state.mark_cancel_handled();
                        let _ = self.interrupt_sender.send(());
                    }
                }
                () = sleep_until(abandon_at) => {
                    // The agent ignored the cancel; the second interrupt abandons the turn.
                    abandon_at = None;
                    let _ = self.interrupt_sender.send(());
                }
                Some(request) = self.permissions.recv() => self.desk.push(request, &self.handle),
                () = self.desk.active_abandoned() => self.desk.drop_abandoned(&self.handle),
                event = self.ui.next_event(), if !self.ui_closed => match event {
                    Some(InlineEvent::Submit(input) | InlineEvent::QueueSubmit(input) | InlineEvent::Steer(input)) => {
                        if let Some(text) = self.accept_input(input) {
                            let dropped = vtcode_ui::tui::queue::push_capped(
                                &mut self.queued,
                                vtcode_ui::tui::queue::QueueEntrySnapshot {
                                    kind: vtcode_ui::tui::queue::QueueEntryKind::Queued,
                                    id: vtcode_ui::tui::queue::mint_entry_id(),
                                    label: text,
                                },
                            );
                            if dropped > 0 {
                                self.paint(
                                    MessageStyle::Warning,
                                    &format!("Queue full: dropped {dropped} older queued prompt(s)."),
                                );
                            }
                            self.show_queue();
                        }
                    }
                    Some(InlineEvent::RejectedSteerFallback { input, .. }) => {
                        if let Some(text) = self.accept_input(input) {
                            self.queued.push_back(vtcode_ui::tui::queue::QueueEntrySnapshot {
                                kind: vtcode_ui::tui::queue::QueueEntryKind::Queued,
                                id: vtcode_ui::tui::queue::mint_entry_id(),
                                label: text,
                            });
                            self.show_queue();
                        }
                    }
                    Some(event) => self.on_ui_event(event),
                    None => self.on_ui_closed(),
                },
            }
        }
    }

    /// The prompt text of a submission. External agents take text only, so
    /// attachments are dropped with a warning.
    fn accept_input(&mut self, input: vtcode_commons::ui_protocol::SubmittedInput) -> Option<String> {
        if !input.attachments.is_empty() {
            self.paint(
                MessageStyle::Warning,
                &format!("{} takes text only; attachments were not sent.", self.preset.display_name),
            );
        }
        let text = input.text.trim().to_string();
        (!text.is_empty()).then_some(text)
    }

    fn on_ui_event(&mut self, event: InlineEvent) {
        match event {
            InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(selection))) => {
                self.desk.answer(Some(&selection), &self.handle);
            }
            InlineEvent::Transient(TransientEvent::Cancelled) | InlineEvent::Cancel => {
                self.desk.answer(None, &self.handle);
            }
            // The TUI callback (or the desktop stop slot) already recorded
            // the request in the stop state; acting on it here again would
            // count one Ctrl+C twice. Exit is idempotent.
            InlineEvent::Exit => request_local_exit(&self.state, &self.notify),
            InlineEvent::ClearQueue => {
                self.queued.clear();
                self.show_queue();
            }
            InlineEvent::EditQueue { entry_id, text, target_is_steer: _ } => {
                // The TUI popped its mirror row into the composer; drop
                // the matching host entry by id (or newest label match)
                // so the original does not dispatch behind the edit.
                let by_id = entry_id.as_deref().and_then(|id| {
                    self.queued
                        .iter()
                        .position(|entry| entry.id == id)
                        .map(|position| self.queued.remove(position))
                });
                // Label fallback only for optimistic local ids (or none):
                // an acknowledged host id that misses means the entry
                // already dispatched, and deleting a same-label duplicate
                // would lose a message nobody edited.
                let text_fallback = entry_id.as_deref().is_none_or(|id| id.starts_with("local-"));
                let removed = by_id.is_some()
                    || (text_fallback
                        && self
                            .queued
                            .iter()
                            .rposition(|entry| entry.label == text.trim())
                            .and_then(|position| self.queued.remove(position))
                            .is_some());
                if removed {
                    self.show_queue();
                }
            }
            _ => {}
        }
    }

    fn on_ui_closed(&mut self) {
        self.ui_closed = true;
        request_local_exit(&self.state, &self.notify);
    }

    fn show_queue(&self) {
        self.handle.set_queued_inputs(self.queued.iter().cloned().collect());
    }

    fn paint(&self, style: MessageStyle, text: &str) {
        self.painter.with(|painter| painter.line(style, text));
    }

    /// A submission VT Code answered itself still opens and closes a turn,
    /// so a desktop host never waits on it.
    fn publish_local_turn(&self) {
        self.painter.with(|painter| {
            painter.publish(&ThreadEvent::TurnStarted(TurnStartedEvent::default()));
            painter.publish(&turn_completed());
        });
    }

    /// Slash palette (VT Code commands, then the agent's) and status line
    /// (title, mode, context usage), both from the latest session metadata.
    fn refresh_session_chrome(&self, agent: &AgentSession) {
        let metadata = agent.handler.metadata();
        self.handle
            .set_slash_commands(slash_palette(self.preset.display_name, &metadata.available_commands));
        let (left, right) = status_line(self.preset.display_name, &metadata);
        self.handle.set_input_status(Some(left), right);
    }

    async fn teardown(&mut self, terminal_enabled: bool) {
        self.desk.reject_all(&self.handle);
        self.handle.shutdown();
        if terminal_enabled {
            if !self.ui.wait_for_exit(TUI_EXIT_TIMEOUT).await {
                tracing::warn!(target: "vtcode.external_acp.host", "TUI did not exit in time; restoring the terminal");
            }
            let _ = vtcode_ui::tui::panic_hook::restore_tui_keep_raw_mode();
            vtcode_ui::tui::panic_hook::finish_deferred_raw_mode_restore();
            vtcode_tui_runtime::ui::set_tui_mode(false);
        }
        vtcode_tui_runtime::utils::transcript::clear_inline_handle();
    }
}

/// Open the canonical session event log for this hosted session, mirroring
/// the unified runloop: canonical persistence unless history persistence is
/// disabled (ephemeral), plus the configured legacy export path when set.
/// The run id is fresh per host session because an ACP session can be
/// restored across several VT Code runs.
async fn open_host_event_log(config: &CoreAgentConfig, vt_cfg: Option<&VTCodeConfig>) -> Result<HarnessEventEmitter> {
    let run_id = TurnRunId(format!("external-acp-{}", uuid::Uuid::new_v4()));
    let persistence_enabled = vtcode_core::utils::session_archive::history_persistence_enabled();
    let legacy_path = persistence_enabled
        .then(|| {
            vt_cfg
                .and_then(|cfg| cfg.agent.harness.event_log_path.as_deref())
                .filter(|path| !path.trim().is_empty())
                .map(|path| resolve_event_log_path(path, &run_id))
        })
        .flatten();
    if persistence_enabled {
        HarnessEventEmitter::new_async(&config.workspace, &run_id.0, legacy_path).await
    } else {
        HarnessEventEmitter::new_async_ephemeral(&config.workspace, &run_id.0).await
    }
}

async fn sleep_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}
