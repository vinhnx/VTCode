use super::super::PaletteKind;
use super::super::shortcuts::{COMMANDS, CommandId};
use super::*;
use crate::desktop::task_requests::TaskRequest;
use crate::desktop::view::SidePaneTab;
use vtcode_desktop_protocol::SessionSummary;

fn summary(session_id: &str, title: &str) -> SessionSummary {
    SessionSummary {
        session_id: session_id.into(),
        title: Some(title.into()),
        workspace: std::env::temp_dir().display().to_string(),
        completed: false,
        resumable: true,
        size_bytes: 0,
        updated_at: None,
        needs_attention: None,
    }
}

fn open_running_desktop(
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<DesktopView>, tokio::sync::mpsc::Receiver<BackendCommand>) {
    let (window, view) = open_desktop(cx);
    let (commands, requests) = tokio::sync::mpsc::channel(8);
    view.update(cx, |view, _| {
        view.backend = Some(BackendHandle { commands });
        view.workspace = Some(std::env::temp_dir());
        view.session_list.sessions = vec![summary("thread-a", "First thread")];
        view.selected_session_id = Some("thread-a".into());
        view.session_list.open_tabs = vec!["thread-a".into()];
        view.running = true;
        view.turn_lifecycle.active_turn_id = Some("turn-1".into());
    });
    (window, view, requests)
}

fn take_request(requests: &mut tokio::sync::mpsc::Receiver<BackendCommand>) -> (String, serde_json::Value) {
    let BackendCommand::Request { method, params } = requests.try_recv().expect("a backend request was sent") else {
        panic!("expected a session request");
    };
    (method, params)
}

/// A shell command the turn waits for, which is what can go to the background.
fn run_foreground_command(view: &Entity<DesktopView>, cx: &mut TestAppContext) {
    view.update(cx, |view, _| {
        let mut row = TranscriptItem::new("build".into(), "tool".into(), "Ran build".into(), "in progress".into());
        row.command = Some("sleep 120".into());
        view.transcript.upsert(row);
    });
}

fn answer_background(
    window: AnyWindowHandle,
    view: &Entity<DesktopView>,
    session: &str,
    outcome: &str,
    cx: &mut TestAppContext,
) {
    cx.update_window(window, |_, window, cx| {
        let _changed = view.update(cx, |view, cx| {
            view.handle_task_response(
                TaskRequest::Background { session_id: session.into() },
                Some(serde_json::json!({ "sessionId": session, "outcome": outcome })),
                None,
                window,
                cx,
            )
        });
        window.render_frame(cx);
    })
    .unwrap();
}

#[test]
fn background_shortcut_registers_with_default_binding() {
    let command = COMMANDS
        .iter()
        .find(|command| command.id == CommandId::BackgroundOperation)
        .expect("background command is registered");
    assert_eq!(command.default_binding, "cmd-shift-d");
}

#[gpui_kit::test]
fn background_button_sends_session_exec_background(cx: &mut TestAppContext) {
    let (window, view, mut requests) = open_running_desktop(cx);
    run_foreground_command(&view, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("background-exec", cx);
        window.render_frame(cx);
        assert_eq!(window.find("background-exec").disabled(), Some(true), "one request at a time");
    })
    .unwrap();
    let (method, params) = take_request(&mut requests);
    assert_eq!(method, vtcode_desktop_protocol::method::EXEC_BACKGROUND);
    assert_eq!(params["sessionId"], "thread-a");
    cx.update(|cx| assert_eq!(view.read(cx).error, None));
}

/// The kill stays hidden while the turn runs normally, appears once a stop
/// is outstanding and the turn still runs (the stuck-process moment), and
/// retires with the run.
#[gpui_kit::test]
fn force_cancel_hides_until_stop_is_outstanding(cx: &mut TestAppContext) {
    let (window, view, _) = open_running_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("cancel-turn").is_some(), "stop owns the cluster while running");
        assert!(window.try_find("force-cancel-exec").is_none(), "kill hides until a stop is outstanding");
        view.update(cx, |view, cx| view.cancel_turn(cx));
        window.render_frame(cx);
        assert!(window.try_find("force-cancel-exec").is_some(), "an outstanding stop reveals the kill");
        view.update(cx, |view, _| view.running = false);
        window.render_frame(cx);
        assert!(window.try_find("force-cancel-exec").is_none(), "idle retires the kill");
    })
    .unwrap();
}

