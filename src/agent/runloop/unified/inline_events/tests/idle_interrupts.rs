//! Stop ownership at the idle boundary: channel FIFO order decides whether a
//! TUI interrupt belongs to a submitted turn or must be settled while idle.

use super::*;
use crate::agent::runloop::unified::inline_events::{InlineEventLoopResources, poll_inline_loop_action};
use crate::agent::runloop::unified::overlay_prompt::{OverlayWaitOutcome, wait_for_overlay_submission};
use crate::agent::runloop::unified::stop_requests::{await_with_stop, request_local_cancel};
use std::time::Duration;
use vtcode_ui::tui::app::{InlineHeaderContext, InlineSession};

/// Poll the idle loop once with the given buffered events, pre-seeded queue,
/// notice latch, and pause flag. Returns the action plus the post-poll queue
/// texts, pause flag, and last published overlay snapshot.
async fn poll_buffered_ex(
    events: Vec<InlineEvent>,
    ctrl_c_state: &Arc<CtrlCState>,
    initial_queue: &[&str],
    notice_displayed: bool,
    queue_paused: bool,
) -> (InlineLoopAction, Vec<String>, bool, Option<Vec<String>>) {
    poll_with_deferred(Vec::new(), events, ctrl_c_state, initial_queue, notice_displayed, queue_paused).await
}

