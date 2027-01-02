use std::sync::Arc;

use anyhow::Result;
use tokio::sync::Notify;
use tokio::task;
use vtcode_core::notifications::NotificationEvent;
#[cfg(not(test))]
use vtcode_core::notifications::send_global_notification;
use vtcode_tui_runtime::interfaces::ui::UiSession;
use vtcode_ui::tui::app::{
    InlineEvent, InlineHandle, InlineListSelection, TransientEvent, TransientRequest, TransientSubmission,
};

use super::quit_guard::{QUIT_STAY_ACTION, QUIT_STOP_ACTION};
use super::state::CtrlCState;

/// Attention intent for a blocking overlay. Navigation, help, and pickers use
/// `show_overlay_and_wait` directly and deliberately do not notify.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OverlayAttention {
    Permission,
    Question,
}

impl OverlayAttention {
    fn event(self, request: &TransientRequest) -> NotificationEvent {
        let title = match request {
            TransientRequest::List(request) => sanitize_attention_title(&request.title),
            TransientRequest::Wizard(request) => sanitize_attention_title(&request.title),
            TransientRequest::Modal(_)
            | TransientRequest::Diff(_)
            | TransientRequest::FilePalette(_)
            | TransientRequest::AgentPalette(_)
            | TransientRequest::HistoryPicker
            | TransientRequest::SlashPalette
            | TransientRequest::TaskPanel(_)
            | TransientRequest::LocalAgents(_)
            | TransientRequest::ToggleGoalPanel => "VT Code".to_string(),
        };
        match self {
            Self::Permission => NotificationEvent::PermissionPrompt {
                title: "VT Code approval required".to_string(),
                message: format!("Review the `{title}` prompt in VT Code."),
            },
            Self::Question => NotificationEvent::HumanInTheLoop {
                prompt: title,
                context: "Waiting for your response in VT Code.".to_string(),
            },
        }
    }
}

fn sanitize_attention_title(title: &str) -> String {
    let sanitized = vtcode_commons::sanitizer::sanitize_terminal_text(title, 120);
    if sanitized.trim().is_empty() {
        "VT Code".to_string()
    } else {
        sanitized
    }
}

/// Notify for a blocking overlay without including its body, choices, or
/// user-entered content in the external notification.
pub(crate) async fn notify_overlay_attention(request: &TransientRequest) {
    send_attention_notification(OverlayAttention::Permission.event(request)).await;
}

#[cfg_attr(test, expect(clippy::unused_async, reason = "only the real delivery awaits"))]
async fn send_attention_notification(event: NotificationEvent) {
    #[cfg(test)]
    {
        // Unit tests must never reach real terminal or OS notification
        // backends. Keep the seam local to this delivery boundary.
        ATTENTION_EVENTS.with(|events| events.borrow_mut().push(event));
    }
    #[cfg(not(test))]
    if let Err(error) = send_global_notification(event).await {
        tracing::debug!(error = %error, "Failed to emit overlay attention notification");
    }
}

