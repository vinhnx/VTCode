//! Activity tab: what the service and transcript contribute, whose session it
//! belongs to, and how a task opens, times itself, and hands over its output.

use super::super::SidePaneTab;
use super::*;
use crate::desktop::task_requests::TaskRequest;
use vtcode_desktop_protocol::{SubagentKind, SubagentRunState, SubagentSummary, SubagentsChanged};

fn command(id: &str, status: &str) -> TranscriptItem {
    let mut item = TranscriptItem::new(id.into(), "tool".into(), format!("Ran {id}").into(), status.into());
    item.command = Some(format!("run {id}").into());
    item
}

fn agent(id: &str, state: SubagentRunState) -> SubagentSummary {
    SubagentSummary {
        id: id.into(),
        session_id: None,
        display_label: format!("Agent {id}"),
        agent_name: "explorer".into(),
        color: None,
        kind: SubagentKind::Delegated,
        state,
        exit_code: None,
        summary: None,
        preview: "found it".into(),
        updated_at_ms: 1,
        started_at_ms: None,
    }
}

fn publish(
    view: &mut DesktopView,
    session: &str,
    entries: Vec<SubagentSummary>,
    cx: &mut gpui_kit::Context<DesktopView>,
) {
    view.handle_backend_event(
        BackendEvent::Subagents(SubagentsChanged {
            session_id: session.into(),
            entries,
            truncated: false,
        }),
        cx,
    );
}

fn open_activity(cx: &mut TestAppContext, width: f32) -> (AnyWindowHandle, Entity<DesktopView>) {
    let (window, view) = open_desktop_sized(cx, width, 900.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("session".into());
            view.pane_layout.sidebar_open = false;
            view.open_side_pane_tab(SidePaneTab::Activity, window, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    (window, view)
}

#[gpui_kit::test]
fn activity_starts_empty_and_lists_agents_for_the_selected_session_only(cx: &mut TestAppContext) {
    let (window, view) = open_activity(cx, 1280.);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("activity-scroll").is_none(), "nothing has run yet");
        view.update(cx, |view, cx| publish(view, "other", vec![agent("a", SubagentRunState::Running)], cx));
        window.render_frame(cx);
        assert!(window.try_find("activity-task-service-a").is_none(), "another session's agent stays out");

        view.update(cx, |view, cx| publish(view, "session", vec![agent("a", SubagentRunState::Running)], cx));
        window.render_frame(cx);
        assert!(window.find("activity-task-service-a").visible());

        view.update(cx, |view, _| view.reset_session_state());
        window.render_frame(cx);
        assert!(window.try_find("activity-task-service-a").is_none(), "a session switch clears its agents");
    })
    .unwrap();
}

#[gpui_kit::test]
fn losing_the_service_clears_its_agents(cx: &mut TestAppContext) {
    let (_, view) = open_activity(cx, 1280.);
    view.update(cx, |view, cx| {
        publish(view, "session", vec![agent("a", SubagentRunState::Running)], cx);
        assert_eq!(view.activity_tasks().running.len(), 1);
        view.handle_backend_event(BackendEvent::Exited { status: Some(1), authentication_required: false }, cx);
        assert!(view.activity_tasks().running.is_empty());
    });
}

#[gpui_kit::test]
fn a_task_expands_in_place_and_moves_to_finished(cx: &mut TestAppContext) {
    let (window, view) = open_activity(cx, 1280.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut running = command("build", "in progress");
            running.output = Some("compiling".into());
            view.transcript.upsert(running);
        });
        window.render_frame(cx);
        assert!(window.find("activity-running").visible());
        assert!(window.try_find("activity-finished-toggle").is_none());
        window.click("activity-task-command-build", cx);
        window.render_frame(cx);
        assert!(window.find("activity-details-command-build").visible());

        view.update(cx, |view, _| view.transcript.upsert(command("build", "failed (exit 101)")));
        window.render_frame(cx);
        assert!(window.try_find("activity-running").is_none());
        assert!(window.find("activity-details-command-build").visible(), "expansion survives the move");
        assert_eq!(
            window.find("activity-task-command-build").label().unwrap(),
            "run build, Failed (101), 0s",
            "the outcome is in words, not color alone"
        );

        window.click("activity-finished-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find("activity-task-command-build").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn durations_cover_only_work_this_window_saw_start(cx: &mut TestAppContext) {
    let (window, view) = open_activity(cx, 1280.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.push_restored_activity(command("restored", "completed"));
            view.transcript.upsert(command("live", "in progress"));
            view.transcript.push(command("late", "completed"));
            // Already running when the session was opened.
            publish(view, "session", vec![agent("before", SubagentRunState::Running)], cx);
            publish(
                view,
                "session",
                vec![
                    agent("before", SubagentRunState::Running),
                    agent("after", SubagentRunState::Running),
                ],
                cx,
            );
        });
        window.render_frame(cx);
        for (task, timed) in [
            ("command-restored", false),
            ("command-late", false),
            ("service-before", false),
            ("command-live", true),
            ("service-after", true),
        ] {
            assert!(window.find(format!("activity-task-{task}")).visible(), "{task}");
            assert_eq!(window.try_find(format!("activity-elapsed-{task}")).is_some(), timed, "{task}");
        }
    })
    .unwrap();
}

