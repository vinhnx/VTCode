use std::thread;
use std::time::Duration;

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use vtcode_core::tools::exec_session::BackgroundShortcutResult;
use vtcode_ui::tui::app::{
    BackgroundTarget, ExecSessionAction, InlineListSelection, LocalAgentKind, TransientSubmission,
};

use super::super::editor::{EditorOpenRequest, bounded_editor_open_requests};
use super::super::ui::background_watch_channel;
use super::*;
use crate::agent::runloop::slash_commands::LiveSlashCommand;
use crate::agent::runloop::unified::state;

/// Routes with no turn and nothing behind the lanes.
fn idle_routes() -> SessionEventRoutes {
    SessionEventRoutes {
        state: Arc::new(CtrlCState::new()),
        notify: Arc::new(Notify::new()),
        steering: None,
        settings: unbounded_channel().0,
        live: unbounded_channel().0,
        editor_open: Arc::new(EditorOpenDispatcher::default()),
        workspace: PathBuf::from("/tmp"),
        exec_sessions: Arc::new(std::sync::OnceLock::new()),
        background_watch: background_watch_channel().0,
    }
}

struct Lanes {
    routes: SessionEventRoutes,
    live: UnboundedReceiver<LiveAction>,
    settings: UnboundedReceiver<InlineEvent>,
}

fn lanes() -> Lanes {
    let (live_sender, live) = unbounded_channel();
    let (settings_sender, settings) = unbounded_channel();
    Lanes {
        routes: SessionEventRoutes {
            live: live_sender,
            settings: settings_sender,
            ..idle_routes()
        },
        live,
        settings,
    }
}

fn exec_action() -> InlineEvent {
    InlineEvent::ExecSessionAction { id: "7".into(), action: ExecSessionAction::Focus }
}

/// A click that reads no interaction-loop state runs at once, turn or no turn.
#[test]
fn clicks_that_need_no_loop_state_always_run_at_once() {
    let cases = [
        (exec_action(), LiveAction::ExecSession { id: "7".into(), action: ExecSessionAction::Focus }),
        (InlineEvent::ForceCancelPtySession, LiveAction::ForceCancel),
        (InlineEvent::OpenToolOutputInEditor("out".into()), LiveAction::OpenToolOutput("out".into())),
        (InlineEvent::OpenToolOutputScrollback("out".into()), LiveAction::ScrollToolOutput("out".into())),
        (InlineEvent::LaunchEditor { draft: "hi".into() }, LiveAction::EditDraft("hi".into())),
        (InlineEvent::OpenUrl("vtcode-evidence:s:1:d".into()), LiveAction::ReviewEvidence("s:1:d".into())),
    ];
    for busy in [false, true] {
        for (event, action) in &cases {
            let mut lanes = lanes();
            let _turn = busy.then(|| lanes.routes.state.begin_turn());
            assert_eq!(lanes.routes.route(event), EventDisposition::Consumed, "{event:?} busy={busy}");
            assert_eq!(lanes.live.try_recv().as_ref(), Ok(action), "busy={busy}");
        }
    }
}

/// The interaction loop is parked during a turn, so these take another lane
/// only then.
#[test]
fn a_running_turn_moves_loop_clicks_to_the_live_lane() {
    let slash = |text: &str| InlineEvent::Submit(text.into());
    let cases = [
        (InlineEvent::ToggleToolDisplayMode, LiveAction::ToggleToolDisplayMode),
        (slash("/clear"), LiveAction::Slash(LiveSlashCommand::Clear)),
        (slash("/jobs"), LiveAction::Slash(LiveSlashCommand::Jobs)),
        (
            slash("/subprocesses stop worker"),
            LiveAction::Slash(LiveSlashCommand::Subprocess(SubprocessManagerAction::Stop { id: "worker".into() })),
        ),
        (slash("/agent close a1"), LiveAction::Slash(LiveSlashCommand::CloseAgent { id: "a1".into() })),
    ];
    for (event, action) in cases {
        let mut idle = lanes();
        assert_eq!(idle.routes.route(&event), EventDisposition::Forward, "{event:?}");
        assert!(idle.live.try_recv().is_err(), "{event:?}");

        let mut busy = lanes();
        let turn = busy.routes.state.begin_turn();
        assert_eq!(busy.routes.route(&event), EventDisposition::Consumed, "{event:?}");
        assert_eq!(busy.live.try_recv(), Ok(action));
        drop(turn);
        assert_eq!(busy.routes.route(&event), EventDisposition::Forward, "the loop is awake again");
    }
}