/// [`poll_buffered_ex`] after a dialog of the last turn deferred some events.
async fn poll_with_deferred(
    deferred: Vec<InlineEvent>,
    events: Vec<InlineEvent>,
    ctrl_c_state: &Arc<CtrlCState>,
    initial_queue: &[&str],
    notice_displayed: bool,
    queue_paused: bool,
) -> (InlineLoopAction, Vec<String>, bool, Option<Vec<String>>) {
    let (command_tx, mut command_rx) = tokio::sync::mpsc::unbounded_channel();
    let (event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel::<InlineEvent>();
    let ctrl_c_notify = Arc::new(Notify::new());
    for event in events {
        if matches!(event, InlineEvent::Interrupt) {
            request_local_cancel(ctrl_c_state, &ctrl_c_notify);
        }
        event_tx.send(event).expect("queue event");
    }
    let handle = InlineHandle::new_for_tests(command_tx);
    for event in deferred {
        handle.defer_event(event).expect("defer event");
    }
    let mut session = InlineSession {
        handle: handle.clone(),
        events: event_rx,
        worker: None,
    };
    let mut renderer = AnsiRenderer::with_inline_ui(handle.clone(), Default::default());
    let interrupts = InlineInterruptCoordinator::new(ctrl_c_state.as_ref());
    let mut ctrl_c_notice_displayed = notice_displayed;
    let mut queued_inputs: VecDeque<QueuedInput> = initial_queue
        .iter()
        .map(|text| QueuedInput::new((*text).into(), None))
        .collect();
    let mut prefer_latest_queued_input_once = false;
    let mut queue_paused_after_interrupt = queue_paused;
    let mut model_picker_state = None;
    let mut palette_state = None;
    let mut config = runtime_config();
    let mut vt_cfg = None;
    let mut provider_client: Box<dyn uni::LLMProvider> = Box::new(DummyProvider);
    let session_bootstrap = SessionBootstrap::default();
    let mut startup_update_notice_rx = None;
    let mut header_context = InlineHeaderContext::default();
    let mut webmcp_prompt_receiver = None;
    let resources = InlineEventLoopResources {
        renderer: &mut renderer,
        handle: &handle,
        interrupts,
        ctrl_c_notice_displayed: &mut ctrl_c_notice_displayed,
        queued_inputs: &mut queued_inputs,
        prefer_latest_queued_input_once: &mut prefer_latest_queued_input_once,
        queue_paused_after_interrupt: &mut queue_paused_after_interrupt,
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
        editor_open_dispatcher: Arc::new(EditorOpenDispatcher::default()),
        exec_sessions: None,
        tool_registry: None,
        background_completion_notify: None,
        exec_completion_notify: None,
        webmcp_prompt_receiver: &mut webmcp_prompt_receiver,
        idle_wake_delay: Duration::from_millis(5),
        ctrl_c_state,
    };
    let action = poll_inline_loop_action(&mut session, &ctrl_c_notify, resources)
        .await
        .expect("poll should succeed");
    drop(event_tx);
    let mut overlay = None;
    while let Ok(command) = command_rx.try_recv() {
        if let InlineCommand::SetQueuedInputs { entries } = command {
            overlay = Some(entries.into_iter().map(|entry| entry.label).collect::<Vec<String>>());
        }
    }
    let queued_texts = queued_inputs.iter().map(|queued| queued.input.text.clone()).collect();
    (action, queued_texts, queue_paused_after_interrupt, overlay)
}

/// Queue `events` exactly as the TUI would (the send-time callback latches an
/// `Interrupt` before the event is enqueued), then poll the idle loop once.
/// The notice already showed for any pending stop, so this poll drains.
async fn poll_buffered(events: Vec<InlineEvent>, ctrl_c_state: &Arc<CtrlCState>) -> InlineLoopAction {
    poll_buffered_ex(events, ctrl_c_state, &[], true, false).await.0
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

/// Regression for the Esc-during-turn queue vanish: the turn consumes the
/// stop (`ExitArmed`) before the idle loop polls, so the requested-case
/// notice could never fire and the preserved queue silently auto-ran.
#[tokio::test]
async fn handled_cancel_with_queued_input_pauses_and_publishes_overlay() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    ctrl_c_state.request_local_cancel();
    ctrl_c_state.mark_cancel_handled();
    let (action, queued, paused, overlay) =
        poll_buffered_ex(vec![], &ctrl_c_state, &["queued prompt"], false, false).await;
    assert!(matches!(action, InlineLoopAction::Continue));
    assert_eq!(queued, ["queued prompt"], "preserved queue stays intact");
    assert!(paused, "interrupt with a queue pauses auto-dispatch");
    assert_eq!(
        overlay,
        Some(vec!["queued prompt".to_string()]),
        "overlay must keep showing the preserved queue, not publish an empty dismissal"
    );
}

/// The dominant reported path: the follow-up was queued *during* the
/// running turn, so at poll start it still sits in the event channel and
/// the authoritative queue is empty. The drain folds it in (clearing the
/// stop phase); the pause must still engage instead of auto-dispatching.
#[tokio::test]
async fn queue_submit_drained_after_cancel_pauses_instead_of_dispatching() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    ctrl_c_state.request_local_cancel();
    ctrl_c_state.mark_cancel_handled();
    let (action, queued, paused, overlay) =
        poll_buffered_ex(vec![InlineEvent::QueueSubmit("queued prompt".into())], &ctrl_c_state, &[], false, false)
            .await;
    assert!(matches!(action, InlineLoopAction::Continue));
    assert_eq!(queued, ["queued prompt"], "drained queue submission is preserved");
    assert!(paused, "interrupt-preserved queue pauses instead of auto-dispatching");
    assert_eq!(overlay, Some(vec!["queued prompt".to_string()]));
}

#[tokio::test]
async fn paused_queue_does_not_auto_dispatch() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    ctrl_c_state.request_local_cancel();
    ctrl_c_state.mark_cancel_handled();
    let (action, queued, paused, _overlay) =
        poll_buffered_ex(vec![], &ctrl_c_state, &["queued prompt"], true, true).await;
    assert!(matches!(action, InlineLoopAction::Continue));
    assert_eq!(queued, ["queued prompt"]);
    assert!(paused);
}

#[tokio::test]
async fn process_latest_queued_resumes_paused_queue() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    ctrl_c_state.request_local_cancel();
    ctrl_c_state.mark_cancel_handled();
    let (action, queued, paused, _overlay) =
        poll_buffered_ex(vec![InlineEvent::ProcessLatestQueued], &ctrl_c_state, &["first", "second"], true, true).await;
    assert!(
        matches!(action, InlineLoopAction::SubmitQueued(ref q) if q.input.text == "second"),
        "Ctrl+Enter-on-empty promotes the newest preserved entry"
    );
    assert_eq!(queued, ["first"]);
    assert!(!paused);
}