/// The focus guide's "focused element stops rendering" recipe applied to a
/// region with its own key context: when the focused stop button is replaced
/// by Send as the turn ends, focus must restore to the COMPOSER context
/// region (not the root DESKTOP node), so composer bindings keep working.
#[gpui_kit::test]
fn ending_a_focused_stop_button_restores_the_composer_context(cx: &mut TestAppContext) {
    let (window, view, _) = open_running_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        focus_element_by_tab(window, "cancel-turn", cx);
        window.render_frame(cx);
        assert_eq!(window.find("cancel-turn").focused(), Some(true));

        view.update(cx, |view, _| view.running = false);
        window.render_frame(cx);

        assert!(window.try_find("cancel-turn").is_none(), "the focused stop button unmounted");
        assert_eq!(
            window.find("composer-focus-region").focused(),
            Some(true),
            "focus must restore to the COMPOSER key-context region"
        );
        assert!(
            !view.read(cx).focus_handle.is_focused(window),
            "the root DESKTOP node is not a composer binding path"
        );

        // The point of the restore is that COMPOSER-scoped bindings work again.
        window.press("ctrl-m", cx);
        window.render_frame(cx);
        assert!(
            matches!(view.read(cx).palette_panel.palette_kind, PaletteKind::Models),
            "a COMPOSER-scoped binding must work after lost-focus restore"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn force_cancel_button_sends_session_exec_force_cancel(cx: &mut TestAppContext) {
    let (window, view, mut requests) = open_running_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("cancel-turn", cx);
        window.render_frame(cx);
        window.click("force-cancel-exec", cx);
    })
    .unwrap();
    // Stop sends the cancel pair first: the turn cancel plus its exec kill.
    let (method, _) = take_request(&mut requests);
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_CANCEL);
    let (exec_method, _) = take_request(&mut requests);
    assert_eq!(exec_method, vtcode_desktop_protocol::method::EXEC_FORCE_CANCEL);
    // The revealed kill then sends on its own, without another turn cancel.
    let (method, params) = take_request(&mut requests);
    assert_eq!(method, vtcode_desktop_protocol::method::EXEC_FORCE_CANCEL);
    assert_eq!(params["sessionId"], "thread-a");
    cx.update(|cx| assert_eq!(view.read(cx).error, None));
}

/// The background action leaves the composer's run cluster: it lives in the
/// thread header instead, beside the marker naming the running state.
#[gpui_kit::test]
fn background_exec_lives_in_thread_header(cx: &mut TestAppContext) {
    let (window, view, mut requests) = open_running_desktop(cx);
    run_foreground_command(&view, cx);
    let (row, composer) = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            (
                window.try_find("background-exec").map(|handle| handle.bounds()),
                window.try_find("thread-header").map(|handle| handle.bounds()),
            )
        })
        .unwrap();
    let row = row.expect("background button renders in the thread header");
    let composer = composer.expect("thread header renders");
    let composer_top = composer.origin.y + composer.size.height;
    assert!(
        row.origin.y < composer_top,
        "background button sits in the header ({row:?}), not the composer run cluster (top {composer_top:?})"
    );
    cx.update_window(window, |_, window, cx| {
        window.click("background-exec", cx);
    })
    .unwrap();
    let (method, params) = take_request(&mut requests);
    assert_eq!(method, vtcode_desktop_protocol::method::EXEC_BACKGROUND);
    assert_eq!(params["sessionId"], "thread-a");
}

#[gpui_kit::test]
fn exec_buttons_hide_while_idle(cx: &mut TestAppContext) {
    let (window, view, _) = open_running_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| view.running = false);
        window.render_frame(cx);
        assert!(window.try_find("force-cancel-exec").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn force_cancel_response_updates_status(cx: &mut TestAppContext) {
    let (_, view, _) = open_running_desktop(cx);
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::Response {
                method: vtcode_desktop_protocol::method::EXEC_FORCE_CANCEL.into(),
                result: Some(serde_json::json!({ "accepted": true })),
                error: None,
            },
            cx,
        );
        assert_eq!(view.status, "Force-cancel requested");
    });
}

/// Without a command to move, every "Run in background" control would lead
/// nowhere, so none is drawn.
#[gpui_kit::test]
fn run_in_background_is_offered_only_while_a_command_runs(cx: &mut TestAppContext) {
    let (window, view, mut requests) = open_running_desktop(cx);
    let offered = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            ["background-exec", "activity-group-background-build"].map(|id| window.try_find(id).is_some())
        })
        .unwrap()
    };
    assert_eq!(offered(cx), [false, false]);
    run_foreground_command(&view, cx);
    assert_eq!(offered(cx), [true, true]);
    // The row says "in progress" from the moment the command is proposed, but
    // nothing runs until the user approves it.
    view.update(cx, |view, _| {
        view.interaction_panel.interaction = Some(interaction_choices::question_interaction(false));
    });
    assert_eq!(offered(cx), [false, false]);
    view.update(cx, |view, _| view.clear_pending_interaction());
    assert_eq!(offered(cx), [true, true]);
    cx.update_window(window, |_, window, cx| window.click("activity-group-background-build", cx))
        .unwrap();
    assert_eq!(take_request(&mut requests).0, vtcode_desktop_protocol::method::EXEC_BACKGROUND);
    view.update(cx, |view, _| view.running = false);
    assert_eq!(offered(cx), [false, false]);
}