/// What must wait for the turn says so at once.
#[test]
fn a_click_that_has_to_wait_is_acknowledged() {
    let cases = [
        (InlineEvent::CyclePrimaryAgent, EventDisposition::Forward),
        (InlineEvent::SelectPrimaryAgent { name: Some("plan".into()) }, EventDisposition::Forward),
        (InlineEvent::RequestInlinePromptSuggestion("d".into()), EventDisposition::Consumed),
        (InlineEvent::Submit("/copy".into()), EventDisposition::Consumed),
    ];
    for (event, disposition) in cases {
        let mut lanes = lanes();
        let _turn = lanes.routes.state.begin_turn();
        assert_eq!(lanes.routes.route(&event), disposition, "{event:?}");
        assert!(matches!(lanes.live.try_recv(), Ok(LiveAction::Notice(_))), "{event:?}");
    }
}

#[tokio::test]
async fn a_prompt_keeps_an_answer_that_looks_like_a_command() {
    let mut lanes = lanes();
    let _turn = lanes.routes.state.begin_turn();
    let prompt = lanes.routes.state.begin_prompt().await;
    let answer = InlineEvent::Submit("/clear".into());
    assert_eq!(lanes.routes.route(&answer), EventDisposition::Forward);
    assert!(lanes.live.try_recv().is_err());
    drop(prompt);
    assert_eq!(lanes.routes.route(&answer), EventDisposition::Consumed);
}

#[test]
fn a_link_is_asked_about_by_whoever_is_awake() {
    let link = InlineEvent::OpenUrl("https://example.com".into());
    let mut lanes = lanes();
    assert_eq!(lanes.routes.route(&link), EventDisposition::Forward);
    assert!(lanes.settings.try_recv().is_err());
    let _turn = lanes.routes.state.begin_turn();
    assert_eq!(lanes.routes.route(&link), EventDisposition::Consumed);
    assert!(matches!(lanes.settings.try_recv(), Ok(InlineEvent::OpenUrl(url)) if url == "https://example.com"));
}

/// Queued as well, the answer would reach the next prompt and approve it.
#[test]
fn an_answer_to_a_mid_turn_dialog_reaches_nothing_else() {
    let answer = InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
        InlineListSelection::ConfigAction("url_guard:approve".into()),
    )));
    let mut lanes = lanes();
    let _turn = lanes.routes.state.begin_turn();
    assert_eq!(lanes.routes.route(&answer), EventDisposition::Forward, "a turn prompt is waiting for it");
    let _ = lanes.settings.try_recv();
    let _dialog = lanes.routes.state.open_mid_turn_dialog().expect("free surface");
    assert_eq!(lanes.routes.route(&answer), EventDisposition::Consumed);
    assert!(matches!(lanes.settings.try_recv(), Ok(InlineEvent::Transient(_))));
}

/// The picker and the goal confirmation can be replaced by a prompt, which then
/// owns the answers.
#[tokio::test]
async fn a_settings_dialog_and_a_prompt_never_share_an_answer() {
    let cancel = InlineEvent::Transient(TransientEvent::Cancelled);
    let mut lanes = lanes();
    let _turn = lanes.routes.state.begin_turn();
    lanes.routes.state.set_settings_dialog_open(true);
    assert_eq!(lanes.routes.route(&cancel), EventDisposition::Consumed, "queued, it would deny the next approval");
    assert!(lanes.settings.try_recv().is_ok());

    let _prompt = lanes.routes.state.begin_prompt().await;
    assert_eq!(lanes.routes.route(&cancel), EventDisposition::Forward);
    assert!(lanes.settings.try_recv().is_err(), "the prompt's answer must not reach the picker");
}

#[test]
fn a_closed_lane_leaves_the_event_to_the_loop() {
    let routes = idle_routes();
    let _turn = routes.state.begin_turn();
    for event in [
        exec_action(),
        InlineEvent::ToggleToolDisplayMode,
        InlineEvent::OpenUrl("https://a.b".into()),
    ] {
        assert_eq!(routes.route(&event), EventDisposition::Forward, "{event:?}");
    }
}

#[test]
fn backgrounding_waits_for_the_manager_then_answers_at_once() {
    let mut lanes = lanes();
    assert_eq!(lanes.routes.route(&InlineEvent::BackgroundOperation), EventDisposition::Forward);
    let workspace = std::env::temp_dir();
    let pty_sessions = vtcode_core::tools::registry::PtySessionManager::new(workspace.clone(), Default::default());
    let manager = vtcode_core::tools::exec_session::ExecSessionManager::new(workspace, pty_sessions);
    let _ = lanes.routes.exec_sessions.set(manager);
    assert_eq!(lanes.routes.route(&InlineEvent::BackgroundOperation), EventDisposition::Consumed);
    assert!(matches!(
        lanes.live.try_recv(),
        Ok(LiveAction::Subprocess(SubprocessManagerAction::ToggleDefault)
            | LiveAction::ReportBackground(BackgroundShortcutResult::Requested))
    ));
}

