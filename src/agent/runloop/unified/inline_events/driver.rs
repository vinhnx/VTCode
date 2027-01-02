//! Waits for the next thing the idle session has to do.

use std::time::Duration;

use anyhow::Result;
use vtcode_config::constants::ui::CHAT_INPUT_PLACEHOLDER_INTERRUPTED;
use vtcode_core::exec::events::InterjectionSource;
use vtcode_core::hooks::SessionEndReason;
use vtcode_tui_runtime::utils::ansi::MessageStyle;
use vtcode_ui::tui::app::InlineEvent;

use super::InlineLoopAction;
use super::events::{process_event, record_interjection};
use crate::agent::runloop::unified::turn::Session;
use crate::agent::runloop::unified::turn::primary_agent_switch::select_queued_agent;
use crate::agent::runloop::unified::turn::session::interaction_loop::InteractionOutcome;
use crate::updater::display_update_notice;

const EXIT: InlineLoopAction = InlineLoopAction::Outcome(InteractionOutcome::Exit { reason: SessionEndReason::Exit });

/// Handle the buffered input events, then run the next queued prompt, or wait up
/// to `idle_wait` for something new.
pub(crate) async fn poll_input(s: &mut Session<'_>, idle_wait: Duration) -> Result<InlineLoopAction> {
    let action = next_action(s, idle_wait).await;
    s.flush_queue();
    action
}

async fn next_action(s: &mut Session<'_>, idle_wait: Duration) -> Result<InlineLoopAction> {
    // Look before the drain: prompts queued during the turn only reach the queue
    // in the drain, and handling them clears the stop. A later check would miss
    // the very queue that the interrupt must pause.
    let stopped = s.ctrl_c_state.is_cancel_requested() || s.ctrl_c_state.is_cancel_handled();
    let was_paused = s.queue.is_paused();
    if announce_stop(s)? {
        return Ok(InlineLoopAction::Continue);
    }

    let drained = drain_events(s).await;
    if let Ok(Some(action)) = drained {
        return Ok(action);
    }
    // Keep what the drain queued, paused, with one notice. If the queue was
    // paused before, it either still is (and the notice was shown) or an event
    // in the drain resumed it on purpose.
    let preserve = stopped && !was_paused && !s.queue.is_empty() && !s.ctrl_c_notice_displayed;
    if preserve {
        show_stop_notice(s)?;
    }
    drained?;
    if preserve {
        return Ok(InlineLoopAction::Continue);
    }

    if let Some(action) = take_queued(s).await? {
        return Ok(action);
    }

    // The UI is gone: nobody is left to answer the picker, which holds deferred
    // input. Without that input there is nothing to wait for.
    if s.session.events.is_closed() {
        s.model_picker_state = None;
        if !s.handle.has_deferred_event() {
            return Ok(EXIT);
        }
    }

    let event = wait_for_event(s, idle_wait).await;
    if s.ctrl_c_state.is_exit_requested() {
        return Ok(EXIT);
    }
    // The event has already left the channel. Handle it before a stop that came
    // later, so a submitted turn is not lost.
    if let Some(event) = event {
        return process_event(s, event).await;
    }
    announce_stop(s)?;
    Ok(InlineLoopAction::Continue)
}

/// Handle every buffered event, so that queued prompts are all in the queue
/// before the first of them runs. Stops early at an event that needs the
/// interaction loop. An error does not abandon the events after it.
async fn drain_events(s: &mut Session<'_>) -> Result<Option<InlineLoopAction>> {
    // Reading the channel never waits, so a burst (large paste, resize storm,
    // held key) would starve other tasks without a pause.
    const EVENTS_PER_YIELD: usize = 32;

    // A dialog of the finished turn read the channel too and deferred what it
    // found there. Those queue changes come first, or a clear would run before
    // the prompt that it takes back.
    let mut deferred = s.handle.take_deferred_queue_events().into_iter();
    let mut result = Ok(None);
    let mut handled = 0;
    while let Some(event) = deferred.next().or_else(|| s.session.events.try_recv().ok()) {
        s.handle.release_answered_transient(&event);
        match process_event(s, event).await {
            Ok(InlineLoopAction::Continue) => {}
            Ok(action) => return Ok(Some(action)),
            Err(error) => {
                tracing::warn!(%error, "input event failed; handling the remaining buffered events");
                result = result.and(Err(error));
            }
        }
        handled += 1;
        if handled % EVENTS_PER_YIELD == 0 {
            tokio::task::yield_now().await;
        }
    }
    result
}