#[cfg(test)]
thread_local! {
    static ATTENTION_EVENTS: std::cell::RefCell<Vec<NotificationEvent>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub(crate) fn take_attention_events() -> Vec<NotificationEvent> {
    ATTENTION_EVENTS.with(|events| std::mem::take(&mut *events.borrow_mut()))
}

#[derive(Debug)]
pub(crate) enum OverlayWaitOutcome<T> {
    Submitted(T),
    Cancelled,
    Interrupted,
    /// A bridge prompt arrived while a modal owned the input surface. The
    /// prompt was requeued and must be handled after the modal closes.
    Deferred,
    Exit,
}

pub(crate) async fn show_permission_and_wait<S, T, F>(
    handle: &InlineHandle,
    session: &mut S,
    request: TransientRequest,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    map_submission: F,
) -> Result<OverlayWaitOutcome<T>>
where
    S: UiSession + ?Sized,
    F: FnMut(TransientSubmission) -> Option<T>,
{
    let _wait = handle.program_status_wait(vtcode_commons::program_status::InteractionKind::Permission);
    show_overlay_and_wait_with_attention(
        handle,
        session,
        request,
        ctrl_c_state,
        ctrl_c_notify,
        OverlayAttention::Permission,
        map_submission,
    )
    .await
}

pub(crate) async fn show_question_and_wait<S, T, F>(
    handle: &InlineHandle,
    session: &mut S,
    request: TransientRequest,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    map_submission: F,
) -> Result<OverlayWaitOutcome<T>>
where
    S: UiSession + ?Sized,
    F: FnMut(TransientSubmission) -> Option<T>,
{
    let _wait = handle.program_status_wait(vtcode_commons::program_status::InteractionKind::Question);
    show_overlay_and_wait_with_attention(
        handle,
        session,
        request,
        ctrl_c_state,
        ctrl_c_notify,
        OverlayAttention::Question,
        map_submission,
    )
    .await
}

pub(crate) async fn show_overlay_and_wait<S, T, F>(
    handle: &InlineHandle,
    session: &mut S,
    request: TransientRequest,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    map_submission: F,
) -> Result<OverlayWaitOutcome<T>>
where
    S: UiSession + ?Sized,
    F: FnMut(TransientSubmission) -> Option<T>,
{
    show_overlay_and_wait_inner(handle, session, request, ctrl_c_state, ctrl_c_notify, None, map_submission).await
}

/// Show a blocking overlay that does not own a program-status wait guard but
/// still requires an answer, such as plan approval or the update prompt.
pub(crate) async fn show_overlay_and_wait_with_attention<S, T, F>(
    handle: &InlineHandle,
    session: &mut S,
    request: TransientRequest,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    attention: OverlayAttention,
    map_submission: F,
) -> Result<OverlayWaitOutcome<T>>
where
    S: UiSession + ?Sized,
    F: FnMut(TransientSubmission) -> Option<T>,
{
    show_overlay_and_wait_inner(handle, session, request, ctrl_c_state, ctrl_c_notify, Some(attention), map_submission)
        .await
}

async fn show_overlay_and_wait_inner<S, T, F>(
    handle: &InlineHandle,
    session: &mut S,
    request: TransientRequest,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    attention: Option<OverlayAttention>,
    map_submission: F,
) -> Result<OverlayWaitOutcome<T>>
where
    S: UiSession + ?Sized,
    F: FnMut(TransientSubmission) -> Option<T>,
{
    tracing::info!(
        target: "vtcode.planning_workflow",
        "show_overlay_and_wait: showing transient request"
    );
    // A quit dialog opened mid-turn must be answered before this replaces it.
    let _owner = ctrl_c_state.begin_prompt().await;
    let notification = attention.map(|attention| attention.event(&request));
    handle.show_transient(request);
    handle.force_redraw();
    task::yield_now().await;
    if let Some(event) = notification {
        send_attention_notification(event).await;
    }
    let result = wait_for_overlay_submission(handle, session, ctrl_c_state, ctrl_c_notify, map_submission).await;
    tracing::info!(
        target: "vtcode.planning_workflow",
        overlay_result = "completed",
        "show_overlay_and_wait: completed"
    );
    result
}

pub(crate) async fn wait_for_overlay_submission<S, T, F>(
    handle: &InlineHandle,
    session: &mut S,
    ctrl_c_state: &Arc<CtrlCState>,
    ctrl_c_notify: &Arc<Notify>,
    mut map_submission: F,
) -> Result<OverlayWaitOutcome<T>>
where
    S: UiSession + ?Sized,
    F: FnMut(TransientSubmission) -> Option<T>,
{
    // Read only live UI events. The UI closes an answered surface before it
    // emits the answer, and `next_event` serves deferred input as soon as no
    // surface is active, so deferred input would outrank the answer: deferring
    // it again span forever ("Waiting for approval" with no prompt left), and
    // a deferred bridge prompt discarded the user's decision. Everything that
    // is not an answer goes straight to the session queue, so it also survives
    // a caller that drops this future on a timeout.
    let _owner = ctrl_c_state.begin_prompt().await;
    let outcome: Result<OverlayWaitOutcome<T>> = 'wait: loop {
        if ctrl_c_state.is_cancel_requested() {
            break 'wait Ok(OverlayWaitOutcome::Interrupted);
        }
        // An ordinary quit intent recorded elsewhere (second Ctrl+C /
        // Ctrl+D callback) interrupts this modal as a cancel — never as
        // a silent exit — so the deferred Exit event reaches the quit
        // guard at the next boundary instead of bypassing it. The quit
        // dialog itself is exempt: it owns the decision.
        if ctrl_c_state.is_quit_requested() && !ctrl_c_state.is_quit_confirmed() && !ctrl_c_state.is_quit_dialog_open()
        {
            break 'wait Ok(OverlayWaitOutcome::Interrupted);
        }

        let notify = ctrl_c_notify.clone();
        tracing::debug!(
            target: "vtcode.planning_workflow",
            "wait_for_overlay_submission: waiting for event"
        );
        let wake = tokio::select! {
            _ = notify.notified() => None,
            event = session.next_live_event() => Some(event),
        };
        let wake_source = match &wake {
            Some(Some(_)) => "event",
            Some(None) => "events_closed",
            None => "control_notification",
        };
        tracing::debug!(
            target: "vtcode.planning_workflow",
            wake_source,
            "wait_for_overlay_submission: wait wake-up"
        );

        let event = match wake {
            Some(Some(event)) => event,
            // The UI is gone, so no answer can arrive.
            Some(None) => break 'wait Ok(OverlayWaitOutcome::Exit),
            None => {
                if ctrl_c_state.is_quit_confirmed() {
                    break 'wait Ok(OverlayWaitOutcome::Exit);
                }
                // A wake alone is not an answer: the permit can be left over
                // from the keypress that opened this prompt. The checks at
                // the top of the loop act on real stop and quit state.
                continue 'wait;
            }
        };

        if is_answered_mid_turn(ctrl_c_state, &event) {
            continue 'wait;
        }

        match event {
            InlineEvent::Interrupt => {
                tracing::info!(
                    target: "vtcode.planning_workflow",
                    "wait_for_overlay_submission: interrupt event"
                );
                crate::agent::runloop::unified::stop_requests::request_local_cancel(ctrl_c_state, ctrl_c_notify);
                break 'wait Ok(OverlayWaitOutcome::Interrupted);
            }
            InlineEvent::Transient(TransientEvent::Submitted(submission)) => {
                tracing::info!(
                    target: "vtcode.planning_workflow",
                    submission = "received",
                    "wait_for_overlay_submission: submitted event"
                );
                if ctrl_c_state.is_cancel_requested() {
                    // A stop arrived while the answer was in flight (desktop
                    // stop dual-delivers beside queued input): the stop wins,
                    // so preserve the latch instead of acting on the answer.
                    break 'wait Ok(OverlayWaitOutcome::Interrupted);
                }
                ctrl_c_state.reset_handled_cancel();
                if let Some(mapped) = map_submission(submission) {
                    break 'wait Ok(OverlayWaitOutcome::Submitted(mapped));
                }
            }
            InlineEvent::Transient(TransientEvent::Cancelled) | InlineEvent::Cancel => {
                tracing::info!(
                    target: "vtcode.planning_workflow",
                    "wait_for_overlay_submission: cancelled event"
                );
                if ctrl_c_state.is_cancel_requested() {
                    // A stop arrived with the dismiss (desktop stop queues a
                    // dismiss beside its out-of-band signal): report
                    // interruption without resetting the latch, so the turn
                    // stops instead of continuing as a plain denial.
                    break 'wait Ok(OverlayWaitOutcome::Interrupted);
                }
                ctrl_c_state.reset_handled_cancel();
                break 'wait Ok(OverlayWaitOutcome::Cancelled);
            }
            InlineEvent::Exit => {
                tracing::info!(
                    target: "vtcode.planning_workflow",
                    "wait_for_overlay_submission: exit event"
                );
                if ctrl_c_state.is_quit_dialog_open() {
                    // Second quit keypress at the quit dialog: the
                    // documented emergency escape.
                    ctrl_c_state.reset_handled_cancel();
                    break 'wait Ok(OverlayWaitOutcome::Exit);
                }
                // Unrelated modal: defer the quit intent (no silent
                // loss) and cancel this prompt safely; the idle guard
                // confirms or stays once the modal is gone.
                break 'wait session.defer_event(InlineEvent::Exit).map(|()| OverlayWaitOutcome::Cancelled);
            }
            InlineEvent::WebmcpSubmit(input) => {
                break 'wait session
                    .defer_event(InlineEvent::WebmcpSubmit(input))
                    .map(|()| OverlayWaitOutcome::Deferred);
            }
            event @ (InlineEvent::Submit(_)
            | InlineEvent::QueueSubmit(_)
            | InlineEvent::Steer(_)
            | InlineEvent::RejectedSteerFallback { .. }
            // Dropping these would run a prompt that the user took back.
            | InlineEvent::EditQueue { .. }
            | InlineEvent::ClearQueue
            | InlineEvent::GoalCommand(_)) => {
                // A host can submit before it receives the startup overlay.
                // InlineSession holds deferred events until the overlay closes.
                // Steer must be deferred too: dropping it here silently loses
                // a user's live input with no queue fallback.
                if let Err(error) = session.defer_event(event) {
                    break 'wait Err(error);
                }
            }
            event @ (InlineEvent::CyclePrimaryAgent | InlineEvent::SelectPrimaryAgent { .. }) => {
                defer_agent_switch(session, event);
            }
            InlineEvent::Transient(_) => {}
            _ => {
                tracing::debug!(
                    target: "vtcode.planning_workflow",
                    event_type = "other",
                    "wait_for_overlay_submission: other event"
                );
            }
        }
    };
    close_overlay(handle).await;
    outcome
}

