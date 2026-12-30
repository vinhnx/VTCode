//! Threads that run side by side: parking, returning, and closing.

use super::super::SubmissionDraft;
use super::*;
use crate::desktop::transport::BackendEventSender;
use vtcode_desktop_protocol::{SessionSummary, ThreadEventNotification, method};
use vtcode_exec_events::{ThreadEvent, TurnCompletedEvent, TurnStartedEvent, Usage, VersionedThreadEvent};

mod window_requests;

struct Desktop {
    window: AnyWindowHandle,
    view: Entity<DesktopView>,
    /// The service of `thread-b`, which is shown and runs `turn-b`.
    running: FakeService,
}

fn summary(session_id: &str) -> SessionSummary {
    SessionSummary {
        session_id: session_id.into(),
        title: Some(format!("Title of {session_id}")),
        workspace: std::env::temp_dir().display().to_string(),
        completed: false,
        resumable: true,
        size_bytes: 0,
        updated_at: None,
        needs_attention: None,
    }
}

fn open(cx: &mut TestAppContext) -> Desktop {
    while take_launched().is_some() {}
    let (window, view) = open_desktop(cx);
    let (commands, requests) = tokio::sync::mpsc::channel(16);
    let events = view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        view.workspace = Some(std::env::temp_dir());
        view.config_page.cli_config_settings =
            Some(std::rc::Rc::new(vtcode_desktop_protocol::ConfigSettingsSnapshot {
                settings: Vec::new(),
                target_versions: Vec::new(),
                omitted_sensitive: 0,
                omitted_large: 0,
                omitted_limit: 0,
            }));
        view.session_list.sessions = ["thread-a", "thread-b", "thread-c"].map(summary).into();
        view.session_list.session_list_received = true;
        view.selected_session_id = Some("thread-b".into());
        view.session_list.open_tabs = vec!["thread-a".into(), "thread-b".into()];
        view.running = true;
        view.turn_lifecycle.active_turn_id = Some("turn-b".into());
        view.transcript.push(TranscriptItem::new(
            "message-b".into(),
            "assistant".into(),
            "VT Code".into(),
            "Working on it".into(),
        ));
        view.start_event_drain(cx);
        view.event_tx.clone()
    });
    cx.run_until_parked();
    Desktop {
        window,
        view,
        running: FakeService { requests, events },
    }
}

fn event(session_id: &str, turn_id: &str, event: ThreadEvent) -> BackendEvent {
    BackendEvent::ThreadEvent(ThreadEventNotification {
        session_id: session_id.into(),
        turn_id: Some(turn_id.into()),
        event: VersionedThreadEvent::new(event),
    })
}

fn turn_completed(session_id: &str, turn_id: &str) -> BackendEvent {
    event(
        session_id,
        turn_id,
        ThreadEvent::TurnCompleted(TurnCompletedEvent {
            final_response_item_id: None,
            completed_at: None,
            usage: Usage {
                input_tokens: 0,
                output_tokens: 0,
                cached_input_tokens: 0,
                cache_creation_tokens: 0,
            },
            in_progress_exec_sessions: Vec::new(),
        }),
    )
}

fn text(session_id: &str, turn_id: &str, item_id: &str, offset: usize, delta: &str) -> BackendEvent {
    BackendEvent::TextDelta(vtcode_desktop_protocol::ItemTextDelta {
        session_id: session_id.into(),
        turn_id: Some(turn_id.into()),
        item_id: item_id.into(),
        offset,
        delta: delta.into(),
    })
}

fn response(method: &str, result: serde_json::Value) -> BackendEvent {
    BackendEvent::Response {
        method: method.into(),
        result: Some(result),
        error: None,
    }
}

fn deliver(events: &BackendEventSender, event: BackendEvent) {
    events.send(event).expect("the lane still listens");
}