/// The next queued prompt, unless something holds the queue: a pause, a stop or
/// exit, a quit dialog (Stay must find the queue untouched), or a model picker,
/// which would take the prompt as its answer.
async fn take_queued(s: &mut Session<'_>) -> Result<Option<InlineLoopAction>> {
    let held = s.queue.is_paused()
        || s.model_picker_state.is_some()
        || s.ctrl_c_state.is_quit_pending()
        || s.ctrl_c_state.is_cancel_requested()
        || s.ctrl_c_state.is_cancel_handled()
        || s.ctrl_c_state.is_exit_requested();
    if held {
        return Ok(None);
    }
    let Some(queued) = s.queue.take_next() else {
        return Ok(None);
    };
    record_interjection(s, InterjectionSource::Queue, &queued.input);
    select_queued_agent(s, queued.primary_agent.as_deref()).await?;
    Ok(Some(InlineLoopAction::Submit(queued.input)))
}

/// Wait for an input event. `None` means that something else ended the wait.
async fn wait_for_event(s: &mut Session<'_>, idle_wait: Duration) -> Option<InlineEvent> {
    // An open picker takes the next submission as its answer, possibly an API
    // key, so only live UI events may reach it.
    let picker_open = s.model_picker_state.is_some();
    let agents_done = s
        .tool_registry
        .subagent_controller()
        .map(|controller| controller.background_completion_notify());
    let Session {
        session,
        startup_update_notice_rx: updates,
        webmcp_prompt_receiver: bridge,
        exec_completion_notify: commands_done,
        ctrl_c_notify,
        handle,
        header_context,
        ..
    } = s;
    // A source that is missing or closed yields `None`, which leaves the others.
    tokio::select! {
        biased;
        event = async {
            if picker_open { session.next_live_event().await } else { session.next_event().await }
        } => event,
        Some(notice) = async { updates.as_mut()?.recv().await } => {
            display_update_notice(handle, header_context, &notice);
            None
        }
        Some(prompt) = async { bridge.as_mut()?.recv().await }, if !picker_open => {
            Some(InlineEvent::WebmcpSubmit(prompt.into()))
        }
        Some(()) = async { let _: () = agents_done.as_ref()?.notified().await;
        Some(()) } => None,
        Some(()) = async { let _: () = commands_done.as_ref()?.notified().await;
        Some(()) } => None,
        () = ctrl_c_notify.notified() => None,
        () = tokio::time::sleep(idle_wait) => None,
    }
}

/// Tell the user about a stop, once. Returns whether it did.
fn announce_stop(s: &mut Session<'_>) -> Result<bool> {
    let requested = s.ctrl_c_state.is_cancel_requested();
    if !requested && !s.ctrl_c_state.is_cancel_handled() {
        s.ctrl_c_notice_displayed = false;
        return Ok(false);
    }
    // The turn that a handled stop cancelled has reported it. Only a queue that
    // it paused still needs a word, or the queue looks dismissed.
    if s.ctrl_c_notice_displayed || (!requested && s.queue.is_empty()) {
        return Ok(false);
    }
    show_stop_notice(s)?;
    Ok(true)
}

fn show_stop_notice(s: &mut Session<'_>) -> Result<()> {
    s.renderer.line_if_not_empty(MessageStyle::Output)?;
    let preserved = match s.queue.pause() {
        0 => String::new(),
        count => format!(
            " Preserved {count} queued message(s) — paused. Submit a new message or press Ctrl+Enter to resume."
        ),
    };
    s.renderer
        .line(MessageStyle::Info, &format!("Interrupt received. Stopping task...{preserved}"))?;
    s.handle.set_placeholder(Some(CHAT_INPUT_PLACEHOLDER_INTERRUPTED.to_owned()));
    s.ctrl_c_notice_displayed = true;
    Ok(())
}