#[tokio::test]
async fn plain_submit_resumes_paused_queue_behind_preserved_fifo() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    ctrl_c_state.request_local_cancel();
    ctrl_c_state.mark_cancel_handled();
    let (action, queued, paused, _overlay) =
        poll_buffered_ex(vec![InlineEvent::Submit("later".into())], &ctrl_c_state, &["earlier"], true, true).await;
    assert!(
        matches!(action, InlineLoopAction::SubmitQueued(ref q) if q.input.text == "earlier"),
        "preserved FIFO head dispatches before the resuming text"
    );
    assert_eq!(queued, ["later"], "resuming text queues behind the preserved entries");
    assert!(!paused);
}

#[tokio::test]
async fn slash_submit_does_not_resume_paused_queue() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    ctrl_c_state.request_local_cancel();
    ctrl_c_state.mark_cancel_handled();
    let (action, queued, paused, _overlay) =
        poll_buffered_ex(vec![InlineEvent::Submit("/clear".into())], &ctrl_c_state, &["earlier"], true, true).await;
    assert!(matches!(action, InlineLoopAction::Submit(input) if input.text == "/clear"));
    assert_eq!(queued, ["earlier"]);
    assert!(paused, "immediate slash commands leave the pause untouched");
}

#[tokio::test]
async fn queue_submit_while_paused_stays_paused() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    ctrl_c_state.request_local_cancel();
    ctrl_c_state.mark_cancel_handled();
    let (action, queued, paused, _overlay) =
        poll_buffered_ex(vec![InlineEvent::QueueSubmit("another".into())], &ctrl_c_state, &["earlier"], true, true)
            .await;
    assert!(matches!(action, InlineLoopAction::Continue));
    assert_eq!(queued, ["earlier", "another"]);
    assert!(paused);
}

#[tokio::test]
async fn clearing_the_queue_drops_what_came_before_it_and_keeps_the_rest() {
    let ctrl_c_state = Arc::new(CtrlCState::new());
    let events = vec![
        InlineEvent::QueueSubmit("before".into()),
        InlineEvent::ClearQueue,
        InlineEvent::QueueSubmit("after".into()),
        InlineEvent::QueueSubmit("last".into()),
    ];
    let (action, queued, ..) = poll_buffered_ex(events, &ctrl_c_state, &["seeded"], true, false).await;
    assert!(matches!(action, InlineLoopAction::SubmitQueued(queued) if queued.input.text == "after"));
    assert_eq!(queued, ["last"]);
}

/// An approval dialog reads the event channel during a turn, so it can defer the
/// user's queue changes. They are older than what the channel holds afterwards.
#[tokio::test]
async fn queue_changes_that_a_dialog_deferred_apply_before_newer_ones() {
    let take_back = |text: &str| InlineEvent::EditQueue {
        entry_id: Some("local-1".into()),
        text: text.into(),
        target_is_steer: false,
    };
    let submit = |text: &str| InlineEvent::QueueSubmit(text.into());
    let cases = [
        ("clear after the dialog", vec![submit("gone")], vec![InlineEvent::ClearQueue], None),
        ("delete after the dialog", vec![submit("gone")], vec![take_back("gone")], None),
        (
            "prompt after the clear",
            vec![submit("gone"), InlineEvent::ClearQueue],
            vec![submit("new")],
            Some("new"),
        ),
        ("order of the prompts", vec![submit("first")], vec![submit("second")], Some("first")),
    ];
    for (case, deferred, events, runs) in cases {
        let ctrl_c_state = Arc::new(CtrlCState::new());
        let (action, queued, ..) = poll_with_deferred(deferred, events, &ctrl_c_state, &[], true, false).await;
        let ran = match action {
            InlineLoopAction::SubmitQueued(queued) => Some(queued.input.text),
            _ => None,
        };
        assert_eq!(ran.as_deref(), runs, "{case}");
        assert!(!queued.contains(&"gone".to_string()), "{case}: {queued:?}");
    }
}