#[test]
fn session_tui_interrupt_callback_only_cancels_after_cancel_is_handled() {
    let state = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    let (settings_events, _settings_rx) = unbounded_channel();
    let callback = SessionEventRoutes {
        state: state.clone(),
        notify,
        settings: settings_events,
        ..idle_routes()
    }
    .into_callback();

    let _ = callback(&InlineEvent::Interrupt);
    state.mark_cancel_handled();
    thread::sleep(Duration::from_millis(250));
    let _ = callback(&InlineEvent::Interrupt);

    assert!(state.is_cancel_requested());
    assert!(!state.is_exit_requested());
}

#[tokio::test]
async fn session_tui_exit_callback_wakes_waiters_and_survives_a_fresh_submission() {
    let state = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    let (settings_events, _) = unbounded_channel();
    let callback = SessionEventRoutes {
        state: state.clone(),
        notify: notify.clone(),
        settings: settings_events,
        ..idle_routes()
    }
    .into_callback();
    let _ = callback(&InlineEvent::Interrupt);
    state.mark_cancel_handled();
    let _ = callback(&InlineEvent::Exit);
    // Ordinary quit records the reversible gate intent; the terminal
    // latch commits only on confirmation (or host-forced exit).
    assert!(state.is_quit_requested());
    assert!(!state.is_exit_requested());
    let _ = callback(&InlineEvent::Submit("a fresh request".into()));
    state.reset();
    assert!(!state.is_exit_requested());
    assert!(state.is_quit_pending(), "quit intent survives stop resets until Stay/confirm");
    tokio::time::timeout(Duration::from_millis(100), notify.notified())
        .await
        .expect("stored stop notification");
}

#[test]
fn file_open_callback_forwards_out_of_band_without_idle_drain() {
    let state = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    let (sender, mut receiver) = bounded_editor_open_requests();
    let dispatcher = Arc::new(EditorOpenDispatcher::default());
    dispatcher.set_sender(sender);
    let (settings_events, _settings_rx) = unbounded_channel();
    let callback = SessionEventRoutes {
        state,
        notify,
        settings: settings_events,
        editor_open: dispatcher,
        ..idle_routes()
    }
    .into_callback();

    let _ = callback(&InlineEvent::OpenFileInEditor("/tmp/demo.rs".to_string()));

    let request = receiver.try_recv().expect("callback should forward file-open immediately");
    assert_eq!(
        request,
        EditorOpenRequest::from_raw_target("/tmp/demo.rs", &PathBuf::from("/tmp")).expect("valid editor target")
    );
}

#[test]
fn file_open_callback_without_sender_is_noop() {
    let state = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    let (settings_events, _settings_rx) = unbounded_channel();
    let callback = SessionEventRoutes {
        state,
        notify,
        settings: settings_events,
        ..idle_routes()
    }
    .into_callback();

    let _ = callback(&InlineEvent::OpenFileInEditor("/tmp/demo.rs".to_string()));
}

#[test]
fn busy_model_and_goal_steers_route_to_settings_events() {
    let state = Arc::new(CtrlCState::new());
    state.open_steering_window();
    let notify = Arc::new(Notify::new());
    let (steering_tx, mut steering_rx) = unbounded_channel::<SteeringMessage>();
    let (settings_events, mut settings_rx) = unbounded_channel();
    let callback = SessionEventRoutes {
        state,
        notify,
        steering: Some(steering_tx),
        settings: settings_events,
        ..idle_routes()
    }
    .into_callback();

    for text in ["/model", "/model foo"] {
        let _ = callback(&InlineEvent::Steer(text.into()));
        let forwarded = settings_rx.try_recv().expect("model steer must reach settings task");
        assert!(matches!(forwarded, InlineEvent::Steer(_)), "expected Steer for {text}");
        assert!(steering_rx.try_recv().is_err(), "{text} must not become follow-up steering");
    }
    for text in ["/goal", "/goal ship it"] {
        let _ = callback(&InlineEvent::GoalCommand(text.into()));
        let forwarded = settings_rx.try_recv().expect("goal command must reach settings task");
        assert!(
            matches!(forwarded, InlineEvent::GoalCommand(input) if input.text == text),
            "expected GoalCommand for {text}"
        );
        assert!(steering_rx.try_recv().is_err(), "{text} must not become follow-up steering");
    }
}

