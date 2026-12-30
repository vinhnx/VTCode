use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::Notify;

use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::exec::events::{InterjectedEvent, InterjectionSource, RedirectKind, ThreadEvent};
use vtcode_core::hooks::LifecycleHookEngine;
use vtcode_core::llm::provider::{self as uni};
use vtcode_tui_runtime::utils::ansi::AnsiRenderer;
use vtcode_ui::tui::app::{InlineEvent, InlineHandle, InlineHeaderContext, InlineSession, SubmittedInput};

use crate::agent::runloop::model_picker::ModelPickerState;
use crate::agent::runloop::unified::context_manager::ContextManager;
use crate::agent::runloop::unified::inline_events::harness::HarnessEventEmitter;
use crate::agent::runloop::unified::overlay_prompt::is_answered_mid_turn;
use crate::agent::runloop::unified::palettes::ActivePalette;
use crate::agent::runloop::unified::session_setup::EditorOpenDispatcher;
use crate::agent::runloop::unified::state::{CtrlCState, SessionStats};
use crate::agent::runloop::welcome::SessionBootstrap;
use crate::updater::{StartupUpdateNotice, display_update_notice};

use super::{InlineEventContext, InlineInterruptCoordinator, InlineLoopAction, InlineQueueState, QueuedInput};

/// Which buffered events are recorded as conversation interjections.
///
/// While the model picker is open, a submitted line is a picker answer (model
/// id, effort, API key), not conversation input: the interaction loop routes
/// it to `ModelPickerState::handle_input`. Recording it would persist
/// credentials into the durable event log and archived recent prompts.
pub(super) fn interjection_for_event(
    event: &InlineEvent,
    picker_consumes_input: bool,
) -> Option<(InterjectionSource, u32)> {
    if picker_consumes_input {
        return None;
    }
    let (source, input) = match event {
        InlineEvent::Submit(input) => (InterjectionSource::Direct, input),
        InlineEvent::WebmcpSubmit(input) => (InterjectionSource::Queue, input),
        _ => return None,
    };
    (!input.is_empty()).then(|| (source, count_image_attachments(input)))
}

/// Build the durable interjection record. Interjections reach the event log
/// and archived recent prompts, so pasted credentials are redacted first.
pub(crate) fn interjected_event(source: InterjectionSource, image_count: u32, text: Option<&str>) -> ThreadEvent {
    ThreadEvent::Interjected(InterjectedEvent {
        text: text.map(|s| Box::new(vtcode_commons::sanitizer::redact_secrets(s.to_owned()))),
        source,
        image_count,
        redirect_kind: RedirectKind::Interjection,
    })
}

fn count_image_attachments(input: &SubmittedInput) -> u32 {
    input.attachments.iter().filter(|part| part.is_image()).count() as u32
}

struct InlineEventLoop<'a> {
    renderer: &'a mut AnsiRenderer,
    handle: &'a InlineHandle,
    interrupts: InlineInterruptCoordinator<'a>,
    ctrl_c_notice_displayed: &'a mut bool,
    queue: InlineQueueState<'a>,
    model_picker_state: &'a mut Option<ModelPickerState>,
    palette_state: &'a mut Option<ActivePalette>,
    config: &'a mut CoreAgentConfig,
    vt_cfg: &'a mut Option<VTCodeConfig>,
    provider_client: &'a mut Box<dyn uni::LLMProvider>,
    ctrl_c_state: &'a Arc<CtrlCState>,
    session_bootstrap: &'a SessionBootstrap,
    full_auto: bool,
    startup_update_notice_rx: &'a mut Option<tokio::sync::mpsc::UnboundedReceiver<StartupUpdateNotice>>,
    header_context: &'a mut InlineHeaderContext,
    conversation_history: &'a mut Vec<uni::Message>,
    session_stats: &'a mut SessionStats,
    context_manager: &'a mut ContextManager,
    session_id: &'a str,
    thread_id: &'a str,
    lifecycle_hooks: Option<&'a LifecycleHookEngine>,
    harness_emitter: Option<&'a HarnessEventEmitter>,
    editor_open_dispatcher: Arc<EditorOpenDispatcher>,
    exec_sessions: Option<vtcode_core::tools::exec_session::ExecSessionManager>,
    tool_registry: Option<vtcode_core::tools::registry::ToolRegistry>,
    background_completion_notify: Option<Arc<Notify>>,
    exec_completion_notify: Option<Arc<Notify>>,
    webmcp_prompt_receiver: &'a mut Option<tokio::sync::mpsc::Receiver<String>>,
    idle_wake_delay: Duration,
}

