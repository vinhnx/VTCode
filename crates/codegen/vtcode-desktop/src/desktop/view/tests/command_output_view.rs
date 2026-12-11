use super::*;
use vtcode_exec_events::{CommandExecutionItem, CommandExecutionStatus, ThreadItem, ThreadItemDetails};

fn command_item(output: &str, status: CommandExecutionStatus) -> ThreadItem {
    ThreadItem {
        id: "live-command".into(),
        context: None,
        details: ThreadItemDetails::CommandExecution(Box::new(CommandExecutionItem {
            command: "cargo check".into(),
            arguments: None,
            aggregated_output: output.into(),
            exit_code: (status == CommandExecutionStatus::Completed).then_some(0),
            status,
        })),
    }
}

fn lines(count: usize) -> String {
    (0..count).map(|n| format!("line-{n}")).collect::<Vec<_>>().join("\n")
}

fn invocation(id: &str, arguments: Option<serde_json::Value>) -> ThreadItem {
    ThreadItem {
        id: id.into(),
        context: None,
        details: ThreadItemDetails::ToolInvocation(Box::new(vtcode_exec_events::ToolInvocationItem {
            tool_name: "exec_command".into(),
            arguments,
            tool_call_id: None,
            status: vtcode_exec_events::ToolCallStatus::InProgress,
            outcome: None,
        })),
    }
}

#[gpui_kit::test]
fn large_command_output_uses_bounded_preview_and_accessible_output_action(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(100), CommandExecutionStatus::Completed), false);
        });
        window.render_frame(cx);
        window.click("activity-group-live-command", cx);
        window.render_frame(cx);
        window.click("tool-live-command", cx);
        window.render_frame(cx);
        let excerpt = window.find("tool-output-live-command");
        let preview = excerpt.label().unwrap();
        assert!(preview.contains("line-0\n"));
        assert!(preview.contains("line-99"));
        assert_eq!(preview.lines().count(), 100);
        let command = window.find("tool-command-surface-live-command").bounds();
        assert!(command.bottom() <= excerpt.bounds().origin.y, "output follows the command");
        let scroll = view.read(cx).transcript_view.command_output_scrolls["live-command"]
            .handle
            .clone();
        let line_height = (cx.theme().mono_font_size * 1.25).round();
        assert!((scroll.max_offset().y - line_height * 92.).abs() <= px(1.));
        assert!(scroll.offset().y + scroll.max_offset().y <= px(1.));
        window.scroll("tool-output-live-command", gpui_kit::ScrollDelta::Pixels(point(px(0.), px(800.))), cx);
        window.render_frame(cx);
        assert!(scroll.offset().y + scroll.max_offset().y > line_height * 32.);
        assert!(window.find("tool-open-output-viewer-live-command").visible());
        focus_element_by_tab(window, "tool-open-output-viewer-live-command", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let body = window.find("output-viewer-body");
        let output = body.label().unwrap();
        assert!(output.contains("line-0\n"));
        assert!(output.contains("line-99"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn truncated_finished_output_reports_unavailable_earlier_capture(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item("tail", CommandExecutionStatus::Completed), false);
            view.transcript.set_output_truncated("live-command", true);
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);
        assert!(window.find("output-unavailable-notice").visible());
        assert!(window.find("output-body").label().unwrap().contains("tail"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn output_viewer_pages_loaded_capture_and_escape_restores_focus(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item("placeholder", CommandExecutionStatus::Completed), false);
            let _previous = view
                .session_load
                .restored_output_pages
                .insert("live-command".into(), vec!["start \u{1b}[3".into(), "1m界 end".into()]);
        });
        window.render_frame(cx);
        window.click("activity-group-live-command", cx);
        window.render_frame(cx);
        window.click("tool-live-command", cx);
        window.render_frame(cx);
        focus_element_by_tab(window, "tool-open-output-viewer-live-command", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("start "));
        window.click("output-viewer-next", cx);
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("界 end"));
        window.click("output-viewer-previous", cx);
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("start "));
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("output-viewer").is_none());
        assert_eq!(window.find("tool-open-output-viewer-live-command").focused(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn output_viewer_returns_focus_to_inspector_trigger(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item("output", CommandExecutionStatus::Completed), false);
            view.inspector.inspector_open = true;
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);
        focus_element_by_tab(window, "open-output-viewer", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.find("output-viewer").visible());
        window.press("escape", cx);
        window.render_frame(cx);
        assert_eq!(window.find("open-output-viewer").focused(), Some(true));
    })
    .unwrap();
}