/// A command moved to the background, or one already running when the session
/// opens, has run for longer than this window has known it.
#[gpui_kit::test]
fn a_duration_counts_from_the_start_the_service_reports(cx: &mut TestAppContext) {
    let (_window, view) = open_activity(cx, 1280.);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
    let started = |seconds_ago: i64| Some(i64::try_from(now.as_millis()).unwrap() - seconds_ago * 1_000);
    view.update(cx, |view, cx| {
        let entry = |id: &str, started_at_ms| SubagentSummary {
            started_at_ms,
            ..agent(id, SubagentRunState::Running)
        };
        publish(view, "session", vec![entry("earlier", started(90)), entry("ahead", started(-90))], cx);
        let seconds = |id: &str| view.activity.entry_elapsed(id).unwrap().as_secs();
        assert!((90..100).contains(&seconds("earlier")));
        assert!(seconds("ahead") < 10, "a start in the future counts from now");
    });
}

#[gpui_kit::test]
fn the_duration_timer_runs_only_while_running_work_is_on_screen(cx: &mut TestAppContext) {
    let (window, view) = open_activity(cx, 1280.);
    let render = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    };
    let tick = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(1_100));
        cx.run_until_parked();
    };
    assert!(view.read_with(cx, |view, _| view.activity.tick.is_none()), "idle tab has no timer");
    view.update(cx, |view, _| view.transcript.upsert(command("live", "in progress")));
    render(cx);
    tick(cx);
    assert!(view.read_with(cx, |view, _| view.activity.tick.is_some()));

    view.update(cx, |view, _| view.side_pane.hide());
    tick(cx);
    assert!(view.read_with(cx, |view, _| view.activity.tick.is_none()), "hidden tab stops it");

    view.update(cx, |view, _| view.side_pane.reveal());
    render(cx);
    assert!(view.read_with(cx, |view, _| view.activity.tick.is_some()));
    view.update(cx, |view, _| view.transcript.upsert(command("live", "completed")));
    tick(cx);
    assert!(view.read_with(cx, |view, _| view.activity.tick.is_none()), "finished work stops it");
}

/// The wire reports a proposed command as in progress. Until the user allows
/// it nothing runs, so it neither counts time nor offers a stop.
#[gpui_kit::test]
fn a_command_waiting_for_approval_is_not_running_yet(cx: &mut TestAppContext) {
    use vtcode_exec_events::{PermissionDecision, PermissionRequestedEvent, PermissionResolvedEvent, ThreadEvent};
    let (window, view) = open_activity(cx, 1280.);
    let (commands, _requests) = tokio::sync::mpsc::channel(4);
    let send = |view: &mut DesktopView, event: ThreadEvent| {
        view.handle_thread_event(vtcode_desktop_protocol::ThreadEventNotification {
            session_id: "session".into(),
            turn_id: Some("turn-1".into()),
            event: vtcode_exec_events::VersionedThreadEvent::new(event),
        });
    };
    let propose = |view: &mut DesktopView| {
        let item = serde_json::from_value(serde_json::json!({
            "id": "one", "type": "tool_invocation", "tool_name": "exec_command",
            "arguments": {"cmd": "make count"}, "tool_call_id": "call-one", "status": "in_progress",
        }))
        .unwrap();
        send(view, ThreadEvent::ItemStarted(vtcode_exec_events::ItemStartedEvent { item }));
    };
    view.update(cx, |view, _| {
        view.backend = Some(BackendHandle { commands });
        propose(view);
        send(
            view,
            ThreadEvent::PermissionRequested(PermissionRequestedEvent {
                tool_name: "exec_command".into(),
                tool_call_id: Some("call-one".into()),
            }),
        );
        // A later projection of the same proposal keeps it waiting.
        propose(view);
    });
    let shown = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let timed = window.try_find("activity-elapsed-command-one").is_some();
            (view.read(cx).activity_tasks().has_foreground_command(), timed)
        })
        .unwrap()
    };
    assert_eq!(shown(cx), (false, false));

    view.update(cx, |view, _| {
        send(
            view,
            ThreadEvent::PermissionResolved(PermissionResolvedEvent {
                tool_name: "exec_command".into(),
                tool_call_id: Some("call-one".into()),
                decision: PermissionDecision::Allow,
                wait_ms: 90_000,
            }),
        );
    });
    assert_eq!(shown(cx), (true, true));
}

