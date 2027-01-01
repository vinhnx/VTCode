//! One input event at a time.

use anyhow::Result;
use vtcode_core::exec::events::{InterjectedEvent, InterjectionSource, RedirectKind, ThreadEvent};
use vtcode_core::hooks::SessionEndReason;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::{InlineEvent, SubmittedInput};

use super::evidence::{EVIDENCE_LINK_PREFIX, review_evidence};
use super::{InlineLoopAction, exec_session_actions, modal, steer};
use crate::agent::runloop::unified::interactive_features::suggest_inline_prompt;
use crate::agent::runloop::unified::overlay_prompt::is_answered_mid_turn;
use crate::agent::runloop::unified::quit_guard::confirm_quit;
use crate::agent::runloop::unified::session_settings::tool_display_mode_notice;
use crate::agent::runloop::unified::text_editor::{edit_draft, open_tool_output, scroll_tool_output};
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::turn::primary_agent_switch::{cycle_primary_agent, select_primary_agent};
use crate::agent::runloop::unified::turn::session::interaction_loop::InteractionOutcome;

pub(super) async fn process_event(s: &mut Session<'_>, event: InlineEvent) -> Result<InlineLoopAction> {
    if is_answered_mid_turn(&s.ctrl_c_state, &event) {
        return Ok(InlineLoopAction::Continue);
    }
    match event {
        InlineEvent::Submit(input) => return submit(s, input).await,
        // The picker takes the next submission as its answer, so the prompt
        // waits until the picker closes.
        InlineEvent::WebmcpSubmit(_) if s.model_picker_state.is_some() => s.handle.defer_event(event)?,
        InlineEvent::WebmcpSubmit(input) => return Ok(submit_prompt(s, input)),
        InlineEvent::QueueSubmit(input) => queue_submit(s, input),
        InlineEvent::ProcessLatestQueued => {
            // An explicit resume: a handled stop would hold the queue.
            note_submission(s);
            s.queue.prefer_latest_next();
            s.queue.resume();
        }
        InlineEvent::Steer(input) => steer::steer(s, input)?,
        // A queue edit may have taken the message back since the watcher
        // deferred it.
        InlineEvent::RejectedSteerFallback { seq, input } => {
            if !s.ctrl_c_state.is_steer_cancelled(seq) {
                queue_submit(s, input);
            }
        }
        InlineEvent::EditQueue { entry_id, text, target_is_steer } => {
            steer::edit_queue(s, entry_id, &text, target_is_steer);
        }
        // The send-time route already cancelled the pending steers.
        InlineEvent::ClearQueue => s.queue.clear(),
        InlineEvent::Transient(event) => return modal::handle_transient(s, event).await,
        InlineEvent::Cancel => {
            s.renderer
                .line(MessageStyle::Info, "Cancellation request noted. No active run to stop.")?;
        }
        InlineEvent::ForceCancelPtySession => {
            exec_session_actions::force_cancel(&mut s.renderer, &s.tool_registry, s.ctrl_c_state.is_force_kill())
                .await?;
        }
        InlineEvent::Exit => {
            if confirm_quit(s).await? {
                return Ok(InlineLoopAction::Outcome(InteractionOutcome::Exit { reason: SessionEndReason::Exit }));
            }
        }
        InlineEvent::Interrupt => {
            if let Err(error) = modal::cancel(s) {
                tracing::warn!(%error, "could not close the open dialog on interrupt");
            }
            // Esc / Ctrl+C from the TUI is a cancellation-only request; emergency
            // double-signal exit stays with the OS signal handler. A running turn
            // receives the stop at send time (event callback or host handles);
            // only the idle loop drains this channel, and FIFO order means any
            // submission queued before this event already started its turn. No
            // turn is in flight here, so settle the stop: re-latching it would
            // cancel the next submission during preparation.
            s.ctrl_c_state.settle_cancel();
        }
        InlineEvent::BackgroundOperation => {
            // Host adapters (desktop) queue this event without the TUI
            // send-time callback that pre-requests the promotion, so request
            // it here when no shortcut result exists.
            let exec_sessions = s.tool_registry.exec_session_manager();
            let result = exec_sessions
                .take_background_shortcut_result()
                .or_else(|| exec_sessions.request_foreground_background());
            let Some(result) = result else {
                note_submission(s);
                return Ok(InlineLoopAction::Submit("/subprocesses toggle".into()));
            };
            exec_session_actions::show_background_result(&mut s.renderer, &s.handle, result)?;
        }
        InlineEvent::ExecSessionAction { id, action } => {
            let exec_sessions = s.tool_registry.exec_session_manager();
            exec_session_actions::run(&mut s.renderer, &s.handle, &exec_sessions, &id, action).await?;
        }
        InlineEvent::LaunchEditor { draft } => {
            edit_draft(&mut s.renderer, &s.handle, s.vt_cfg.as_ref(), &s.config.workspace, &draft).await?;
        }
        InlineEvent::RequestInlinePromptSuggestion(draft) => suggest_inline_prompt(s, &draft).await?,
        InlineEvent::CyclePrimaryAgent => cycle_primary_agent(s).await?,
        InlineEvent::SelectPrimaryAgent { name } => select_primary_agent(s, name.as_deref()).await?,
        InlineEvent::ToggleToolDisplayMode => {
            let mode = s.renderer.toggle_tool_display_mode();
            if let Some(config) = s.vt_cfg.as_mut() {
                config.ui.tool_display_mode = mode;
            }
            s.renderer.line(MessageStyle::Status, tool_display_mode_notice(mode))?;
        }
        InlineEvent::OpenToolOutputInEditor(text) => {
            open_tool_output(&mut s.renderer, &s.handle, s.vt_cfg.as_ref(), &s.config.workspace, &text).await?;
        }
        InlineEvent::OpenToolOutputScrollback(text) => {
            scroll_tool_output(&mut s.renderer, &s.handle, s.vt_cfg.as_ref(), text).await?;
        }
        // The TUI callback opens files itself. This serves the hosts that have
        // no callback, and the request that it could not take.
        InlineEvent::OpenFileInEditor(path) => {
            s.editor_open_dispatcher.try_open(&path, &s.config.workspace);
        }
        InlineEvent::OpenUrl(url) => match url.strip_prefix(EVIDENCE_LINK_PREFIX) {
            Some(reference) => {
                review_evidence(&mut s.renderer, &s.handle, s.harness_emitter.as_ref(), reference).await?;
            }
            None => modal::guard_url(s, url)?,
        },
        // Served when they were sent, by the session event callback or the TUI.
        InlineEvent::GoalCommand(_)
        | InlineEvent::Pause
        | InlineEvent::Resume
        | InlineEvent::WatchBackgroundTranscript(_)
        | InlineEvent::ScrollLineUp
        | InlineEvent::ScrollLineDown
        | InlineEvent::ScrollPageUp
        | InlineEvent::ScrollPageDown
        | InlineEvent::JumpToLastChange
        | InlineEvent::FileSelected(_)
        | InlineEvent::HistoryPrevious
        | InlineEvent::HistoryNext => {}
    }
    Ok(InlineLoopAction::Continue)
}