/// Methods waiting at a service, oldest first.
fn requests(service: &mut FakeService) -> Vec<String> {
    let mut methods = Vec::new();
    while let Ok(command) = service.requests.try_recv() {
        match command {
            BackendCommand::Request { method, .. } => methods.push(method),
            BackendCommand::Stop => methods.push("stop".into()),
        }
    }
    methods
}

fn select(desktop: &Desktop, session_id: &str, cx: &mut TestAppContext) -> bool {
    let view = desktop.view.clone();
    cx.update_window(desktop.window, |_, window, cx| {
        let opened = view.update(cx, |view, cx| view.load_session_from_ui(session_id.into(), window, cx));
        window.render_frame(cx);
        opened
    })
    .unwrap()
}

fn loaded(session_id: &str) -> BackendEvent {
    response(
        method::SESSION_LOAD,
        json!({
            "session": {
                "sessionId": session_id,
                "title": session_id,
                "workspace": "/workspace",
                "completed": false,
                "resumable": true,
            },
            "messages": [{"role": "assistant", "text": "Restored answer"}],
        }),
    )
}

/// Answer the handshake and the load of a thread that was just opened.
fn finish_open(service: &mut FakeService, session_id: &str, cx: &mut TestAppContext) {
    connect(service, cx);
    assert_eq!(requests(service).first().map(String::as_str), Some(method::SESSION_LOAD), "nothing delays the load");
    deliver(&service.events, loaded(session_id));
    cx.run_until_parked();
}

fn connect(service: &mut FakeService, cx: &mut TestAppContext) {
    assert_eq!(requests(service), [method::INITIALIZE]);
    deliver(&service.events, response(method::INITIALIZE, accepted_handshake()));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn switching_leaves_the_running_turn_alone_and_returns_at_once(cx: &mut TestAppContext) {
    let mut desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().expect("the thread loads into a service of its own");
    cx.update_window(desktop.window, |_, window, cx| {
        assert!(window.try_find("running-confirm-dialog").is_none(), "nothing has to stop");
        assert!(window.try_find("thread-opening").is_some());
        let view = desktop.view.read(cx);
        assert_eq!(view.selected_session_id.as_deref(), Some("thread-a"), "the tab follows the click");
        assert!(view.is_session_running("thread-b") && !view.is_session_running("thread-a"));
    })
    .unwrap();
    finish_open(&mut other, "thread-a", cx);
    desktop.view.update(cx, |view, _| {
        assert!(view.session_load.opening.is_none());
        assert!(!view.running);
        assert_eq!(view.transcript.len(), 1);
        assert!(view.transcript.position_by_id("message-b").is_none(), "threads do not share rows");
    });
    assert!(requests(&mut desktop.running).is_empty(), "the running thread hears nothing of the switch");

    assert!(select(&desktop, "thread-b", cx));
    assert!(take_launched().is_none(), "an open thread needs no load");
    desktop.view.update(cx, |view, _| {
        assert!(view.running);
        assert_eq!(view.turn_lifecycle.active_turn_id.as_deref(), Some("turn-b"));
        assert!(view.transcript.position_by_id("message-b").is_some());
        assert_eq!(view.session_list.open_tabs.as_slice(), ["thread-a", "thread-b"]);
    });
}

#[gpui_kit::test]
fn a_parked_turn_goes_on_and_is_replayed_in_order(cx: &mut TestAppContext) {
    let desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);

    // More than one full channel: a parked thread must never block its service.
    let mut offset = "Working on it".len();
    for _ in 0..3 {
        for _ in 0..200 {
            deliver(&desktop.running.events, text("thread-b", "turn-b", "message-b", offset, "xy"));
            offset += 2;
        }
        cx.run_until_parked();
    }
    deliver(&desktop.running.events, turn_completed("thread-b", "turn-b"));
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert!(!view.is_session_running("thread-b"), "the sidebar follows the parked turn");
        assert_eq!(view.transcript.len(), 1, "the shown thread is not touched");
        assert!(
            view.session_list
                .sessions
                .iter()
                .any(|row| row.session_id == "thread-b" && row.completed)
        );
    });

    assert!(select(&desktop, "thread-b", cx));
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert!(!view.running);
        let row = view
            .transcript
            .position_by_id("message-b")
            .and_then(|index| view.transcript.get(index))
            .unwrap();
        assert_eq!(row.text.len(), offset, "no delta is lost or applied twice");
        assert!(row.text.ends_with("xyxy"));
    });
}