#[gpui_kit::test]
fn stop_commands_ends_each_foreground_command_and_spares_the_turn(cx: &mut TestAppContext) {
    let (window, view) = open_activity(cx, 1280.);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            publish(view, "session", vec![agent("a", SubagentRunState::Running)], cx);
        });
        window.render_frame(cx);
        window.click("activity-stop-commands", cx);
        assert!(requests.try_recv().is_err(), "an agent is out of reach of the foreground stop");

        view.update(cx, |view, _| {
            view.transcript.upsert(command("build", "in progress"));
            view.transcript.upsert(command("test", "in progress"));
            view.transcript.upsert(command("old", "completed"));
        });
        window.render_frame(cx);
        window.click("activity-stop-commands", cx);
        window.render_frame(cx);
        assert_eq!(window.find("activity-stop-commands").disabled(), Some(true), "all of them are stopping");
    })
    .unwrap();
    let mut stopped = Vec::new();
    while let Ok(BackendCommand::Request { method, params }) = requests.try_recv() {
        // A force-cancel here would end the turn and the background work.
        assert_eq!(method, vtcode_desktop_protocol::method::TASK_STOP);
        assert_eq!(params["kind"], "exec_session");
        stopped.push(params["taskId"].as_str().unwrap().to_owned());
    }
    stopped.sort();
    assert_eq!(stopped, ["build", "test"]);
}

#[gpui_kit::test]
fn full_output_opens_beside_the_conversation_and_back_returns_to_the_list(cx: &mut TestAppContext) {
    let (window, view) = open_activity(cx, 1280.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut done = command("build", "completed");
            done.output = Some("all good".into());
            view.transcript.upsert(done);
        });
        window.render_frame(cx);
        window.click("activity-task-command-build", cx);
        window.render_frame(cx);
        window.click("activity-open-output-command-build", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("output-viewer-body").label().unwrap().contains("all good"));
        assert!(window.find("conversation-column").visible());
        window.click("close-output-viewer", cx);
        window.render_frame(cx);
        assert!(window.try_find("output-viewer-body").is_none());
        assert!(window.find("activity-task-command-build").visible());
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Activity));
    })
    .unwrap();
}

#[gpui_kit::test]
fn output_opened_over_a_narrow_conversation_gives_it_back(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 760., 900.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let mut done = command("build", "completed");
            done.output = Some("all good".into());
            view.transcript.upsert(done);
            view.open_output_viewer_for("build".into(), window, cx);
        });
        window.render_frame(cx);
        assert!(window.find("output-viewer").visible());
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("side-pane").is_none(), "the conversation is back");
    })
    .unwrap();
}

/// `/bin/sh` never announces its prompt, so the command is still waiting here.
#[gpui_kit::test]
fn a_task_command_goes_to_the_terminal_without_running(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (window, view) = open_activity(cx, 1280.);
    let dir = tempfile::tempdir().unwrap();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.workspace = Some(dir.path().to_path_buf());
            view.transcript.upsert(command("build", "completed"));
        });
        window.render_frame(cx);
        window.click("activity-task-command-build", cx);
        window.render_frame(cx);
        window.click("activity-type-command-command-build", cx);
        let view = view.read(cx);
        assert!(view.side_pane_shows(&SidePaneTab::Terminal));
        let pending = view.terminal_pane.pending.as_ref().expect("waiting for the prompt");
        assert_eq!((pending.text.as_str(), pending.run), ("run build", false));
    })
    .unwrap();
}