async fn submit(s: &mut Session<'_>, input: SubmittedInput) -> Result<InlineLoopAction> {
    // An open picker takes the line as its answer, which may be an API key. It
    // never reaches a command, the queue, or the durable event log.
    if s.model_picker_state.is_some() {
        note_submission(s);
        return Ok(InlineLoopAction::Submit(input.trim_text()));
    }
    // Slash commands are application actions, not stdin for the focused process
    // and not prompts that queue.
    let is_command = input.text.trim_start().starts_with('/');
    if !is_command && let Some(session_id) = s.tool_registry.exec_session_manager().focused_session_id() {
        send_to_exec_session(s, &session_id, input).await?;
        return Ok(InlineLoopAction::Continue);
    }
    note_submission(s);
    let input = input.trim_text();
    let input = if is_command {
        input
    } else {
        match resume_queue_with(s, input) {
            Some(input) => input,
            None => return Ok(InlineLoopAction::Continue),
        }
    };
    record_interjection(s, InterjectionSource::Direct, &input);
    Ok(InlineLoopAction::Submit(input))
}

/// A prompt from the WebMCP bridge. It stays a prompt even when it starts with a
/// slash.
fn submit_prompt(s: &mut Session<'_>, input: SubmittedInput) -> InlineLoopAction {
    note_submission(s);
    let input = input.trim_text();
    if input.is_empty() {
        return InlineLoopAction::Continue;
    }
    let Some(input) = resume_queue_with(s, input) else {
        return InlineLoopAction::Continue;
    };
    record_interjection(s, InterjectionSource::Queue, &input);
    InlineLoopAction::SubmitPrompt(input)
}