#[gpui_kit::test]
fn a_parked_question_marks_its_thread_and_keeps_the_typed_answer(cx: &mut TestAppContext) {
    let desktop = open(cx);
    let question = |id: &str| vtcode_desktop_protocol::InteractionRequest {
        session_id: "thread-b".into(),
        turn_id: "turn-b".into(),
        interaction_id: id.into(),
        kind: vtcode_desktop_protocol::InteractionKind::Question,
        wizard: false,
        title: "Which one?".into(),
        details: Vec::new(),
        choices: Vec::new(),
        steps: vec![
            serde_json::from_value(
                json!({ "title": "Which one?", "question": "Which one?", "choices": [], "allowFreeform": true }),
            )
            .unwrap(),
        ],
        selected_choice_id: None,
        selected_choice_ids: Vec::new(),
        plan_markdown: None,
    };
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    deliver(&desktop.running.events, BackendEvent::Interaction(question("question-1")));
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert!(view.interaction_panel.interaction.is_none(), "another thread's question stays there");
        let row = view
            .session_list
            .sessions
            .iter()
            .find(|row| row.session_id == "thread-b")
            .unwrap();
        assert_eq!(view.session_attention(row), Some(vtcode_desktop_protocol::SessionAttentionKind::AwaitingInput));
    });

    assert!(select(&desktop, "thread-b", cx));
    cx.run_until_parked();
    cx.update_window(desktop.window, |_, window, cx| {
        desktop.view.update(cx, |view, cx| {
            assert!(view.interaction_panel.interaction.is_some());
            view.question_answer
                .update(cx, |field, cx| field.set_value("the second", window, cx));
        });
    })
    .unwrap();
    assert!(select(&desktop, "thread-a", cx), "an open question does not hold the user");
    assert!(select(&desktop, "thread-b", cx));
    cx.run_until_parked();
    desktop.view.update(cx, |view, cx| {
        assert_eq!(view.question_answer.read(cx).value(), "the second");
    });
}

#[gpui_kit::test]
fn a_failed_load_returns_to_the_previous_thread(cx: &mut TestAppContext) {
    let desktop = open(cx);
    assert!(select(&desktop, "thread-c", cx));
    let mut other = take_launched().unwrap();
    connect(&mut other, cx);
    deliver(
        &other.events,
        BackendEvent::Response {
            method: method::SESSION_LOAD.into(),
            result: None,
            error: Some("Archive unreadable".into()),
        },
    );
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert_eq!(view.selected_session_id.as_deref(), Some("thread-b"));
        assert!(view.running);
        assert_eq!(view.error.as_deref(), Some("Archive unreadable"));
        assert_eq!(view.session_list.open_tabs.as_slice(), ["thread-a", "thread-b"], "the tab of the failed load goes");
    });
    // The thread that came back still hears its service.
    deliver(&desktop.running.events, turn_completed("thread-b", "turn-b"));
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| assert!(!view.running));
}

#[gpui_kit::test]
fn a_new_thread_opens_beside_the_running_one(cx: &mut TestAppContext) {
    let mut desktop = open(cx);
    cx.update_window(desktop.window, |_, window, cx| {
        window.render_frame(cx);
        window.click("thread-tab-new", cx);
        window.render_frame(cx);
        let view = desktop.view.read(cx);
        assert!(view.selected_session_id.is_none() && view.transcript.is_empty() && !view.running);
        assert!(view.is_session_running("thread-b"));
    })
    .unwrap();
    assert!(requests(&mut desktop.running).is_empty());
    let mut service = take_launched().unwrap();
    connect(&mut service, cx);
    let sent = requests(&mut service);
    assert!(sent.iter().any(|sent| sent == method::CONFIG_DISCOVER));
    assert!(!sent.iter().any(|sent| sent == method::SESSION_LIST), "the window has the list: {sent:?}");
}