enum StartupUpdateEvent {
    Notice(StartupUpdateNotice),
    Closed,
}

impl<'a> InlineEventLoop<'a> {
    fn new(resources: InlineEventLoopResources<'a>) -> Self {
        let InlineEventLoopResources {
            renderer,
            handle,
            interrupts,
            ctrl_c_notice_displayed,
            queued_inputs,
            prefer_latest_queued_input_once,
            queue_paused_after_interrupt,
            model_picker_state,
            palette_state,
            config,
            vt_cfg,
            provider_client,
            ctrl_c_state,
            session_bootstrap,
            full_auto,
            startup_update_notice_rx,
            header_context,
            conversation_history,
            session_stats,
            context_manager,
            session_id,
            thread_id,
            lifecycle_hooks,
            harness_emitter,
            editor_open_dispatcher,
            exec_sessions,
            tool_registry,
            background_completion_notify,
            exec_completion_notify,
            webmcp_prompt_receiver,
            idle_wake_delay,
        } = resources;

        Self {
            renderer,
            handle,
            interrupts,
            ctrl_c_notice_displayed,
            queue: InlineQueueState::new(
                handle,
                queued_inputs,
                prefer_latest_queued_input_once,
                queue_paused_after_interrupt,
                Some(ctrl_c_state.clone()),
            ),
            model_picker_state,
            palette_state,
            config,
            vt_cfg,
            provider_client,
            session_bootstrap,
            full_auto,
            ctrl_c_state,
            startup_update_notice_rx,
            header_context,
            conversation_history,
            session_stats,
            context_manager,
            session_id,
            thread_id,
            lifecycle_hooks,
            harness_emitter,
            editor_open_dispatcher,
            exec_sessions,
            tool_registry,
            background_completion_notify,
            exec_completion_notify,
            webmcp_prompt_receiver,
            idle_wake_delay,
        }
    }