pub(super) fn queue_submit(s: &mut Session<'_>, input: SubmittedInput) {
    note_submission(s);
    let input = input.trim_text();
    if !input.is_empty() {
        s.queue.push(input, s.header_context.primary_agent.clone());
    }
}

/// A new submission resumes a queue that an interrupt paused. The preserved
/// prompts run first, so the new one joins them at the back and comes back as
/// `None`.
fn resume_queue_with(s: &mut Session<'_>, input: SubmittedInput) -> Option<SubmittedInput> {
    if !s.queue.is_paused() {
        return Some(input);
    }
    s.queue.resume();
    if s.queue.is_empty() || input.is_empty() {
        return Some(input);
    }
    s.queue.push(input, s.header_context.primary_agent.clone());
    None
}

/// The user moved on from a handled stop. A stop that is still pending belongs
/// to the turn that starts now, so it stays.
fn note_submission(s: &mut Session<'_>) {
    s.ctrl_c_state.reset_handled_cancel();
    s.ctrl_c_notice_displayed = false;
}

async fn send_to_exec_session(s: &mut Session<'_>, session_id: &str, input: SubmittedInput) -> Result<()> {
    if input.has_attachments() {
        s.renderer.line(
            MessageStyle::Warning,
            "Focused exec sessions accept text input only; remove attachments before sending a line.",
        )?;
        s.handle.restore_input_draft(input);
        return Ok(());
    }
    let exec_sessions = s.tool_registry.exec_session_manager();
    match exec_sessions
        .send_input_to_session(session_id, input.text.as_bytes(), true)
        .await
    {
        Ok(_) => s
            .renderer
            .line(MessageStyle::Info, &format!("Sent input to exec session {session_id}.")),
        Err(error) => {
            exec_sessions.clear_focused_session();
            s.handle.restore_input_draft(input);
            s.renderer
                .line(MessageStyle::Error, &format!("Failed to send input to exec session {session_id}: {error}"))
        }
    }
}

pub(super) fn record_interjection(s: &Session<'_>, source: InterjectionSource, input: &SubmittedInput) {
    if input.is_empty() {
        return;
    }
    let Some(emitter) = s.harness_emitter.as_ref() else {
        return;
    };
    let images = input.attachments.iter().filter(|part| part.is_image()).count();
    if let Err(error) = emitter.emit(interjected_event(source, images as u32, &input.text)) {
        tracing::warn!(%error, "could not record a submitted prompt");
    }
}

/// Build the durable interjection record. Interjections reach the event log
/// and archived recent prompts, so pasted credentials are redacted first.
pub(crate) fn interjected_event(source: InterjectionSource, image_count: u32, text: &str) -> ThreadEvent {
    ThreadEvent::Interjected(InterjectedEvent {
        text: Some(Box::new(vtcode_commons::sanitizer::redact_secrets(text.to_owned()))),
        source,
        image_count,
        redirect_kind: RedirectKind::Interjection,
    })
}