#[gpui_kit::test]
fn a_backgrounded_command_shows_activity_and_leaves_focus_alone(cx: &mut TestAppContext) {
    let (window, view, _requests) = open_running_desktop(cx);
    run_foreground_command(&view, cx);
    view.update(cx, |view, cx| view.background_foreground_session(cx));
    answer_background(window, &view, "thread-b", "requested", cx);
    view.update(cx, |view, _| {
        assert!(view.activity.background_pending, "another thread's answer settles nothing");
        assert!(!view.side_pane_shows(&SidePaneTab::Activity));
    });
    answer_background(window, &view, "thread-a", "requested", cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            assert!(!view.activity.background_pending);
            assert!(view.side_pane_shows(&SidePaneTab::Activity));
            assert!(!view.side_pane_contains_focus(window, cx));
            assert_eq!(view.status, "Background requested");
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_command_that_stayed_in_front_opens_nothing(cx: &mut TestAppContext) {
    let (window, view, _requests) = open_running_desktop(cx);
    for outcome in ["atCapacity", "noForeground"] {
        view.update(cx, |view, cx| view.background_foreground_session(cx));
        answer_background(window, &view, "thread-a", outcome, cx);
        view.update(cx, |view, _| {
            assert!(!view.activity.background_pending, "{outcome}");
            assert!(!view.side_pane_shows(&SidePaneTab::Activity), "{outcome}");
            assert_eq!(view.error, None, "{outcome} is an answer this app knows");
        });
    }
}

#[gpui_kit::test]
fn a_backgrounded_command_never_covers_a_narrow_conversation(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 760., 900.);
    view.update(cx, |view, _| view.selected_session_id = Some("thread-a".into()));
    answer_background(window, &view, "thread-a", "requested", cx);
    cx.update_window(window, |_, window, _| assert!(window.try_find("side-pane").is_none()))
        .unwrap();
}

#[gpui_kit::test]
fn run_cluster_matches_idle_send_size_and_swaps_exclusively(cx: &mut TestAppContext) {
    let (window, view, _) = open_running_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("send-prompt").is_none(), "send hides while a turn runs");
        assert!(window.try_find("force-cancel-exec").is_none(), "kill hides until a stop is outstanding");
        let stop = window.find("cancel-turn").bounds();
        view.update(cx, |view, cx| view.cancel_turn(cx));
        window.render_frame(cx);
        let bounds = window.find("force-cancel-exec").bounds();
        // 1px tolerates subpixel rounding; a size-class drift (medium vs
        // large) differs by an order of magnitude more, so it still fails.
        assert!(
            (bounds.size.width - stop.size.width).abs() <= px(1.)
                && (bounds.size.height - stop.size.height).abs() <= px(1.),
            "force-cancel-exec matches cancel-turn size: {bounds:?} vs {stop:?}"
        );
        // Wrapping stays the designed narrow-viewport behavior, but the
        // common case holds one row: a future size bump that wraps the
        // pair at the default viewport must fail loudly here.
        assert!(
            (bounds.origin.y - stop.origin.y).abs() <= px(1.),
            "force-cancel-exec stays on the cluster row: {bounds:?} vs {stop:?}"
        );
        view.update(cx, |view, _| view.running = false);
        window.render_frame(cx);
        for id in ["force-cancel-exec", "cancel-turn"] {
            assert!(window.try_find(id).is_none(), "{id} hides while idle");
        }
        let send = window.find("send-prompt").bounds();
        assert!(
            (send.size.width - stop.size.width).abs() <= px(1.)
                && (send.size.height - stop.size.height).abs() <= px(1.),
            "idle send matches running pair size: {send:?} vs {stop:?}"
        );
    })
    .unwrap();
}