    async fn poll(mut self, session: &mut InlineSession, ctrl_c_notify: &Arc<Notify>) -> Result<InlineLoopAction> {
        // Capture a consumed/pending stop before the drain: queued during
        // the turn, `QueueSubmit` events only reach the authoritative
        // queue in this drain (and their processing clears the stop
        // phase), so a post-drain check of the phase alone would miss
        // exactly the interrupt-preserved queue it must pause.
        let stop_pending_at_start = self.ctrl_c_state.is_cancel_requested() || self.ctrl_c_state.is_cancel_handled();
        let queue_paused_at_start = self.queue.is_paused();
        if let Some(action) = self.ensure_interrupt_notice()? {
            return Ok(action);
        }

        // Consume every already-buffered event BEFORE taking a submission.
        // Otherwise each queued message dispatched as its own turn because
        // buffered events trickled in one per interaction cycle and the queue
        // never held more than a single item at a boundary. Queue-affecting
        // events return Continue so the drain keeps folding them into the
        // queue; the first real action (direct submit, exit, …) dispatches
        // immediately and stops the drain. A transient processing error is
        // recorded but does not abandon the remaining buffered events; it is
        // surfaced only after the drain finishes.
        let mut drain_error = None;
        // A burst of buffered events (large paste, resize storm, held key) is
        // the async analogue of Redis request pipelining: every `try_recv` is
        // immediately ready, so draining without yielding monopolizes the
        // runtime worker and starves I/O and other tasks. Yield after a batch
        // to stay fair while keeping batching for the common small drain.
        const BUFFERED_EVENTS_PER_YIELD: usize = 32;
        let mut drained_since_yield = 0usize;
        // A dialog of the finished turn read the channel too and deferred what
        // it found there. Those queue changes come first, or a clear would run
        // before the prompt that it takes back.
        let mut deferred = session.handle.take_deferred_queue_events().into_iter();
        while let Some(event) = deferred.next().or_else(|| session.events.try_recv().ok()) {
            session.handle.release_answered_transient(&event);
            match self.process_buffered_event(event, session, ctrl_c_notify).await {
                Ok(InlineLoopAction::Continue) => {}
                Ok(action) => {
                    if let Some(err) = drain_error {
                        tracing::error!(error = %err, "inline event processing failed earlier in the drain; dispatching action anyway");
                    }
                    return Ok(action);
                }
                Err(err) => {
                    if drain_error.is_none() {
                        tracing::warn!(error = %err, "inline event processing failed; draining remaining buffered events");
                    }
                    drain_error.get_or_insert(err);
                }
            }

            drained_since_yield += 1;
            if drained_since_yield >= BUFFERED_EVENTS_PER_YIELD {
                drained_since_yield = 0;
                tokio::task::yield_now().await;
            }
        }
        // Publish one consistent overlay snapshot after the drain batch so
        // intermediate partial lists cannot wipe optimistic UI entries that
        // are still sitting in the event channel.
        self.queue.flush_sync();
        // A stop consumed by the turn that just ended preserves whatever
        // the drain folded into the queue — paused, with the notice shown
        // once — instead of letting it auto-dispatch below. Skipped when
        // the queue was already paused at poll start: it either stays
        // paused (notice already shown) or a resume trigger in this drain
        // legitimately unpaused it.
        let pause_preserved =
            stop_pending_at_start && !queue_paused_at_start && !self.queue.is_empty() && !*self.ctrl_c_notice_displayed;
        if pause_preserved {
            self.interrupts.display_notice(self.renderer, self.handle, &mut self.queue)?;
            *self.ctrl_c_notice_displayed = true;
            self.queue.flush_sync();
        }
        if let Some(err) = drain_error {
            return Err(err);
        }
        if pause_preserved {
            return Ok(InlineLoopAction::Continue);
        }

        if let Some(action) = self.take_queued_submission() {
            return Ok(action);
        }

        // Nobody is left to answer the picker once the UI is gone; drop it so
        // held input can drain below.
        if session.events.is_closed() {
            *self.model_picker_state = None;
        }

        // If the TUI event stream has been dropped the session cannot produce
        // further input; polling would spin a 100% CPU busy-loop because
        // next_event() resolves to None instantly on a closed channel. Exit.
        if session.events.is_closed() && !session.handle.has_deferred_event() {
            return Ok(InlineLoopAction::Exit(vtcode_core::hooks::SessionEndReason::Exit));
        }

        // An open picker takes the next submission as its answer, possibly an
        // API key, so only live UI events may reach it.
        let picker_open = self.model_picker_state.is_some();
        let maybe_event = tokio::select! {
            biased;

            event = async {
                if picker_open { session.next_live_event().await } else { session.next_event().await }
            } => event,
            notice = recv_startup_update_notice(self.startup_update_notice_rx) => {
                match notice {
                    StartupUpdateEvent::Notice(notice) => {
                        display_update_notice(self.handle, self.header_context, &notice);
                    }
                    StartupUpdateEvent::Closed => {}
                }
                None
            }
            prompt = recv_webmcp_prompt(self.webmcp_prompt_receiver), if !picker_open => {
                prompt.map(|prompt| InlineEvent::WebmcpSubmit(prompt.into()))
            }
            _ = wait_for_background_completion(
                self.background_completion_notify.as_ref(),
                self.exec_completion_notify.as_ref(),
            ) => None,
            _ = ctrl_c_notify.notified() => None,
            _ = tokio::time::sleep(self.idle_wake_delay) => None,
        };

        if let Some(action) = self.exit_action() {
            return Ok(action);
        }

        if let Some(event) = maybe_event {
            // The event has already left the channel. Process it before a
            // newly arrived stop notice so a submitted turn is not lost.
            return self.process_buffered_event(event, session, ctrl_c_notify).await;
        }
        if let Some(action) = self.ensure_interrupt_notice()? {
            return Ok(action);
        }
        Ok(InlineLoopAction::Continue)
    }