#[gpui_kit::test]
fn closing_a_tab_stops_an_idle_thread_and_leaves_a_running_one(cx: &mut TestAppContext) {
    let mut desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    let _refresh = requests(&mut other);

    desktop.view.update(cx, |view, cx| view.close_tab("thread-b", cx));
    desktop
        .view
        .update(cx, |view, _| assert!(view.is_session_running("thread-b"), "work goes on without a tab"));
    assert!(!desktop.running.requests.is_closed());

    assert!(select(&desktop, "thread-b", cx));
    desktop.view.update(cx, |view, cx| view.close_tab("thread-a", cx));
    assert!(matches!(other.requests.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)));

    // Its lock is free only when the service has exited.
    assert!(select(&desktop, "thread-a", cx));
    let mut again = take_launched().unwrap();
    connect(&mut again, cx);
    let sent = requests(&mut again);
    assert!(
        !sent.iter().any(|sent| sent == method::SESSION_LOAD),
        "the load waits for the old service: {sent:?}"
    );
    deliver(&other.events, BackendEvent::Exited { status: Some(0), authentication_required: false });
    cx.run_until_parked();
    assert_eq!(requests(&mut again), [method::SESSION_LOAD]);
    assert!(requests(&mut desktop.running).is_empty());
}

#[gpui_kit::test]
fn only_a_few_idle_threads_keep_their_service(cx: &mut TestAppContext) {
    let desktop = open(cx);
    let mut services = Vec::new();
    for id in ["idle-1", "idle-2", "idle-3", "idle-4", "idle-5"] {
        assert!(select(&desktop, id, cx));
        let mut service = take_launched().unwrap();
        finish_open(&mut service, id, cx);
        let _refresh = requests(&mut service);
        services.push(service);
    }
    let stopped: Vec<bool> = services
        .iter_mut()
        .map(|service| matches!(service.requests.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)))
        .collect();
    // The last is shown, three wait, and the oldest had to go.
    assert_eq!(stopped, [true, false, false, false, false]);
    desktop.view.update(cx, |view, _| {
        assert!(view.is_session_running("thread-b"), "a thread that works is never closed");
    });
}

#[gpui_kit::test]
fn a_lost_parked_service_reports_the_interrupted_turn(cx: &mut TestAppContext) {
    let desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    deliver(&desktop.running.events, BackendEvent::Exited { status: Some(1), authentication_required: false });
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert_eq!(view.selected_session_id.as_deref(), Some("thread-a"));
        assert!(view.backend.is_some() && view.error.is_none(), "the shown thread is not affected");
        assert!(!view.is_session_running("thread-b"));
        let row = view
            .session_list
            .sessions
            .iter()
            .find(|row| row.session_id == "thread-b")
            .unwrap();
        assert_eq!(view.session_attention(row), Some(vtcode_desktop_protocol::SessionAttentionKind::Failed));
    });
    assert!(select(&desktop, "thread-b", cx));
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert!(view.backend.is_none() && !view.running);
        assert!(view.error.is_some());
    });
    assert!(select(&desktop, "thread-a", cx), "a lost thread can be left again");
}

#[gpui_kit::test]
fn deleting_a_parked_thread_waits_for_its_service(cx: &mut TestAppContext) {
    let mut desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    desktop.view.update(cx, |view, cx| view.delete_thread("thread-b", cx));
    desktop.view.update(cx, |view, _| {
        assert_eq!(view.error.as_deref(), Some("Stop this thread's work before deleting it."));
        assert!(view.is_session_running("thread-b"));
    });

    assert!(select(&desktop, "thread-b", cx));
    let _earlier = requests(&mut desktop.running);
    desktop.view.update(cx, |view, cx| view.delete_thread("thread-a", cx));
    assert!(requests(&mut desktop.running).is_empty(), "the thread is still locked");
    deliver(&other.events, BackendEvent::Exited { status: Some(0), authentication_required: false });
    cx.run_until_parked();
    assert_eq!(requests(&mut desktop.running), [method::SESSION_DELETE]);
}

