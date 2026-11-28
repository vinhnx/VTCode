//! Stop ownership at the idle boundary: channel FIFO order decides whether a
//! TUI interrupt belongs to a submitted turn or must be settled while idle.

use super::*;
use crate::agent::runloop::unified::inline_events::{InlineEventLoopResources, poll_inline_loop_action};
use crate::agent::runloop::unified::overlay_prompt::{OverlayWaitOutcome, wait_for_overlay_submission};
use crate::agent::runloop::unified::stop_requests::{await_with_stop, request_local_cancel};
use std::time::Duration;
use vtcode_ui::tui::app::{InlineHeaderContext, InlineSession};

/// Queue `events` exactly as the TUI would (the send-time callback latches an
/// `Interrupt` before the event is enqueued), then poll the idle loop once.
async fn poll_buffered(events: Vec<InlineEvent>, ctrl_c_state: &Arc<CtrlCState>) -> InlineLoopAction {
    let (command_tx, _command_rx) = tokio::sync::mpsc::unbounded_channel();
    let (event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel::<InlineEvent>();
    let ctrl_c_notify = Arc::new(Notify::new());
    for event in events {
        if matches!(event, InlineEvent::Interrupt) {
            request_local_cancel(ctrl_c_state, &ctrl_c_notify);
        }
        event_tx.send(event).expect("queue event");
    }
    let handle = InlineHandle::new_for_tests(command_tx);
    let mut session = InlineSession {
        handle: handle.clone(),
        events: event_rx,
        worker: None,
    };
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let interrupts = InlineInterruptCoordinator::new(ctrl_c_state.as_ref());
    // The notice already showed for any pending stop, so this poll drains.
    let mut ctrl_c_notice_displayed = true;
    let mut queued_inputs = VecDeque::new();
    let mut prefer_latest_queued_input_once = false;
    let mut model_picker_state = None;
    let mut palette_state = None;
    let mut config = runtime_config();
    let mut vt_cfg = None;
    let mut provider_client: Box<dyn uni::LLMProvider> = Box::new(DummyProvider);
    let session_bootstrap = SessionBootstrap::default();
    let mut startup_update_notice_rx = None;
    let mut header_context = InlineHeaderContext::default();
    let (editor_open_sender, _editor_open_receiver) = bounded_editor_open_requests();
    let mut webmcp_prompt_receiver = None;
    let resources = InlineEventLoopResources {
        renderer: &mut renderer,
        handle: &handle,
        interrupts,
        ctrl_c_notice_displayed: &mut ctrl_c_notice_displayed,
        queued_inputs: &mut queued_inputs,
        prefer_latest_queued_input_once: &mut prefer_latest_queued_input_once,
        model_picker_state: &mut model_picker_state,
        palette_state: &mut palette_state,
        config: &mut config,
        vt_cfg: &mut vt_cfg,
        provider_client: &mut provider_client,
        session_bootstrap: &session_bootstrap,
        full_auto: false,
        startup_update_notice_rx: &mut startup_update_notice_rx,
        header_context: &mut header_context,
        conversation_history: &mut Vec::new(),
        session_stats: &mut SessionStats::default(),
        context_manager: &mut ContextManager::default_for_test(),
        session_id: "test-session",
        thread_id: "test-thread",
        lifecycle_hooks: None,
        harness_emitter: None,
        editor_open_sender: &editor_open_sender,
        editor_open_dispatcher: Arc::new(EditorOpenDispatcher::new(true)),
        exec_sessions: None,
        tool_registry: None,
        background_completion_notify: None,
        exec_completion_notify: None,
        webmcp_prompt_receiver: &mut webmcp_prompt_receiver,
        idle_wake_delay: Duration::from_millis(5),
        ctrl_c_state,
        ctrl_c_notify: &ctrl_c_notify,
    };
    let action = poll_inline_loop_action(&mut session, &ctrl_c_notify, resources)
        .await
        .expect("poll should succeed");
    drop(event_tx);
    action
}

async fn turn_prep_admits(ctrl_c_state: &CtrlCState) -> bool {
    await_with_stop(ctrl_c_state, &Notify::new(), async {}).await.is_some()
}

#[tokio::test]
async fn interrupt_queued_before_a_submission_does_not_cancel_it() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let action = poll_buffered(vec![InlineEvent::Interrupt, InlineEvent::Submit("next".into())], &ctrl_c_state).await;
    assert!(matches!(action, InlineLoopAction::Submit(input) if input.text == "next"));
    assert!(turn_prep_admits(&ctrl_c_state).await, "a stop pressed before Enter must not cancel the new turn");
}

#[tokio::test]
async fn interrupt_queued_after_a_submission_still_cancels_that_turn() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let action = poll_buffered(vec![InlineEvent::Submit("next".into()), InlineEvent::Interrupt], &ctrl_c_state).await;
    assert!(matches!(action, InlineLoopAction::Submit(input) if input.text == "next"));
    assert!(ctrl_c_state.is_cancel_requested(), "a stop pressed after Enter belongs to that turn");
    assert!(!turn_prep_admits(&ctrl_c_state).await);
}

/// Ctrl+C inside an idle slash-command picker (e.g. `/rewind`) latches the
/// stop inside the overlay wait; the idle command boundary must settle it.
#[tokio::test]
async fn idle_overlay_interrupt_is_settled_at_the_command_boundary() {
    let mut host = vtcode_ui::tui::app::new_host_session();
    let handle = host.session.handle.clone();
    let (ctrl_c_state, ctrl_c_notify) = ctrl_c_handles();
    handle.show_list_modal("Rewind".into(), Vec::new(), Vec::new(), None, None);
    host.input.send(InlineEvent::Interrupt).expect("queue interrupt");
    let outcome =
        wait_for_overlay_submission(&handle, &mut host.session, &ctrl_c_state, &ctrl_c_notify, |_| None::<()>)
            .await
            .expect("overlay result");
    assert!(matches!(outcome, OverlayWaitOutcome::Interrupted));
    assert!(!turn_prep_admits(&ctrl_c_state).await, "the overlay leaves the stop latched");

    // `CommandProcessingResult::ContinueLoop` boundary in the idle loop.
    ctrl_c_state.mark_cancel_handled();
    assert!(turn_prep_admits(&ctrl_c_state).await);
    assert!(!ctrl_c_state.is_exit_requested());
}