    async fn process_buffered_event(
        &mut self,
        event: InlineEvent,
        session: &mut InlineSession,
        ctrl_c_notify: &Arc<Notify>,
    ) -> Result<InlineLoopAction> {
        if is_answered_mid_turn(self.ctrl_c_state, &event) {
            return Ok(InlineLoopAction::Continue);
        }
        let interjection = interjection_for_event(&event, self.model_picker_state.is_some());

        let interrupts = self.interrupts;
        let handle = self.handle;
        let session_bootstrap = self.session_bootstrap;
        let full_auto = self.full_auto;
        let ctrl_c_notice_displayed = &mut *self.ctrl_c_notice_displayed;
        let renderer = &mut *self.renderer;
        let model_picker_state = &mut *self.model_picker_state;
        let palette_state = &mut *self.palette_state;
        let config = &mut *self.config;
        let vt_cfg = &mut *self.vt_cfg;
        let provider_client = &mut *self.provider_client;
        let ctrl_c_state = self.ctrl_c_state;
        let conversation_history = &mut *self.conversation_history;
        let session_stats = &mut *self.session_stats;
        let context_manager = &mut *self.context_manager;
        let session_id = self.session_id;
        let thread_id = self.thread_id;
        let lifecycle_hooks = self.lifecycle_hooks;
        let harness_emitter = self.harness_emitter;
        let mut context = InlineEventContext::new(
            renderer,
            handle,
            interrupts,
            ctrl_c_notice_displayed,
            &mut *self.header_context,
            model_picker_state,
            palette_state,
            config,
            vt_cfg,
            provider_client,
            ctrl_c_state,
            session_bootstrap,
            full_auto,
            conversation_history,
            session_stats,
            context_manager,
            session_id,
            thread_id,
            lifecycle_hooks,
            harness_emitter,
        );

        context.set_editor_open_dispatcher(self.editor_open_dispatcher.clone());
        if let Some(exec_sessions) = self.exec_sessions.clone() {
            context.set_exec_session_manager(exec_sessions);
        }
        if let Some(tool_registry) = self.tool_registry.clone() {
            context.set_tool_registry(tool_registry);
        }
        let action = context.process_event(event, &mut self.queue).await?;
        self.queue.flush_sync();
        if let InlineLoopAction::ConfirmQuit(assessment) = action {
            return super::driver_quit::resolve_confirm_quit(
                self.handle,
                session,
                self.renderer,
                self.ctrl_c_state,
                ctrl_c_notify,
                assessment,
            )
            .await;
        }
        if let Some((source, image_count)) = interjection
            && matches!(&action, InlineLoopAction::Submit(_) | InlineLoopAction::SubmitPrompt(_))
        {
            let text = match &action {
                InlineLoopAction::Submit(input) | InlineLoopAction::SubmitPrompt(input) => Some(input.text.as_str()),
                _ => None,
            };
            self.emit_interjected(source, image_count, text);
        }
        Ok(action)
    }

    fn ensure_interrupt_notice(&mut self) -> Result<Option<InlineLoopAction>> {
        let handled = self.interrupts.ensure_notice_displayed(
            self.ctrl_c_notice_displayed,
            self.renderer,
            self.handle,
            &mut self.queue,
        )?;
        self.queue.flush_sync();
        if handled {
            return Ok(Some(InlineLoopAction::Continue));
        }

        Ok(None)
    }

    fn emit_interjected(&self, source: InterjectionSource, image_count: u32, text: Option<&str>) {
        let Some(emitter) = self.harness_emitter else { return };
        let _ = emitter.emit(interjected_event(source, image_count, text));
    }

    fn take_queued_submission(&mut self) -> Option<InlineLoopAction> {
        // A queue preserved across an interrupt stays paused (visible in
        // the overlay, never auto-dispatched) until a fresh submission
        // resumes it in `process_event`. A pending quit confirmation
        // likewise holds dispatch: work started during the dialog must
        // not escape the warning, and Stay resumes it untouched.
        // An open model picker would consume the prompt as its answer.
        if self.ctrl_c_state.is_quit_pending() || self.model_picker_state.is_some() {
            return None;
        }
        if self.queue.is_paused()
            || self.ctrl_c_state.is_cancel_requested()
            || self.ctrl_c_state.is_cancel_handled()
            || self.ctrl_c_state.is_exit_requested()
        {
            return None;
        }
        let queued = self.queue.take_next_submission()?;
        self.queue.flush_sync();
        if queued.input.is_empty() {
            return Some(InlineLoopAction::Continue);
        }
        self.emit_interjected(
            InterjectionSource::Queue,
            count_image_attachments(&queued.input),
            Some(&queued.input.text),
        );
        Some(InlineLoopAction::SubmitQueued(queued))
    }