/// Keep an agent switch for the end of the turn, as the user was told. A full
/// queue loses the switch, never the decision that the prompt waits for.
fn defer_agent_switch<S: UiSession + ?Sized>(session: &mut S, event: InlineEvent) {
    if let Err(error) = session.defer_event(event) {
        tracing::warn!(%error, "dropped an agent switch behind a prompt");
    }
}

/// Whether a mid-turn quit dialog already acted on this queued event. The
/// session channel is parked during a turn, so the `Exit` that opened the
/// dialog arrives again later and must not ask a second time.
pub(crate) fn is_answered_mid_turn(ctrl_c_state: &CtrlCState, event: &InlineEvent) -> bool {
    matches!(event, InlineEvent::Exit) && ctrl_c_state.is_answered_quit_event()
}

/// Whether `event` can answer the quit confirmation dialog.
pub(crate) fn is_quit_dialog_answer(event: &InlineEvent) -> bool {
    match event {
        InlineEvent::Transient(TransientEvent::Cancelled) => true,
        InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
            InlineListSelection::ConfigAction(action),
        ))) => matches!(action.as_str(), QUIT_STAY_ACTION | QUIT_STOP_ACTION),
        _ => false,
    }
}

async fn close_overlay(handle: &InlineHandle) {
    handle.close_transient();
    handle.force_redraw();
    task::yield_now().await;
}

#[cfg(test)]
mod tests;