/// The send control follows draft state: an empty draft renders a disabled
/// send, a submittable draft enables it, and submitting (which clears the
/// draft and ends the turn here) disables it again.
#[gpui_kit::test]
fn run_control_tracks_send_actionable_state(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(2);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session-run-control".to_string());
        });
        window.render_frame(cx);
        assert_eq!(window.find("send-prompt").disabled(), Some(true));

        view.update(cx, |view, cx| {
            view.composer_panel
                .composer
                .update(cx, |state, cx| state.set_value("Send this draft", window, cx));
        });
        window.render_frame(cx);
        assert_ne!(window.find("send-prompt").disabled(), Some(true));
        window.click("send-prompt", cx);
        assert!(view.read(cx).running, "clicking the send control submits");

        view.update(cx, |view, _| view.running = false);
        window.render_frame(cx);
        assert_eq!(view.read(cx).composer_panel.composer.read(cx).value(), "");
        assert_eq!(window.find("send-prompt").disabled(), Some(true));
    })
    .unwrap();
}

/// While a turn runs, the cancel control replaces the send control; ending
/// the turn swaps the pair back.
#[gpui_kit::test]
fn run_control_swaps_to_cancel_while_running(cx: &mut TestAppContext) {
    let (window, view, mut requests) = open_running_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("send-prompt").is_none());
        window.click("cancel-turn", cx);
    })
    .unwrap();
    let (method, _) = take_request(&mut requests);
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_CANCEL);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| view.running = false);
        window.render_frame(cx);
        assert!(window.try_find("cancel-turn").is_none(), "idle unmounts the cancel control");
        assert!(window.try_find("send-prompt").is_some());
    })
    .unwrap();
}

/// Under reduced motion the run control stays fully operable: the button must
/// remain present, sized, and clickable with motion disabled.
#[gpui_kit::test]
fn run_control_stays_operable_under_reduced_motion(cx: &mut TestAppContext) {
    let (window, _, mut requests) = open_running_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let stop = window.find("cancel-turn").bounds();
        assert!(stop.size.width > px(0.) && stop.size.height > px(0.));
        window.click("cancel-turn", cx);
    })
    .unwrap();
    let (method, _) = take_request(&mut requests);
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_CANCEL);
}

/// Stop delivers the cancel pair: the turn cancel plus the foreground-exec
/// kill, so a stuck process cannot hold the turn past the stop. A repeat
/// press while the cancel is outstanding escalates to a forced cancel.
#[gpui_kit::test]
fn stop_sends_cancel_pair_and_escalates_on_repeat(cx: &mut TestAppContext) {
    let (window, view, mut requests) = open_running_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("cancel-turn", cx);
    })
    .unwrap();
    let (method, params) = take_request(&mut requests);
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_CANCEL);
    assert_eq!(params["force"].as_bool(), Some(false), "a first press stays cooperative");
    let (exec_method, exec_params) = take_request(&mut requests);
    assert_eq!(exec_method, vtcode_desktop_protocol::method::EXEC_FORCE_CANCEL);
    assert_eq!(exec_params["sessionId"], "thread-a");

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.cancel_turn(cx));
        window.render_frame(cx);
    })
    .unwrap();
    let (method, params) = take_request(&mut requests);
    assert_eq!(method, vtcode_desktop_protocol::method::TURN_CANCEL);
    assert_eq!(params["force"].as_bool(), Some(true), "a repeat press escalates");
    let (exec_method, _) = take_request(&mut requests);
    assert_eq!(exec_method, vtcode_desktop_protocol::method::EXEC_FORCE_CANCEL);
    assert!(requests.try_recv().is_err(), "two presses send two pairs");
}

/// The row action stays out of sight until the pointer or the keyboard reaches
/// the row, and it belongs to the row the user sees.
#[gpui_kit::test]
fn the_running_row_offers_the_background_on_hover_only(cx: &mut TestAppContext) {
    let (window, view, _requests) = open_running_desktop(cx);
    run_foreground_command(&view, cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let reveal = "activity-group-background-build-reveal";
        assert!(!window.find(reveal).visible(), "quiet until hovered");
        let chevron = window.find("activity-group-chevron-build").bounds();
        let action = window.find("activity-group-background-build").bounds();
        assert!(action.origin.x >= chevron.right(), "the action follows the chevron");
        window.hover("activity-group-build", cx);
        window.render_frame(cx);
        assert!(window.find(reveal).visible(), "the pointer on the row shows it");
        assert_eq!(window.find("activity-group-background-build").label(), Some("Run in background"));

        window.click("activity-group-build", cx);
        window.render_frame(cx);
        assert!(window.try_find("activity-group-background-build").is_none());
        assert!(window.try_find("tool-background-build").is_some(), "an opened group leaves it to the command");
        view.update(cx, |view, _| {
            let mut row = TranscriptItem::new("build".into(), "tool".into(), "Ran build".into(), "completed".into());
            row.command = Some("sleep 120".into());
            view.transcript.upsert(row);
        });
        window.render_frame(cx);
        assert!(window.try_find("tool-background-build").is_none(), "a finished command has nothing to move");
    })
    .unwrap();
}