    fn exit_action(&self) -> Option<InlineLoopAction> {
        super::driver_quit::committed_exit_action(self.interrupts)
    }
}

pub(crate) struct InlineEventLoopResources<'a> {
    pub renderer: &'a mut AnsiRenderer,
    pub handle: &'a InlineHandle,
    pub interrupts: InlineInterruptCoordinator<'a>,
    pub ctrl_c_notice_displayed: &'a mut bool,
    pub queued_inputs: &'a mut VecDeque<QueuedInput>,
    pub prefer_latest_queued_input_once: &'a mut bool,
    pub queue_paused_after_interrupt: &'a mut bool,
    pub model_picker_state: &'a mut Option<ModelPickerState>,
    pub palette_state: &'a mut Option<ActivePalette>,
    pub config: &'a mut CoreAgentConfig,
    pub vt_cfg: &'a mut Option<VTCodeConfig>,
    pub provider_client: &'a mut Box<dyn uni::LLMProvider>,
    pub ctrl_c_state: &'a Arc<CtrlCState>,
    pub session_bootstrap: &'a SessionBootstrap,
    pub full_auto: bool,
    pub startup_update_notice_rx: &'a mut Option<tokio::sync::mpsc::UnboundedReceiver<StartupUpdateNotice>>,
    pub header_context: &'a mut InlineHeaderContext,
    pub conversation_history: &'a mut Vec<uni::Message>,
    pub session_stats: &'a mut SessionStats,
    pub context_manager: &'a mut ContextManager,
    pub session_id: &'a str,
    pub thread_id: &'a str,
    pub lifecycle_hooks: Option<&'a LifecycleHookEngine>,
    pub harness_emitter: Option<&'a HarnessEventEmitter>,
    pub editor_open_dispatcher: Arc<EditorOpenDispatcher>,
    pub exec_sessions: Option<vtcode_core::tools::exec_session::ExecSessionManager>,
    pub tool_registry: Option<vtcode_core::tools::registry::ToolRegistry>,
    pub background_completion_notify: Option<Arc<Notify>>,
    pub exec_completion_notify: Option<Arc<Notify>>,
    pub webmcp_prompt_receiver: &'a mut Option<tokio::sync::mpsc::Receiver<String>>,
    pub idle_wake_delay: Duration,
}

pub(crate) async fn poll_inline_loop_action(
    session: &mut InlineSession,
    ctrl_c_notify: &Arc<Notify>,
    resources: InlineEventLoopResources<'_>,
) -> Result<InlineLoopAction> {
    InlineEventLoop::new(resources).poll(session, ctrl_c_notify).await
}

async fn recv_startup_update_notice(
    receiver: &mut Option<tokio::sync::mpsc::UnboundedReceiver<StartupUpdateNotice>>,
) -> StartupUpdateEvent {
    match receiver.as_mut() {
        Some(rx) => match rx.recv().await {
            Some(notice) => StartupUpdateEvent::Notice(notice),
            None => {
                *receiver = None;
                StartupUpdateEvent::Closed
            }
        },
        None => std::future::pending().await,
    }
}

async fn recv_webmcp_prompt(receiver: &mut Option<tokio::sync::mpsc::Receiver<String>>) -> Option<String> {
    match receiver.as_mut() {
        Some(rx) => match rx.recv().await {
            Some(prompt) => Some(prompt),
            None => {
                *receiver = None;
                None
            }
        },
        None => std::future::pending().await,
    }
}

async fn wait_for_background_completion(controller_notify: Option<&Arc<Notify>>, exec_notify: Option<&Arc<Notify>>) {
    match (controller_notify, exec_notify) {
        (Some(controller), Some(exec)) => {
            tokio::select! {
                _ = controller.notified() => {},
                _ = exec.notified() => {},
            }
        }
        (Some(notify), None) | (None, Some(notify)) => notify.notified().await,
        (None, None) => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests;