#[gpui_kit::test]
fn output_viewer_reads_completed_live_spool_from_zero(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    let (commands, mut requests) = tokio::sync::mpsc::channel(4);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.backend = Some(BackendHandle { commands });
            view.selected_session_id = Some("session".into());
            view.project_runtime_item(&command_item("preview", CommandExecutionStatus::Completed), false);
            let _previous = view
                .session_load
                .live_output_spools
                .insert("live-command".into(), "live-command".into());
        });
        window.render_frame(cx);
        window.click("activity-group-live-command", cx);
        window.render_frame(cx);
        window.click("tool-live-command", cx);
        window.render_frame(cx);
        window.click("tool-open-output-viewer-live-command", cx);
    })
    .unwrap();
    let BackendCommand::Request { method, params } = requests.try_recv().unwrap() else {
        panic!("output request")
    };
    assert_eq!(method, vtcode_desktop_protocol::method::SESSION_OUTPUT_READ);
    assert_eq!(params["itemId"], "live-command");
    assert_eq!(params["offset"], 0);
    let request_id = params["requestId"].as_str().unwrap().to_string();
    let page = vtcode_desktop_protocol::SessionOutputPage {
        session_id: "session".into(),
        request_id: request_id.clone(),
        item_id: "live-command".into(),
        offset: 0,
        next_offset: 5,
        total_bytes: 10,
        text: "first".into(),
        has_more: true,
    };
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::SessionOutputResponse { request_id, result: Some(json!(page)), error: None },
            cx,
        )
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("first"));
        window.click("output-viewer-next", cx);
    })
    .unwrap();
    let BackendCommand::Request { params, .. } = requests.try_recv().unwrap() else {
        panic!("next output request")
    };
    assert_eq!(params["offset"], 5);
    let request_id = params["requestId"].as_str().unwrap().to_string();
    let page = vtcode_desktop_protocol::SessionOutputPage {
        session_id: "session".into(),
        request_id: request_id.clone(),
        item_id: "live-command".into(),
        offset: 5,
        next_offset: 10,
        total_bytes: 10,
        text: "later".into(),
        has_more: false,
    };
    view.update(cx, |view, cx| {
        view.handle_backend_event(
            BackendEvent::SessionOutputResponse { request_id, result: Some(json!(page)), error: None },
            cx,
        )
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("later"));
        window.click("output-viewer-previous", cx);
        window.render_frame(cx);
        assert_eq!(window.find("output-viewer-body").label(), Some("first"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn delayed_command_arguments_preserve_reader_disclosure(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&invocation("delayed", None), false);
        });
        window.render_frame(cx);
        assert!(window.try_find("tool-command-card-delayed").is_none());
        view.update(cx, |view, _| {
            view.project_runtime_item(&invocation("delayed", Some(json!({"command": "echo delayed"}))), false);
        });
        window.render_frame(cx);
        assert!(window.try_find("tool-command-card-delayed").is_none());
        window.click("activity-group-delayed", cx);
        window.render_frame(cx);
        window.click("tool-delayed", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-command-card-delayed").is_some());

        view.update(cx, |view, _| {
            view.project_runtime_item(&invocation("chosen", None), false);
            view.transcript.toggle_tool("chosen");
            view.transcript.toggle_tool("chosen");
            view.project_runtime_item(&invocation("chosen", Some(json!({"command": "echo chosen"}))), false);
        });
        let row = view.read(cx).transcript.items().find(|row| row.id == "chosen").unwrap();
        assert!(!row.expanded, "explicit collapse must survive delayed arguments");
        assert_eq!(row.command.as_deref(), Some("echo chosen"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn delayed_command_keeps_an_untouched_activity_group_compact(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.transcript.push(TranscriptItem::new(
                "previous-tool".into(),
                "tool".into(),
                "Read file".into(),
                "completed".into(),
            ));
            view.project_runtime_item(&invocation("delayed", None), false);
        });
        window.render_frame(cx);
        assert_eq!(window.find("activity-group-previous-tool").checked(), Some(false));
        view.update(cx, |view, _| {
            view.project_runtime_item(&invocation("delayed", Some(json!({"command": "echo grouped"}))), false);
        });
        window.render_frame(cx);
        assert_eq!(window.find("activity-group-previous-tool").checked(), Some(false));
        assert!(window.try_find("tool-command-card-delayed").is_none());
        window.click("activity-group-previous-tool", cx);
        window.render_frame(cx);
        window.click("tool-delayed", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-command-card-delayed").is_some());
        view.update(cx, |view, _| {
            view.project_runtime_item(&invocation("delayed", Some(json!({"command": "echo grouped"}))), false);
        });
        window.render_frame(cx);
        assert_eq!(window.find("activity-group-previous-tool").checked(), Some(true));
        assert!(window.try_find("tool-command-card-delayed").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn delayed_command_respects_explicitly_collapsed_activity_group(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, _| {
            view.transcript.push(TranscriptItem::new(
                "previous-tool".into(),
                "tool".into(),
                "Read file".into(),
                "completed".into(),
            ));
            view.project_runtime_item(&invocation("delayed", None), false);
            view.transcript.toggle_activity_group("delayed");
            view.transcript.toggle_activity_group("delayed");
            view.project_runtime_item(&invocation("delayed", Some(json!({"command": "echo grouped"}))), false);
        });
        let row = view.read(cx).transcript.items().find(|row| row.id == "delayed").unwrap();
        assert!(!row.expanded);
        assert!(!row.activity_expanded, "a collapsed group must stay collapsed");
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_scroll_cleanup_retains_live_rows_and_prunes_evicted_rows(cx: &mut TestAppContext) {
    use super::super::super::transcript::MAX_TRANSCRIPT_ITEMS;

    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.project_runtime_item(&command_item("retained", CommandExecutionStatus::InProgress), false);
            let focus = cx.focus_handle().tab_stop(true);
            let scrolls = &mut view.transcript_view.command_output_scrolls;
            let scroll_state = || super::super::transcript_view_state::CommandOutputScroll {
                handle: gpui_kit::ScrollHandle::default(),
                focus: focus.clone(),
                seen: None,
            };
            let _previous = scrolls.insert("live-command".into(), scroll_state());
            for index in 1..MAX_TRANSCRIPT_ITEMS {
                let _previous = scrolls.insert(format!("evicted-{index}"), scroll_state());
            }
            view.project_runtime_item(&invocation("new", Some(json!({"command": "echo new"}))), false);
            view.transcript.toggle_tool("new");
            let index = view.transcript.position_by_id("new").unwrap();
            let output = "new output".into();
            assert!(view.command_output_scroll(index, Some(&output), cx).is_some());
            let scrolls = &view.transcript_view.command_output_scrolls;
            assert_eq!(scrolls.len(), 2);
            assert!(scrolls.contains_key("live-command"));
            assert!(scrolls.contains_key("new"));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_output_supports_keyboard_scrolling_and_live_follow(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(20), CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        window.click("activity-group-live-command", cx);
        window.render_frame(cx);
        window.click("tool-live-command", cx);
        window.render_frame(cx);
        let state = &view.read(cx).transcript_view.command_output_scrolls["live-command"];
        let focus = state.focus.clone();
        let scroll = state.handle.clone();
        window.focus(&focus, cx);
        window.press("shift-tab", cx);
        window.render_frame(cx);
        assert!(!focus.is_focused(window));
        window.press("tab", cx);
        window.render_frame(cx);
        assert!(focus.is_focused(window), "the output viewport is reachable in the normal tab order");
        window.press("home", cx);
        window.render_frame(cx);
        assert_eq!(scroll.offset().y, px(0.));
        window.press("down", cx);
        window.render_frame(cx);
        assert!(scroll.offset().y < px(0.), "Down scrolls within the command rather than the transcript");
        window.press("up", cx);
        window.render_frame(cx);
        assert_eq!(scroll.offset().y, px(0.));
        window.press("end", cx);
        window.render_frame(cx);
        assert!(scroll.offset().y + scroll.max_offset().y <= px(1.));
        window.press("pageup", cx);
        window.render_frame(cx);
        let held = scroll.offset().y;
        assert!(held + scroll.max_offset().y > px(1.), "Page Up reaches older output");
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(24), CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        assert_eq!(scroll.offset().y, held, "streaming preserves the keyboard reader's position");
        window.press("end", cx);
        window.render_frame(cx);
        assert!(
            scroll.offset().y + scroll.max_offset().y <= px(1.),
            "End should reach bottom: offset {:?}, max {:?}, focused {}",
            scroll.offset(),
            scroll.max_offset(),
            focus.is_focused(window)
        );
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(27), CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        assert!(scroll.offset().y + scroll.max_offset().y <= px(1.), "End resumes live following");
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_output_follows_eight_line_viewport_and_preserves_reader_position(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item("", CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        assert!(window.try_find("tool-command-card-live-command").is_none(), "running command starts compact");
        assert!(window.try_find("tool-output-live-command").is_none(), "empty output has no viewport");
        window.click("activity-group-live-command", cx);
        window.render_frame(cx);
        window.click("tool-live-command", cx);
        window.render_frame(cx);

        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(8), CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        let scroll = view.read(cx).transcript_view.command_output_scrolls["live-command"]
            .handle
            .clone();
        assert_eq!(scroll.max_offset().y, px(0.), "eight lines fit without scrolling");
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(9), CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        assert!(
            (scroll.max_offset().y - (cx.theme().mono_font_size * 1.25).round()).abs() <= px(1.),
            "one line overflows: {:?}, font {:?}",
            scroll.max_offset().y,
            cx.theme().mono_font_size
        );
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(12), CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        let output = window.find("tool-output-live-command");
        assert_eq!(output.label(), Some(lines(12).as_str()), "older lines remain available");
        let command = window.find("tool-command-surface-live-command");
        assert_eq!(output.bounds().origin.x, command.bounds().origin.x, "command and output share a spine");
        let height = output.bounds().size.height;
        let expected = (cx.theme().mono_font_size * 1.25).round() * 8.;
        assert!((height - expected).abs() <= px(1.), "eight line boxes fit: {height:?} vs {expected:?}");
        assert!((scroll.max_offset().y - (cx.theme().mono_font_size * 1.25).round() * 4.).abs() <= px(1.));
        assert!(scroll.offset().y + scroll.max_offset().y <= px(1.), "initial view shows the latest lines");

        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(16), CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        assert!(scroll.offset().y + scroll.max_offset().y <= px(1.), "live updates follow the bottom");

        window.scroll("tool-output-live-command", gpui_kit::ScrollDelta::Pixels(point(px(0.), px(60.))), cx);
        window.render_frame(cx);
        let held = scroll.offset();
        assert!(held.y + scroll.max_offset().y > px(1.), "wheel reaches older output");
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(20), CommandExecutionStatus::Completed), false);
        });
        window.render_frame(cx);
        assert_eq!(scroll.offset(), held, "completion must not interrupt reading");
        assert_eq!(window.find("tool-output-live-command").label(), Some(lines(20).as_str()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_output_respects_zoom_and_user_disclosure(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update(|cx| {
        gpui_kit::component::theme::Theme::update(cx, |theme| theme.mono_font_size = px(20.));
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(10), CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        window.click("activity-group-live-command", cx);
        window.render_frame(cx);
        window.click("tool-live-command", cx);
        window.render_frame(cx);
        let height = window.find("tool-output-live-command").bounds().size.height;
        assert!((height - px(200.)).abs() <= px(1.), "eight enlarged lines: {height:?}");
        assert_eq!(
            window.find("tool-output-live-command").bounds().origin.x,
            window.find("tool-command-surface-live-command").bounds().origin.x,
            "command and output retain their shared spine at zoom"
        );

        window.click("tool-live-command", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-output-live-command").is_none());
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item(&lines(11), CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        assert!(window.try_find("tool-command-card-live-command").is_none(), "updates respect a collapsed row");
        window.click("tool-live-command", cx);
        window.render_frame(cx);
        assert_eq!(window.find("tool-output-live-command").label(), Some(lines(11).as_str()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn running_command_keeps_activity_group_compact_and_respects_collapse(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.transcript.push(TranscriptItem::new(
                "previous-tool".into(),
                "tool".into(),
                "Read file".into(),
                "completed".into(),
            ));
            view.project_runtime_item(&command_item("live output", CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        assert_eq!(window.find("activity-group-previous-tool").checked(), Some(false));
        window.click("activity-group-previous-tool", cx);
        window.render_frame(cx);
        window.click("tool-live-command", cx);
        window.render_frame(cx);
        assert_eq!(window.find("tool-output-live-command").label(), Some("live output"));
        window.click("activity-group-previous-tool", cx);
        window.render_frame(cx);
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item("more output", CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        assert_eq!(window.find("activity-group-previous-tool").checked(), Some(false));
        window.click("activity-group-previous-tool", cx);
        window.render_frame(cx);
        assert_eq!(window.find("tool-output-live-command").label(), Some("more output"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_group_keeps_new_commands_compact_and_preserves_choices(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item("first output", CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        assert!(window.try_find("tool-command-card-live-command").is_none());

        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item("first done", CommandExecutionStatus::Completed), false);
            view.project_runtime_item(&invocation("second", Some(json!({"command": "echo second"}))), false);
        });
        window.render_frame(cx);
        assert_eq!(window.find("activity-group-live-command").checked(), Some(false));
        window.click("activity-group-live-command", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-command-card-second").is_none());
        window.click("tool-second", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-command-card-second").is_some());

        view.update(cx, |view, _| {
            view.project_runtime_item(&invocation("third", Some(json!({"command": "echo third"}))), false);
        });
        window.render_frame(cx);
        assert_eq!(window.find("activity-group-live-command").checked(), Some(true));
        assert!(window.try_find("tool-command-card-second").is_some());
        assert!(window.try_find("tool-command-card-third").is_none());
        window.click("tool-second", cx);
        window.click("activity-group-live-command", cx);
        window.render_frame(cx);
        view.update(cx, |view, _| {
            view.project_runtime_item(&invocation("fourth", Some(json!({"command": "echo fourth"}))), false);
        });
        window.render_frame(cx);
        assert_eq!(window.find("activity-group-live-command").checked(), Some(false));
        window.click("activity-group-live-command", cx);
        window.render_frame(cx);
        assert!(window.try_find("tool-command-card-second").is_none());
        assert!(window.try_find("tool-command-card-fourth").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn opened_single_command_stays_visible_when_group_forms(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&command_item("first output", CommandExecutionStatus::InProgress), false);
        });
        window.render_frame(cx);
        window.click("activity-group-live-command", cx);
        window.render_frame(cx);
        window.click("tool-live-command", cx);
        window.render_frame(cx);
        view.update(cx, |view, _| {
            view.project_runtime_item(&invocation("second", Some(json!({"command": "echo second"}))), false);
        });
        window.render_frame(cx);
        assert_eq!(window.find("activity-group-live-command").checked(), Some(true));
        assert!(window.try_find("tool-output-live-command").is_some());
        assert!(window.try_find("tool-command-card-second").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_output_renders_live_tool_output_deltas_and_completion(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::ThreadEventNotification;
    use vtcode_exec_events::*;

    let (window, view) = open_desktop_sized(cx, 1000., 1200.);
    let notification = |event| ThreadEventNotification {
        session_id: "session".into(),
        turn_id: Some("turn".into()),
        event: VersionedThreadEvent::new(event),
    };
    let output = |text: &str, status, delta| ThreadItem {
        id: "capture".into(),
        context: None,
        details: ThreadItemDetails::ToolOutput(Box::new(ToolOutputItem {
            subagent_ids: Vec::new(),
            call_id: "call".into(),
            tool_call_id: None,
            spool_path: None,
            output: text.into(),
            is_delta: delta,
            exit_code: None,
            status,
            app_previews: Vec::new(),
        })),
    };
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.selected_session_id = Some("session".into());
            view.handle_thread_event(notification(ThreadEvent::ItemStarted(ItemStartedEvent {
                item: ThreadItem {
                    id: "call".into(),
                    context: None,
                    details: ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
                        tool_name: "exec_command".into(),
                        arguments: None,
                        tool_call_id: None,
                        status: ToolCallStatus::InProgress,
                        outcome: None,
                    })),
                },
            })));
            view.handle_thread_event(notification(ThreadEvent::ItemUpdated(ItemUpdatedEvent {
                item: output("  ", ToolCallStatus::InProgress, Some(true)),
            })));
            let row = view.transcript.items().find(|row| row.id == "call").unwrap();
            assert_eq!(row.output.as_deref(), Some("  "), "retain a leading delta before arguments arrive");
            view.handle_thread_event(notification(ThreadEvent::ItemUpdated(ItemUpdatedEvent {
                item: ThreadItem {
                    id: "call".into(),
                    context: None,
                    details: ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
                        tool_name: "exec_command".into(),
                        arguments: Some(json!({"command": "run-check"})),
                        tool_call_id: None,
                        status: ToolCallStatus::InProgress,
                        outcome: None,
                    })),
                },
            })));
            view.handle_thread_event(notification(ThreadEvent::ItemUpdated(ItemUpdatedEvent {
                item: output("stdout line\n", ToolCallStatus::InProgress, Some(true)),
            })));
        });
        window.render_frame(cx);
        window.click("activity-group-call", cx);
        window.render_frame(cx);
        window.click("tool-call", cx);
        window.render_frame(cx);
        assert_eq!(window.find("tool-output-call").label(), Some("  stdout line\n"));
        view.update(cx, |view, _| {
            view.handle_thread_event(notification(ThreadEvent::ItemUpdated(ItemUpdatedEvent {
                item: output("stderr warning", ToolCallStatus::InProgress, Some(true)),
            })));
        });
        window.render_frame(cx);
        assert_eq!(window.find("tool-output-call").label(), Some("  stdout line\nstderr warning"));
        view.update(cx, |view, _| {
            view.handle_thread_event(notification(ThreadEvent::ItemCompleted(ItemCompletedEvent {
                item: output("stdout line\nstderr warning\nfailed", ToolCallStatus::Failed, None),
            })));
        });
        window.render_frame(cx);
        assert_eq!(window.find("tool-output-call").label(), Some("stdout line\nstderr warning\nfailed"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn blank_live_capture_is_cleared_on_completion(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::ThreadEventNotification;
    use vtcode_exec_events::*;

    let (_window, view) = open_desktop(cx);
    let notification = |event| ThreadEventNotification {
        session_id: "session".into(),
        turn_id: Some("turn".into()),
        event: VersionedThreadEvent::new(event),
    };
    let output = |status, is_delta| ThreadItem {
        id: "blank-output".into(),
        context: None,
        details: ThreadItemDetails::ToolOutput(Box::new(ToolOutputItem {
            subagent_ids: Vec::new(),
            call_id: "blank".into(),
            tool_call_id: None,
            spool_path: None,
            output: " \n".into(),
            is_delta,
            exit_code: None,
            status,
            app_previews: Vec::new(),
        })),
    };
    view.update(cx, |view, _| {
        view.selected_session_id = Some("session".into());
        view.handle_thread_event(notification(ThreadEvent::ItemStarted(ItemStartedEvent {
            item: invocation("blank", None),
        })));
        view.handle_thread_event(notification(ThreadEvent::ItemUpdated(ItemUpdatedEvent {
            item: output(ToolCallStatus::InProgress, Some(true)),
        })));
        let row = view.transcript.items().find(|row| row.id == "blank").unwrap();
        assert_eq!(row.output.as_deref(), Some(" \n"));
        view.handle_thread_event(notification(ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: output(ToolCallStatus::Completed, None),
        })));
        let row = view.transcript.items().find(|row| row.id == "blank").unwrap();
        assert!(row.output.is_none());
        assert!(row.output_item_id.is_none());
    });
}
