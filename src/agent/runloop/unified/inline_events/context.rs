use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;

use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::hooks::LifecycleHookEngine;
use vtcode_core::llm::provider::{self as uni};
use vtcode_core::tools::exec_session::ExecSessionManager;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{
    InlineEvent, InlineHandle, InlineHeaderContext, SubmittedInput, TransientEvent, TransientHotkeyAction,
    TransientSelectionChange, TransientSubmission,
};

use crate::agent::runloop::model_picker::ModelPickerState;
use crate::agent::runloop::unified::context_manager::ContextManager;
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::model_selection::ModelSwitchCompactionTargets;
use crate::agent::runloop::unified::palettes::ActivePalette;
use crate::agent::runloop::unified::session_settings::tool_display_mode_notice;
use crate::agent::runloop::unified::session_setup::EditorOpenDispatcher;
use crate::agent::runloop::unified::state::SessionStats;
use crate::agent::runloop::welcome::SessionBootstrap;

use super::action::InlineLoopAction;
use super::control::InlineControlProcessor;
use super::evidence::{EVIDENCE_LINK_PREFIX, review_evidence};
use super::exec_session_actions;
use super::input::InlineInputProcessor;
use super::interrupts::InlineInterruptCoordinator;
use super::modal::InlineModalProcessor;
use super::queue::InlineQueueState;
use super::state::InlineEventState;

mod steer;

pub(crate) struct InlineEventContext<'a> {
    handle: &'a InlineHandle,
    state: InlineEventState<'a>,
    modal: InlineModalProcessor<'a>,
    ctrl_c_state: &'a Arc<crate::agent::runloop::unified::state::CtrlCState>,
    editor_workspace: PathBuf,
    editor_open_dispatcher: Option<Arc<EditorOpenDispatcher>>,
    exec_sessions: Option<ExecSessionManager>,
    tool_registry: Option<vtcode_core::tools::registry::ToolRegistry>,
    harness_emitter: Option<&'a HarnessEventEmitter>,
}