#[gpui_kit::test]
fn stopping_one_task_names_it_and_a_failure_gives_the_button_back(cx: &mut TestAppContext) {
    let (window, view) = open_activity(cx, 1280.);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    let label = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let stop = window.find("activity-stop-service-a");
            (stop.label().unwrap().to_string(), stop.disabled() == Some(true))
        })
        .unwrap()
    };
    view.update(cx, |view, cx| {
        view.backend = Some(BackendHandle { commands });
        let running = |id| agent(id, SubagentRunState::Running);
        publish(view, "session", vec![running("a"), running("b"), agent("c", SubagentRunState::Completed)], cx);
    });
    assert_eq!(label(cx), ("Stop Agent a".into(), false));
    view.update(cx, |view, cx| {
        let mut stop = |session: &str, id: &str| {
            view.stop_task_after_confirm(session.into(), id.into(), SubagentKind::Delegated, cx);
        };
        stop("other", "a");
        stop("session", "c");
        stop("session", "unknown");
        stop("session", "a");
        stop("session", "a");
    });
    let BackendCommand::Request { method, params } = requests.try_recv().unwrap() else {
        panic!("expected a stop request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TASK_STOP);
    assert_eq!(params, json!({ "sessionId": "session", "taskId": "a", "kind": "delegated" }));
    assert!(requests.try_recv().is_err(), "a finished, foreign, unknown or already stopping task sends nothing");
    assert_eq!(label(cx), ("Stopping… Agent a".into(), true));

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let request = TaskRequest::Stop { session_id: "session".into(), task_id: "a".into() };
            assert!(view.handle_task_response(request, None, Some("busy".into()), window, cx));
        });
        window.render_frame(cx);
        assert!(window.find("activity-notice").visible());
    })
    .unwrap();
    assert_eq!(label(cx), ("Stop Agent a".into(), false));
}

#[gpui_kit::test]
fn each_running_command_stops_alone_by_the_row_that_started_it(cx: &mut TestAppContext) {
    let (window, view) = open_activity(cx, 1280.);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _| {
        view.backend = Some(BackendHandle { commands });
        view.transcript.upsert(command("build", "in progress"));
        view.transcript.upsert(command("test", "in progress"));
        view.transcript.upsert(command("old", "completed"));
    });
    let stops = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            ["build", "test", "old"].map(|row| {
                let id = format!("activity-stop-command-{row}");
                window
                    .try_find(gpui_kit::SharedString::from(id))
                    .map(|stop| stop.disabled() == Some(true))
            })
        })
        .unwrap()
    };
    assert_eq!(stops(cx), [Some(false), Some(false), None]);
    view.update(cx, |view, cx| {
        for row in ["old", "build", "build"] {
            view.stop_task_after_confirm("session".into(), row.into(), SubagentKind::ExecSession, cx);
        }
    });
    let BackendCommand::Request { method, params } = requests.try_recv().unwrap() else {
        panic!("expected a stop request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::TASK_STOP);
    assert_eq!(params, json!({ "sessionId": "session", "taskId": "build", "kind": "exec_session" }));
    assert!(requests.try_recv().is_err(), "a finished or already stopping command sends nothing");
    // News about other work must not give the button back.
    view.update(cx, |view, cx| publish(view, "session", vec![agent("a", SubagentRunState::Running)], cx));
    assert_eq!(stops(cx), [Some(true), Some(false), None]);
}

#[gpui_kit::test]
fn cleared_work_stays_off_the_list_until_it_runs_again(cx: &mut TestAppContext) {
    let (window, view) = open_activity(cx, 1280.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.transcript.upsert(command("build", "failed (exit 101)"));
            view.transcript.upsert(command("live", "in progress"));
            publish(view, "session", vec![agent("a", SubagentRunState::Completed)], cx);
        });
        window.render_frame(cx);
        assert_eq!(window.find("activity-finished-toggle").label(), Some("Finished, 2, 1 failed"));
        window.click("activity-clear-finished", cx);
        window.render_frame(cx);
        assert!(window.try_find("activity-finished-toggle").is_none());
        assert!(window.find("activity-task-command-live").visible());
        assert!(view.read(cx).transcript.position_by_id("build").is_some(), "the conversation keeps it");

        view.update(cx, |view, cx| publish(view, "session", vec![agent("a", SubagentRunState::Running)], cx));
        view.update(cx, |view, cx| publish(view, "session", vec![agent("a", SubagentRunState::Completed)], cx));
        window.render_frame(cx);
        assert_eq!(window.find("activity-finished-toggle").label(), Some("Finished, 1"), "its new run ended");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_background_pill_counts_and_opens_the_work_beside_the_conversation(cx: &mut TestAppContext) {
    let (window, view) = open_activity(cx, 1280.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.transcript.upsert(command("build", "in progress"));
            view.open_side_pane_tab(SidePaneTab::Files, window, cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("transcript-background-tasks").is_none(), "a foreground command is not beside it");
        view.update(cx, |view, cx| publish(view, "session", vec![agent("a", SubagentRunState::Running)], cx));
        window.render_frame(cx);
        let pill = window.find("transcript-background-tasks");
        assert_eq!((pill.label(), pill.checked()), (Some("1 background task running"), Some(false)));
        window.click("transcript-background-tasks", cx);
        window.render_frame(cx);
        assert_eq!(window.find("transcript-background-tasks").checked(), Some(true));
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Activity));
    })
    .unwrap();
}