#[test]
fn ordinary_steer_still_routes_to_steering_channel() {
    let state = Arc::new(CtrlCState::new());
    state.open_steering_window();
    let notify = Arc::new(Notify::new());
    let (steering_tx, mut steering_rx) = unbounded_channel::<SteeringMessage>();
    let (settings_events, mut settings_rx) = unbounded_channel();
    let callback = SessionEventRoutes {
        state: state.clone(),
        notify,
        steering: Some(steering_tx),
        settings: settings_events,
        ..idle_routes()
    }
    .into_callback();

    let _ = callback(&InlineEvent::Steer("keep going".into()));
    match steering_rx.try_recv() {
        Ok(SteeringMessage::FollowUpInput(steer)) => {
            assert!(steer.client_id.is_some(), "the handoff must carry the pending-row identity");
        }
        other => panic!("expected a FollowUpInput steer, got: {other:?}"),
    }
    assert!(settings_rx.try_recv().is_err());
    assert!(
        state.take_pending_steer(&"keep going".into()).is_some(),
        "a successful handoff must register a pending row so the runloop does not queue twice"
    );
}

#[test]
fn steer_row_edit_tombstones_at_send_time_before_the_poll_drains_it() {
    let state = Arc::new(CtrlCState::new());
    state.open_steering_window();
    let notify = Arc::new(Notify::new());
    let (steering_tx, mut steering_rx) = unbounded_channel::<SteeringMessage>();
    let (settings_events, _settings_rx) = unbounded_channel();
    let callback = SessionEventRoutes {
        state: state.clone(),
        notify,
        steering: Some(steering_tx),
        settings: settings_events,
        ..idle_routes()
    }
    .into_callback();

    let _ = callback(&InlineEvent::Steer("keep going".into()));
    let seq = match steering_rx.try_recv() {
        Ok(SteeringMessage::FollowUpInput(steer)) => steer.client_id.expect("handoff carries the row identity"),
        other => panic!("expected a FollowUpInput steer, got: {other:?}"),
    };

    // Acknowledged-id edit: tombstoned synchronously at send time, so a
    // mid-turn steering boundary later in this same turn drops the intent
    // even though the EditQueue event itself drains only between turns.
    let _ = callback(&InlineEvent::EditQueue {
        entry_id: Some(state::steer_entry_id(seq)),
        text: "keep going".into(),
        target_is_steer: true,
    });
    assert!(state.is_steer_cancelled(seq), "ack-id steer edit must tombstone at send time");
    assert!(state.has_cancelled_steer_text("keep going"));

    // Optimistic local-id edit of a steer row: newest matching steer is
    // tombstoned by text at send time.
    let _ = callback(&InlineEvent::Steer("second".into()));
    let seq_second = match steering_rx.try_recv() {
        Ok(SteeringMessage::FollowUpInput(steer)) => steer.client_id.expect("handoff carries the row identity"),
        other => panic!("expected a FollowUpInput steer, got: {other:?}"),
    };
    let _ = callback(&InlineEvent::EditQueue {
        entry_id: Some("local-qe-optimistic".into()),
        text: "second".into(),
        target_is_steer: true,
    });
    assert!(state.is_steer_cancelled(seq_second), "local-id steer edit must tombstone at send time");
}

/// The runloop applies both events only between turns, and until then every
/// steer outcome republishes the cached queue.
#[test]
fn discarded_rows_do_not_come_back_while_the_turn_runs() {
    use vtcode_ui::tui::app::{InlineCommand, InlineHandle};
    use vtcode_ui::tui::queue::{QueuedInput, queue_snapshot};

    let state = Arc::new(CtrlCState::new());
    state.open_steering_window();
    let (steering_tx, mut steering_rx) = unbounded_channel::<SteeringMessage>();
    let callback = SessionEventRoutes {
        state: state.clone(),
        steering: Some(steering_tx),
        ..idle_routes()
    }
    .into_callback();
    let (commands, mut published) = unbounded_channel();
    let handle = InlineHandle::new_for_tests(commands);
    let mut republished = || {
        state.publish_merged_queued_inputs(&handle);
        let mut labels = Vec::new();
        while let Ok(command) = published.try_recv() {
            if let InlineCommand::SetQueuedInputs { entries } = command {
                labels = entries.into_iter().map(|entry| entry.label).collect();
            }
        }
        labels
    };
    let queue = ["a", "b", "c"].map(|text| QueuedInput::new(text.into(), None)).into();
    let entries = queue_snapshot(&queue);
    let deleted = entries[1].1.id.clone();
    state.publish_merged_with_queue(&handle, entries);

    let _ = callback(&InlineEvent::EditQueue {
        entry_id: Some(deleted),
        text: "b".into(),
        target_is_steer: false,
    });
    assert_eq!(republished(), ["a", "c"]);

    let _ = callback(&InlineEvent::Steer("steer".into()));
    let Ok(SteeringMessage::FollowUpInput(steer)) = steering_rx.try_recv() else {
        panic!("the steer goes to the turn");
    };
    assert_eq!(republished(), ["a", "c", "steer"]);
    let _ = callback(&InlineEvent::ClearQueue);
    assert!(republished().is_empty());
    assert!(state.is_steer_cancelled(steer.client_id.expect("row identity")));

    let _ = callback(&InlineEvent::Steer("later".into()));
    assert_eq!(republished(), ["later"], "a clear never reaches a later steer");
}