impl<'a> InlineEventContext<'a> {
    #[expect(
        clippy::too_many_arguments,
        reason = "Intentional compatibility, platform, test, or API-shape suppression."
    )]
    pub(crate) fn new(
        renderer: &'a mut AnsiRenderer,
        handle: &'a InlineHandle,
        interrupts: InlineInterruptCoordinator<'a>,
        ctrl_c_notice_displayed: &'a mut bool,
        header_context: &'a mut InlineHeaderContext,
        model_picker_state: &'a mut Option<ModelPickerState>,
        palette_state: &'a mut Option<ActivePalette>,
        config: &'a mut CoreAgentConfig,
        vt_cfg: &'a mut Option<VTCodeConfig>,
        provider_client: &'a mut Box<dyn uni::LLMProvider>,
        ctrl_c_state: &'a Arc<crate::agent::runloop::unified::state::CtrlCState>,
        session_bootstrap: &'a SessionBootstrap,
        full_auto: bool,
        conversation_history: &'a mut Vec<uni::Message>,
        session_stats: &'a mut SessionStats,
        context_manager: &'a mut ContextManager,
        session_id: &'a str,
        thread_id: &'a str,
        lifecycle_hooks: Option<&'a LifecycleHookEngine>,
        harness_emitter: Option<&'a HarnessEventEmitter>,
    ) -> Self {
        let editor_workspace = config.workspace.clone();
        let state = InlineEventState::new(renderer, interrupts, ctrl_c_notice_displayed);
        let modal = InlineModalProcessor::new(
            handle,
            header_context,
            model_picker_state,
            palette_state,
            config,
            vt_cfg,
            provider_client,
            session_bootstrap,
            full_auto,
            ModelSwitchCompactionTargets {
                history: conversation_history,
                session_stats,
                context_manager,
                session_id,
                thread_id,
                lifecycle_hooks,
                harness_emitter,
            },
        );

        Self {
            handle,
            harness_emitter,
            state,
            modal,
            ctrl_c_state,
            editor_workspace,
            editor_open_dispatcher: None,
            exec_sessions: None,
            tool_registry: None,
        }
    }

    pub(crate) fn set_exec_session_manager(&mut self, exec_sessions: ExecSessionManager) {
        self.exec_sessions = Some(exec_sessions);
    }

    pub(crate) fn set_tool_registry(&mut self, tool_registry: vtcode_core::tools::registry::ToolRegistry) {
        self.tool_registry = Some(tool_registry);
    }

    pub(crate) fn set_editor_open_dispatcher(&mut self, dispatcher: Arc<EditorOpenDispatcher>) {
        self.editor_open_dispatcher = Some(dispatcher);
    }

    pub(crate) async fn process_event(
        &mut self,
        event: InlineEvent,
        queue: &mut InlineQueueState<'_>,
    ) -> Result<InlineLoopAction> {
        let action = match event {
            // The picker's answer may be an API key: never route it to a
            // focused exec session or into the prompt queue.
            InlineEvent::Submit(input) if self.modal.model_picker_is_open() => self.input_processor().submit(input),
            // Deferred input is held until the picker closes.
            event @ InlineEvent::WebmcpSubmit(_) if self.modal.model_picker_is_open() => {
                self.handle.defer_event(event)?;
                InlineLoopAction::Continue
            }
            InlineEvent::Submit(text) => {
                let action = self.submit_to_focused_exec_session(text).await?;
                // A fresh plain-text submission resumes a queue preserved
                // across an interrupt: it joins the back of the FIFO, so
                // the preserved messages dispatch first instead of the new
                // text jumping (or silently replacing) them. Slash submits
                // stay immediate commands and leave the pause untouched.
                match action {
                    InlineLoopAction::Submit(input) if queue.is_paused() => {
                        if queue.is_empty() || input.is_empty() {
                            queue.resume();
                            InlineLoopAction::Submit(input)
                        } else if input.text.trim_start().starts_with('/') {
                            // Immediate commands (e.g. `/clear`, `/model`)
                            // do not resume the preserved queue.
                            InlineLoopAction::Submit(input)
                        } else {
                            queue.resume();
                            let primary_agent = self.modal.active_primary_agent_name();
                            queue.push(input, primary_agent);
                            InlineLoopAction::Continue
                        }
                    }
                    other => other,
                }
            }
            InlineEvent::WebmcpSubmit(text) => {
                // Like `Submit` above, except prompt semantics keep even
                // slash-prefixed text as a conversational prompt, so it
                // always queues behind a paused preserved queue.
                let action = self.input_processor().submit_prompt(text);
                match action {
                    InlineLoopAction::SubmitPrompt(input) if queue.is_paused() && !input.is_empty() => {
                        queue.resume();
                        if queue.is_empty() {
                            InlineLoopAction::SubmitPrompt(input)
                        } else {
                            let primary_agent = self.modal.active_primary_agent_name();
                            queue.push(input, primary_agent);
                            InlineLoopAction::Continue
                        }
                    }
                    other => other,
                }
            }
            InlineEvent::QueueSubmit(text) => {
                let primary_agent = self.modal.active_primary_agent_name();
                self.input_processor().queue_submit(text, queue, primary_agent)
            }
            InlineEvent::ProcessLatestQueued => {
                // Ctrl+Enter on an empty composer is an explicit resume:
                // clear the handled stop and the interrupt pause so the
                // latest-promotion below can actually dispatch.
                self.ctrl_c_state.reset_handled_cancel();
                self.state.reset_interrupt_state();
                queue.prefer_latest_next();
                queue.resume();
                InlineLoopAction::Continue
            }
            InlineEvent::Steer(input) => self.handle_steer(input, queue)?,
            // The send-time callback owns live goal execution. Consume the
            // companion event here so its slash text is never queued as input.
            InlineEvent::RejectedSteerFallback { seq, input } => self.handle_rejected_fallback(seq, input, queue),
            InlineEvent::GoalCommand(_) => self.input_processor().passive(),
            InlineEvent::Pause | InlineEvent::Resume => {
                self.state.reset_interrupt_state();
                self.input_processor().passive()
            }
            InlineEvent::EditQueue {
                entry_id,
                text,
                target_is_steer,
            } => self.handle_edit_queue(entry_id, text, target_is_steer, queue),
            // The send-time route already cancelled the pending steers.
            InlineEvent::ClearQueue => {
                self.state.reset_interrupt_state();
                queue.clear();
                InlineLoopAction::Continue
            }
            InlineEvent::Transient(overlay_event) => match overlay_event {
                TransientEvent::SelectionChanged(TransientSelectionChange::List(selection)) => {
                    self.modal.handle_preview(self.state.renderer(), selection)?
                }
                TransientEvent::SelectionChanged(TransientSelectionChange::DiffTrustMode { .. }) => {
                    self.state.reset_interrupt_state();
                    self.input_processor().passive()
                }
                TransientEvent::Submitted(TransientSubmission::Selection(selection)) => {
                    self.state.reset_interrupt_state();
                    self.modal.handle_submit(self.state.renderer(), selection).await?
                }
                TransientEvent::Submitted(TransientSubmission::Wizard(selections)) => {
                    self.state.reset_interrupt_state();
                    self.modal.handle_wizard_submit(self.state.renderer(), selections).await?
                }
                TransientEvent::Submitted(TransientSubmission::DiffApply) => {
                    self.state.reset_interrupt_state();
                    InlineLoopAction::DiffApproved
                }
                TransientEvent::Submitted(TransientSubmission::DiffReject) => {
                    self.state.reset_interrupt_state();
                    InlineLoopAction::DiffRejected
                }
                TransientEvent::Submitted(
                    TransientSubmission::DiffProceed | TransientSubmission::DiffReload | TransientSubmission::DiffAbort,
                ) => {
                    self.state.reset_interrupt_state();
                    self.input_processor().passive()
                }
                TransientEvent::Submitted(TransientSubmission::Hotkey(action)) => {
                    self.state.reset_interrupt_state();
                    match action {
                        // The plan-approval overlay (`Ready to code?`) owns the
                        // `LaunchEditor` (`Ctrl+G`) hotkey: `execute_plan_approval`
                        // intercepts it in `wait_for_overlay_submission`, opens
                        // the persisted plan file, and re-shows the overlay.
                        // Seeding a bare `/edit` here would dismiss the modal,
                        // lose the approval, and open an empty draft instead of
                        // the plan file (the reported Ctrl+G bug). Keep it
                        // passive so the approval wait owns the outcome.
                        TransientHotkeyAction::LaunchEditor
                        | TransientHotkeyAction::ReloadSubagentInspector
                        | TransientHotkeyAction::GracefulStopSubagent
                        | TransientHotkeyAction::ForceCancelSubagent
                        | TransientHotkeyAction::OpenSourceThread
                        | TransientHotkeyAction::FocusJobOutput
                        | TransientHotkeyAction::InterruptJob
                        | TransientHotkeyAction::PreviewJobSnapshot => self.input_processor().passive(),
                    }
                }
                TransientEvent::Cancelled => {
                    self.state.reset_interrupt_state();
                    self.modal.handle_cancel(self.state.renderer())?
                }
            },
            InlineEvent::Cancel => self.control_processor().cancel()?,
            InlineEvent::ForceCancelPtySession => {
                self.state.reset_interrupt_state();
                exec_session_actions::force_cancel(
                    self.state.renderer(),
                    self.tool_registry.as_ref(),
                    self.exec_sessions.as_ref(),
                    self.ctrl_c_state.is_force_kill(),
                )
                .await?;
                self.input_processor().passive()
            }
            InlineEvent::Exit => {
                // Ordinary quit funnel: assess from lifecycle state and
                // hand the decision to the driver, which owns the live
                // session for the confirmation dialog. Host-forced
                // shutdown already latched exit and resolves to Quit
                // inside the guard without a dialog.
                // Record first: queued dispatch holds while pending, so
                // the assessment below cannot race admission.
                let _ = self.ctrl_c_state.request_quit_intent();
                let queued = self
                    .ctrl_c_state
                    .visible_queued_count()
                    .max(queue.len());
                let assessment = crate::agent::runloop::unified::quit_guard::assess_quit_work(
                    self.tool_registry.as_ref(),
                    false,
                    queued,
                )
                .await;
                InlineLoopAction::ConfirmQuit(assessment)
            }
            InlineEvent::Interrupt => self.handle_interrupt(),
            InlineEvent::BackgroundOperation => {
                // Host adapters (desktop) queue this event without the TUI
                // send-time callback that pre-requests the promotion, so
                // request it here when no shortcut result exists. The TUI
                // flow is unchanged: its callback already requested, and
                // take() finds that result first.
                let result = self.exec_sessions.as_ref().and_then(|exec_sessions| {
                    exec_sessions
                        .take_background_shortcut_result()
                        .or_else(|| exec_sessions.request_foreground_background())
                });
                if let Some(result) = result {
                    exec_session_actions::show_background_result(self.state.renderer(), self.handle, result)?;
                    self.input_processor().passive()
                } else {
                    self.input_processor().submit("/subprocesses toggle".into())
                }
            }
            InlineEvent::ExecSessionAction { id, action } => {
                self.state.reset_interrupt_state();
                exec_session_actions::run(
                    self.state.renderer(),
                    self.handle,
                    self.exec_sessions.as_ref(),
                    &id,
                    action,
                )
                .await?;
                self.input_processor().passive()
            }
            InlineEvent::LaunchEditor { draft } => InlineLoopAction::LaunchEditorWithDraft { draft },
            InlineEvent::RequestInlinePromptSuggestion(draft) => {
                self.state.reset_interrupt_state();
                InlineLoopAction::RequestInlinePromptSuggestion(draft)
            }
            InlineEvent::CyclePrimaryAgent => {
                self.state.reset_interrupt_state();
                InlineLoopAction::CyclePrimaryAgent
            }
            InlineEvent::SelectPrimaryAgent { name } => {
                self.state.reset_interrupt_state();
                InlineLoopAction::SelectPrimaryAgent { name }
            }
            InlineEvent::ToggleToolDisplayMode => {
                self.state.reset_interrupt_state();
                let mode = self.state.renderer().toggle_tool_display_mode();
                self.modal.sync_live_tool_display_mode(mode);
                self.state
                    .renderer()
                    .line(MessageStyle::Status, tool_display_mode_notice(mode))?;
                InlineLoopAction::Continue
            }
            InlineEvent::OpenToolOutputInEditor(text) => {
                self.state.reset_interrupt_state();
                InlineLoopAction::OpenToolOutputInEditor(text)
            }
            InlineEvent::OpenToolOutputScrollback(text) => {
                self.state.reset_interrupt_state();
                InlineLoopAction::OpenToolOutputScrollback(text)
            }
            InlineEvent::OpenFileInEditor(path) => {
                self.state.reset_interrupt_state();
                // The TUI callback opens files itself. This serves the hosts that
                // have no callback, and the request that it could not take.
                if let Some(dispatcher) = self.editor_open_dispatcher.as_ref() {
                    dispatcher.try_open(&path, &self.editor_workspace);
                }
                InlineLoopAction::Continue
            }
            InlineEvent::OpenUrl(url) => {
                if let Some(reference) = url.strip_prefix(EVIDENCE_LINK_PREFIX) {
                    review_evidence(self.state.renderer(), self.handle, self.harness_emitter, reference).await?;
                    return Ok(InlineLoopAction::Continue);
                }
                self.state.reset_interrupt_state();
                self.modal.request_url_guard(self.state.renderer(), url)?
            }

            InlineEvent::ScrollLineUp
            | InlineEvent::ScrollLineDown
            | InlineEvent::ScrollPageUp
            | InlineEvent::ScrollPageDown
            | InlineEvent::JumpToLastChange
            | InlineEvent::FileSelected(_)
            | InlineEvent::HistoryPrevious
            | InlineEvent::HistoryNext
            // Served from the session event callback (background transcript feeder).
            | InlineEvent::WatchBackgroundTranscript(_) => self.input_processor().passive(),
        };

        Ok(action)
    }

    async fn submit_to_focused_exec_session(&mut self, input: SubmittedInput) -> Result<InlineLoopAction> {
        // Slash commands are application actions, not stdin for the focused
        // process. This also keeps keyboard-generated commands such as
        // `/config subprocess` and `/model` usable while a session is focused.
        if input.text.trim_start().starts_with('/') {
            return Ok(self.input_processor().submit(input));
        }

        let Some(exec_sessions) = self.exec_sessions.clone() else {
            return Ok(self.input_processor().submit(input));
        };
        let Some(session_id) = exec_sessions.focused_session_id() else {
            return Ok(self.input_processor().submit(input));
        };

        if input.has_attachments() {
            self.state.renderer().line(
                MessageStyle::Warning,
                "Focused exec sessions accept text input only; remove attachments before sending a line.",
            )?;
            self.modal.restore_input_draft(input);
            return Ok(self.input_processor().passive());
        }

        let line = input.text.clone();
        match exec_sessions.send_input_to_session(&session_id, line.as_bytes(), true).await {
            Ok(_) => {
                self.state
                    .renderer()
                    .line(MessageStyle::Info, &format!("Sent input to exec session {session_id}."))?;
            }
            Err(error) => {
                exec_sessions.clear_focused_session();
                self.modal.restore_input_draft(input);
                self.state.renderer().line(
                    MessageStyle::Error,
                    &format!("Failed to send input to exec session {session_id}: {error}"),
                )?;
            }
        }
        Ok(self.input_processor().passive())
    }

    fn handle_interrupt(&mut self) -> InlineLoopAction {
        let _ = self.modal.handle_cancel(self.state.renderer());
        // Esc / Ctrl+C from the TUI is a cancellation-only request; emergency
        // double-signal exit stays with the OS signal handler. A running turn
        // receives the stop at send time (event callback or host handles);
        // only the idle loop drains this channel, and FIFO order means any
        // submission queued before this event already started its turn. No
        // turn is in flight here, so settle the stop: re-latching it would
        // cancel the next submission during preparation.
        self.ctrl_c_state.settle_cancel();
        InlineLoopAction::Continue
    }

    fn input_processor(&mut self) -> InlineInputProcessor<'_, 'a> {
        InlineInputProcessor::new(&mut self.state)
    }

    fn control_processor(&mut self) -> InlineControlProcessor<'_, 'a> {
        InlineControlProcessor::new(&mut self.state)
    }
}