#[gpui_kit::test]
fn quit_asks_while_a_parked_thread_works(cx: &mut TestAppContext) {
    use super::super::quit_confirm::QuitOrigin;
    let desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    cx.update_window(desktop.window, |_, window, cx| {
        desktop
            .view
            .update(cx, |view, cx| view.request_app_quit(QuitOrigin::Window, window, cx));
    })
    .unwrap();
    deliver(
        &other.events,
        response(
            method::SESSION_QUIT_ASSESSMENT,
            json!({
                "sessionId": "thread-a", "state": "idle", "activeTurn": false, "delegatedAgents": 0,
                "backgroundAgents": 0, "execSessions": 0, "execTruncated": false, "queuedInputs": 0,
            }),
        ),
    );
    cx.run_until_parked();
    cx.update_window(desktop.window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("quit-confirm-dialog").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_workspace_switch_waits_for_parked_work(cx: &mut TestAppContext) {
    let desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    desktop.view.update(cx, |view, cx| {
        view.select_workspace(std::env::temp_dir(), cx);
        assert!(!view.workspace_selection.workspace_selection_pending);
        assert!(view.error.is_some());
        view.error = None;
    });
    deliver(&desktop.running.events, turn_completed("thread-b", "turn-b"));
    cx.run_until_parked();
    desktop.view.update(cx, |view, cx| {
        view.select_workspace(std::env::temp_dir(), cx);
        assert!(view.error.is_none());
    });
}

#[gpui_kit::test]
fn a_turn_that_starts_while_parked_marks_the_thread(cx: &mut TestAppContext) {
    let desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    deliver(&desktop.running.events, turn_completed("thread-b", "turn-b"));
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| assert!(!view.is_session_running("thread-b")));
    let started = ThreadEvent::TurnStarted(TurnStartedEvent::default());
    deliver(&desktop.running.events, event("thread-b", "turn-next", started));
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| assert!(view.is_session_running("thread-b")));
}

#[gpui_kit::test]
fn a_load_that_is_overtaken_finishes_in_the_background(cx: &mut TestAppContext) {
    let desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut first = take_launched().unwrap();
    connect(&mut first, cx);
    assert_eq!(requests(&mut first), [method::SESSION_LOAD, method::CONFIG_MODELS]);
    assert!(select(&desktop, "thread-c", cx));
    let mut second = take_launched().unwrap();
    finish_open(&mut second, "thread-c", cx);
    deliver(&first.events, loaded("thread-a"));
    cx.run_until_parked();
    desktop
        .view
        .update(cx, |view, _| assert_eq!(view.selected_session_id.as_deref(), Some("thread-c")));

    assert!(select(&desktop, "thread-a", cx));
    assert!(take_launched().is_none());
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert_eq!(view.selected_session_id.as_deref(), Some("thread-a"));
        assert!(view.session_load.opening.is_none() && view.error.is_none());
        assert_eq!(view.transcript.len(), 1);
    });
}

#[gpui_kit::test]
fn a_pick_overtakes_a_history_move_that_still_loads(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop.view.update(cx, |view, cx| {
        view.pending_navigation = Some(PendingNavigation { target_index: 0, workspace_switch: false });
        assert!(view.open_picked_thread(Some("thread-c".into()), cx));
        assert!(view.pending_navigation.is_none(), "the history must not move to the overtaken target");
        assert_eq!(view.selected_session_id.as_deref(), Some("thread-c"));
    });
}

fn exited() -> BackendEvent {
    BackendEvent::Exited { status: Some(1), authentication_required: false }
}

