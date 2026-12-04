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
fn delayed_command_arguments_open_unmodified_row_but_respect_explicit_collapse(cx: &mut TestAppContext) {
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
        assert!(row.expanded);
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
        assert!(window.try_find("tool-command-card-live-command").is_some(), "running command opens inline");
        assert!(window.try_find("tool-output-live-command").is_none(), "empty output has no viewport");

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
fn new_running_command_is_visible_inside_a_tool_group(cx: &mut TestAppContext) {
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
        assert_eq!(window.find("tool-output-live-command").label(), Some("live output"));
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
        assert_eq!(window.find("tool-output-call").label(), Some("stdout line\n"));
        view.update(cx, |view, _| {
            view.handle_thread_event(notification(ThreadEvent::ItemUpdated(ItemUpdatedEvent {
                item: output("stderr warning", ToolCallStatus::InProgress, Some(true)),
            })));
        });
        window.render_frame(cx);
        assert_eq!(window.find("tool-output-call").label(), Some("stdout line\nstderr warning"));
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