#[test]
fn steer_after_the_turn_closed_steering_falls_back_to_the_queue() {
    let state = Arc::new(CtrlCState::new());
    state.open_steering_window();
    state.close_steering_window();
    let (steering_tx, mut steering_rx) = unbounded_channel();
    let (settings_events, _settings_rx) = unbounded_channel();
    let callback = SessionEventRoutes {
        state: state.clone(),
        notify: Arc::new(Notify::new()),
        steering: Some(steering_tx),
        settings: settings_events,
        ..idle_routes()
    }
    .into_callback();

    let _ = callback(&InlineEvent::Steer("too late".into()));
    assert!(steering_rx.try_recv().is_err(), "nothing would answer it until some later turn");
    assert!(state.take_pending_steer(&"too late".into()).is_none(), "unpaired, so the runloop queues it");
}

#[test]
fn steer_without_steering_sender_registers_no_receipt() {
    let state = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    let (settings_events, _settings_rx) = unbounded_channel();
    let callback = SessionEventRoutes {
        state: state.clone(),
        notify,
        settings: settings_events,
        ..idle_routes()
    }
    .into_callback();

    let _ = callback(&InlineEvent::Steer("queue me".into()));
    assert!(
        state.pending_steer_snapshots().is_empty(),
        "an undelivered steer must have no pending row so the runloop queues it"
    );
}

#[test]
fn transient_overlay_events_reach_settings_task_for_picker() {
    let state = Arc::new(CtrlCState::new());
    let notify = Arc::new(Notify::new());
    let (settings_events, mut settings_rx) = unbounded_channel();
    let callback = SessionEventRoutes {
        state,
        notify,
        settings: settings_events,
        ..idle_routes()
    }
    .into_callback();

    let _ = callback(&InlineEvent::Transient(TransientEvent::Cancelled));
    assert!(matches!(settings_rx.try_recv(), Ok(InlineEvent::Transient(TransientEvent::Cancelled))));
}

#[test]
fn session_event_callback_forwards_background_viewer_requests_immediately() {
    let (settings_events, _settings_rx) = unbounded_channel();
    let (watch_sender, watch) = background_watch_channel();
    let callback = SessionEventRoutes {
        state: Arc::new(CtrlCState::new()),
        notify: Arc::new(Notify::new()),
        settings: settings_events,
        background_watch: watch_sender,
        ..idle_routes()
    }
    .into_callback();

    let target = BackgroundTarget {
        kind: LocalAgentKind::ExecSession,
        id: "exec-1".to_string(),
    };
    let _ = callback(&InlineEvent::WatchBackgroundTranscript(Some(target.clone())));
    assert_eq!(*watch.borrow(), Some(target));
    let _ = callback(&InlineEvent::WatchBackgroundTranscript(None));
    assert_eq!(*watch.borrow(), None);
}

#[test]
fn quit_keys_at_the_open_quit_dialog_quit_now() {
    for key in [InlineEvent::Interrupt, InlineEvent::Exit] {
        let state = Arc::new(CtrlCState::new());
        let (settings_events, _settings_rx) = unbounded_channel();
        let callback = SessionEventRoutes {
            state: state.clone(),
            notify: Arc::new(Notify::new()),
            settings: settings_events,
            ..idle_routes()
        }
        .into_callback();
        let _ = callback(&InlineEvent::Exit);
        assert!(!state.is_exit_requested(), "the first quit only asks");
        state.set_quit_dialog_open(true);
        let _ = callback(&key);
        assert!(state.is_exit_requested(), "{key:?}");
        assert!(!state.is_cancel_requested());
    }
}