fn rejected_submit() -> BackendEvent {
    BackendEvent::Response {
        method: method::TURN_SUBMIT.into(),
        result: None,
        error: Some("the attachment is gone".into()),
    }
}

fn draft() -> SubmissionDraft {
    SubmissionDraft {
        prompt: "Do not lose me".into(),
        attachments: Vec::new(),
        echo_id: "echo".into(),
        delivery_uncertain: false,
    }
}

fn attachment(path: &str) -> vtcode_desktop_protocol::TurnAttachment {
    vtcode_desktop_protocol::TurnAttachment { path: path.into(), text: String::new() }
}

#[gpui_kit::test]
fn a_crashed_parked_thread_can_be_closed_and_opened_again(cx: &mut TestAppContext) {
    let desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    deliver(&desktop.running.events, exited());
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        view.session_list.open_tabs.retain(|tab| tab != "thread-b");
        view.release_untabbed_threads();
        assert!(!view.is_session_parked("thread-b"));
    });
    assert!(select(&desktop, "thread-b", cx));
    let mut again = take_launched().expect("a crashed service is replaced");
    finish_open(&mut again, "thread-b", cx);
    desktop.view.update(cx, |view, _| assert!(view.session_load.opening.is_none()));
}

#[gpui_kit::test]
fn a_crashed_parked_thread_can_be_deleted(cx: &mut TestAppContext) {
    let desktop = open(cx);
    assert!(select(&desktop, "thread-a", cx));
    let mut other = take_launched().unwrap();
    finish_open(&mut other, "thread-a", cx);
    deliver(&desktop.running.events, exited());
    cx.run_until_parked();
    let _earlier = requests(&mut other);
    desktop.view.update(cx, |view, cx| view.delete_thread("thread-b", cx));
    assert_eq!(requests(&mut other), [method::SESSION_DELETE]);
}

#[gpui_kit::test]
fn a_new_service_does_not_inherit_the_permission_mode(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop.view.update(cx, |view, cx| {
        let mut configuration = runtime_options_config();
        if let Some(options) = &mut configuration.session_options {
            options.permission_mode = vtcode_desktop_protocol::PermissionMode::FullAccess;
        }
        view.configuration = Some(configuration);
        assert!(view.workspace_permission_ready());
        let workspace = view.permission_workspace_key().expect("a workspace");
        let _earlier = view
            .preferences
            .workspace_permissions
            .insert(workspace, vtcode_desktop_protocol::PermissionMode::FullAccess);
        assert!(view.open_blank_thread(cx));
        assert!(view.configuration.is_some(), "the model stays visible");
        assert!(!view.workspace_permission_ready(), "nothing runs before the service confirms the mode");
    });
}

#[gpui_kit::test]
fn an_unsent_draft_blocks_leaving_a_reload(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop.view.update(cx, |view, cx| {
        view.running = false;
        view.submissions.retained_submission = Some(draft());
        view.session_load.session_request = Some(method::SESSION_LOAD);
        assert!(!view.open_picked_thread(Some("thread-a".into()), cx));
        assert!(!view.open_picked_thread(None, cx));
        assert!(view.error.is_some());
        assert_eq!(view.submissions.retained_submission.as_ref().unwrap().prompt, "Do not lose me");
        view.session_load.session_request = None;
        assert!(view.open_picked_thread(Some("thread-a".into()), cx), "a parked thread keeps its draft");
    });
}

#[gpui_kit::test]
fn staged_files_survive_idle_threads_and_blank_ones(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop.view.update(cx, |view, _| {
        view.running = false;
        view.attachment_panel.attachments.push(attachment("/kept"));
    });
    for id in ["idle-1", "idle-2", "idle-3", "idle-4", "idle-5"] {
        assert!(select(&desktop, id, cx));
        finish_open(&mut take_launched().unwrap(), id, cx);
    }
    desktop.view.update(cx, |view, cx| {
        assert!(view.is_session_parked("thread-b"));
        assert_eq!(view.busy_parked_threads(), 0, "a staged file is not work");
        assert!(view.open_blank_thread(cx));
        view.session_load.session_request = None;
        view.attachment_panel.attachments.push(attachment("/moved"));
    });
    assert!(select(&desktop, "thread-b", cx));
    desktop
        .view
        .update(cx, |view, _| assert_eq!(view.attachment_panel.attachments.len(), 2));
}

