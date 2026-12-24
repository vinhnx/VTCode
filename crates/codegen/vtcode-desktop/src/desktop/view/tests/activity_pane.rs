//! Activity tab: what the service and transcript contribute, whose session it
//! belongs to, and how a task opens, times itself, and hands over its output.

use super::super::SidePaneTab;
use super::*;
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

#[gpui_kit::test]
fn stop_sends_the_foreground_cancel_only_when_it_can_reach_something(cx: &mut TestAppContext) {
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

        view.update(cx, |view, _| view.transcript.upsert(command("build", "in progress")));
        window.render_frame(cx);
        window.click("activity-stop-commands", cx);
    })
    .unwrap();
    let BackendCommand::Request { method, params } = requests.try_recv().unwrap() else {
        panic!("expected a session request");
    };
    assert_eq!(method, vtcode_desktop_protocol::method::EXEC_FORCE_CANCEL);
    assert_eq!(params["sessionId"], "session");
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