#[gpui_kit::test]
fn a_rejected_prompt_stops_the_parked_thread_and_comes_back(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop.view.update(cx, |view, _| {
        view.turn_lifecycle.active_turn_id = None;
        view.submissions.pending_submission = Some(draft());
    });
    assert!(select(&desktop, "thread-a", cx));
    finish_open(&mut take_launched().unwrap(), "thread-a", cx);
    deliver(&desktop.running.events, rejected_submit());
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert!(!view.is_session_running("thread-b"));
        assert_eq!(view.busy_parked_threads(), 1, "the prompt is still there");
    });
    assert!(select(&desktop, "thread-b", cx));
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert!(!view.running);
        assert_eq!(view.submissions.retained_submission.as_ref().unwrap().prompt, "Do not lose me");
    });
}

#[gpui_kit::test]
fn a_prompt_of_a_crashed_thread_survives_a_short_visit(cx: &mut TestAppContext) {
    // The crash can come before the thread counts as working.
    for running in [true, false] {
        let desktop = open(cx);
        desktop.view.update(cx, |view, _| {
            view.running = running;
            view.turn_lifecycle.active_turn_id = None;
            view.submissions.pending_submission = Some(draft());
        });
        assert!(select(&desktop, "thread-a", cx));
        finish_open(&mut take_launched().unwrap(), "thread-a", cx);
        deliver(&desktop.running.events, exited());
        cx.run_until_parked();
        // No event of the thread is replayed between these two.
        desktop.view.update(cx, |view, cx| {
            assert!(view.open_picked_thread(Some("thread-b".into()), cx));
            assert!(view.open_picked_thread(Some("thread-a".into()), cx));
            assert!(view.is_session_parked("thread-b"), "running: {running}");
        });
        assert!(select(&desktop, "thread-b", cx));
        cx.run_until_parked();
        desktop.view.update(cx, |view, _| {
            let kept = view.submissions.retained_submission.as_ref().expect("the prompt comes back");
            assert_eq!(kept.prompt, "Do not lose me");
        });
    }
}

#[gpui_kit::test]
fn a_saved_goal_does_not_count_as_work(cx: &mut TestAppContext) {
    use vtcode_exec_events::goal::GoalState;
    for (live, busy) in [(false, 0), (true, 1)] {
        let desktop = open(cx);
        desktop.view.update(cx, |view, _| {
            view.running = false;
            view.set_goal_snapshot(Some(goal_bar::snapshot("Ship it", GoalState::Active)));
            assert!(view.goal_bar.goal_live, "the service reported it");
            view.goal_bar.goal_live = live;
        });
        assert!(select(&desktop, "thread-a", cx));
        finish_open(&mut take_launched().unwrap(), "thread-a", cx);
        desktop
            .view
            .update(cx, |view, _| assert_eq!(view.busy_parked_threads(), busy, "live: {live}"));
    }
}

fn turn_status(fields: serde_json::Value) -> BackendEvent {
    let mut status = json!({ "sessionId": "thread-b", "turnId": "turn-b" });
    status.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
    BackendEvent::TurnStatus(status)
}

#[gpui_kit::test]
fn a_prompt_that_the_runloop_refuses_keeps_its_thread(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop
        .view
        .update(cx, |view, _| view.submissions.accepted_submission = Some(draft()));
    assert!(select(&desktop, "thread-a", cx));
    finish_open(&mut take_launched().unwrap(), "thread-a", cx);
    deliver(
        &desktop.running.events,
        turn_status(json!({ "status": "completed", "settled": true, "restoreDraft": true })),
    );
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert!(!view.is_session_running("thread-b"));
        view.close_idle_threads();
        assert!(view.is_session_parked("thread-b"));
    });
    assert!(select(&desktop, "thread-b", cx));
    cx.run_until_parked();
    desktop.view.update(cx, |view, _| {
        assert_eq!(view.submissions.retained_submission.as_ref().unwrap().prompt, "Do not lose me");
    });
}

#[gpui_kit::test]
fn only_the_running_turn_can_fail_a_parked_thread(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop
        .view
        .update(cx, |view, _| view.turn_lifecycle.active_turn_id = Some("turn-b".into()));
    assert!(select(&desktop, "thread-a", cx));
    finish_open(&mut take_launched().unwrap(), "thread-a", cx);
    for (turn, running) in [("earlier", true), ("turn-b", false)] {
        let failed = json!({ "turnId": turn, "status": "failed", "restarted": true });
        deliver(&desktop.running.events, turn_status(failed));
        cx.run_until_parked();
        desktop
            .view
            .update(cx, |view, _| assert_eq!(view.is_session_running("thread-b"), running, "{turn}"));
    }
}

#[gpui_kit::test]
fn leaving_before_the_replay_ends_keeps_what_it_says(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop.view.update(cx, |view, cx| {
        view.turn_lifecycle.active_turn_id = Some("turn-b".into());
        view.lanes.replay.push_back(super::super::thread_lanes::ReceivedEvent {
            at: std::time::Instant::now(),
            event: turn_status(json!({ "status": "failed", "restarted": true })),
        });
        assert!(view.open_picked_thread(Some("thread-a".into()), cx));
        assert!(!view.is_session_running("thread-b"));
    });
}

#[gpui_kit::test]
fn files_of_a_blank_thread_respect_the_limit_where_they_go(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop.view.update(cx, |view, cx| {
        for name in ["/1", "/2", "/3", "/4"] {
            view.attachment_panel.attachments.push(attachment(name));
        }
        assert!(view.open_blank_thread(cx));
        view.session_load.session_request = None;
        for name in ["/4", "/5", "/6"] {
            view.attachment_panel.attachments.push(attachment(name));
        }
        assert!(view.open_picked_thread(Some("thread-b".into()), cx));
        let paths: Vec<_> = view
            .attachment_panel
            .attachments
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["/1", "/2", "/3", "/4", "/5"]);
        assert!(view.error.is_some(), "the user hears about the file that did not fit");
    });
}

#[gpui_kit::test]
fn a_closed_service_does_not_block_the_next_request(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop.view.update(cx, |view, cx| {
        view.composer_panel.resources_loading = true;
        assert!(view.open_blank_thread(cx));
        view.session_load.session_request = None;
    });
    let blank = take_launched().unwrap();
    assert!(select(&desktop, "thread-b", cx));
    desktop
        .view
        .update(cx, |view, _| assert!(view.composer_panel.resources_loading));
    deliver(&blank.events, BackendEvent::Exited { status: Some(0), authentication_required: false });
    cx.run_until_parked();
    desktop
        .view
        .update(cx, |view, _| assert!(!view.composer_panel.resources_loading));
}

#[gpui_kit::test]
fn a_rejected_follow_up_comes_back_as_a_draft(cx: &mut TestAppContext) {
    let desktop = open(cx);
    desktop.view.update(cx, |view, cx| {
        view.submissions.pending_submission = None;
        view.prompt_queue
            .queued_submissions
            .push(super::super::queue::QueuedSubmission::from_draft(draft(), false));
        view.handle_backend_event(rejected_submit(), cx);
        assert!(view.prompt_queue.queued_submissions.is_empty());
        assert!(view.running, "the turn it waited for goes on");
        assert_eq!(view.submissions.retained_submission.as_ref().unwrap().prompt, "Do not lose me");
    });
}
