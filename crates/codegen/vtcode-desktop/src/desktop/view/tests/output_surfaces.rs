use super::*;
use crate::desktop::inspector as output_inspector;

#[test]
fn output_tail_strips_terminal_controls_without_changing_capture() {
    let raw: gpui_kit::SharedString =
        "start \u{1b}[31mred\u{1b}[0m\n\u{1b}]8;;https://example.com\u{7}link\u{1b}]8;;\u{7}\u{7} end".into();
    assert_eq!(output_inspector::display_output_tail(&raw), "start red\nlink end");
    assert!(raw.contains("\u{1b}[31m"));
    let incomplete: gpui_kit::SharedString = "before\u{1b}[31".into();
    assert_eq!(output_inspector::display_output_tail(&incomplete), "before");
    assert_eq!(output_inspector::display_output_tail(&"plain\u{7}text".into()), "plaintext");
    assert_eq!(output_inspector::output_tail(&raw), raw);
}

#[gpui_kit::test]
fn output_surfaces_show_clean_terminal_text_and_copy_the_capture(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let raw = "first \u{1b}[31merror\u{1b}[0m\nsecond\u{7}";
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item =
                TranscriptItem::new("ansi-output".into(), "tool".into(), "Command".into(), "completed".into());
            item.output = Some(raw.into());
            item.expanded = true;
            view.transcript.push(item);
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);
        assert_eq!(window.find("output-body").label(), Some("first error\nsecond"));
        assert!(window.try_find("tool-output-ansi-output").is_none());
        window.click("copy-output", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some(raw));
    })
    .unwrap();
}

#[gpui_kit::test]
fn empty_tool_capture_does_not_fall_back_to_metadata(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new(
                "empty-output".into(),
                "tool".into(),
                "Command".into(),
                "running\n\n{\"type\":\"tool_output\"}".into(),
            );
            item.output = Some("".into());
            item.expanded = true;
            view.transcript.push(item);
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);
        assert!(window.try_find("tool-output-empty-output").is_none());
        assert_eq!(window.find("output-body").label().unwrap_or_default(), "");
    })
    .unwrap();
}

#[gpui_kit::test]
fn transcript_opens_full_capture_in_inspector(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new("compact".into(), "tool".into(), "Command".into(), "running".into());
            item.output = Some(numbered_output_lines(20).into());
            item.expanded = true;
            view.transcript.push(item);
            view.inspector.inspector_open = false;
        });
        window.render_frame(cx);
        // Running rows preview the live tail inline (last N lines only);
        // the full capture stays one jump away in the Output tab.
        let excerpt = window.find("tool-output-compact");
        let preview = excerpt.label().unwrap();
        assert!(preview.contains("output line 19"), "live tail keeps the newest line: {preview}");
        assert!(!preview.contains("output line 0\n"), "live tail drops the oldest lines: {preview}");
        assert!(window.find("tool-open-output-compact").visible());
        focus_element_by_tab(window, "tool-open-output-compact", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        let full_element = window.find("output-body");
        let full = full_element.label().unwrap();
        assert!(full.contains("output line 0\n"));
        assert!(full.contains("output line 19"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn long_output_stays_out_of_transcript_and_remains_available(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 800., 900.);
    let output = format!("start {} end", "long output ".repeat(150));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new("long-preview".into(), "tool".into(), "Command".into(), "done".into());
            item.output = Some(output.clone().into());
            item.expanded = true;
            view.transcript.push(item);
        });
        window.render_frame(cx);
        assert!(window.try_find("tool-output-long-preview").is_none());
        window.click("tool-open-output-long-preview", cx);
        window.render_frame(cx);
        assert_eq!(window.find("output-body").label(), Some(output.as_str()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn long_command_wraps_and_copies_without_overlaying_code(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1400.);
    let command = format!("printf '%s' {}", "argument ".repeat(30));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = false;
            view.inspector.inspector_open = false;
            let mut item =
                TranscriptItem::new("long-command".into(), "tool".into(), "Run command".into(), "done".into());
            item.command = Some(command.clone().into());
            item.expanded = true;
            view.transcript.push(item);
        });
        window.render_frame(cx);
        view.update(cx, |view, cx| {
            view.transcript_view.keyboard_focused_message = Some("long-command".into());
            cx.notify();
        });
        window.render_frame(cx);
        let code = window.find("tool-command-surface-long-command");
        assert_eq!(code.label(), Some(command.as_str()));
        assert!(code.bounds().size.height > px(60.), "long command wraps inside its surface");
        let copy = window.find("copy-tool-command-long-command");
        assert!(
            copy.visible(),
            "copy {:?}, code {:?}, selected {:?}",
            copy.bounds(),
            code.bounds(),
            view.read(cx).transcript_view.keyboard_focused_message
        );
        assert!(copy.bounds().bottom() <= code.bounds().top());
        window.click("copy-tool-command-long-command", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some(command.as_str()));
    })
    .unwrap();
}

/// The tool-command surface overrides the shared `TextViewStyle`, so it must
/// refine the capped code-block style rather than replace it. Without that,
/// a long shell command stays an unbounded row in the virtualized transcript.
#[gpui_kit::test]
fn long_command_code_block_keeps_the_shared_height_cap(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1000., 1400.);
    let command = (0..200).map(|index| format!("echo {index}\n")).collect::<String>();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item =
                TranscriptItem::new("capped-command".into(), "tool".into(), "Run command".into(), "done".into());
            item.command = Some(command.into());
            item.expanded = true;
            // The short preview fits by construction; expand it so the test
            // actually exercises the shared code-block height cap.
            item.command_expanded = true;
            view.transcript.push(item);
        });
        window.render_frame(cx);
        let code = window.find("tool-command-surface-capped-command");
        // Uncapped, 200 mono lines would be ~4,000px tall.
        assert!(code.bounds().size.height < px(520.), "long command code block was not capped: {:?}", code.bounds(),);
    })
    .unwrap();
}

#[gpui_kit::test]
fn keyboard_can_expand_tool_and_copy_command_without_row_selection(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item =
                TranscriptItem::new("keyboard-command".into(), "tool".into(), "Command".into(), "done".into());
            item.command = Some("printf 'a b'".into());
            view.transcript.push(item);
        });
        window.render_frame(cx);
        focus_element_by_tab(window, "activity-group-keyboard-command", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        focus_element_by_tab(window, "tool-keyboard-command", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(view.read(cx).transcript_view.keyboard_focused_message.is_none());
        focus_element_by_tab(window, "copy-tool-command-keyboard-command", cx);
        window.press("enter", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some("printf 'a b'"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn long_command_previews_three_lines_and_discloses_the_rest(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let command = (0..6).map(|index| format!("echo line-{index}")).collect::<Vec<_>>().join("\n");
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new("preview".into(), "tool".into(), "Ran command".into(), "done".into());
            item.command = Some(command.clone().into());
            item.expanded = true;
            view.transcript.push(item);
        });
        window.render_frame(cx);
        let surface = window.find("tool-command-surface-preview");
        assert_eq!(
            surface.label(),
            Some(command.as_str()),
            "the accessible label keeps the full command behind the preview"
        );
        let toggle = window.find("tool-command-expand-preview");
        assert_eq!(toggle.role(), Some(gpui_kit::Role::Button));
        assert_eq!(toggle.label(), Some("Show full command"));
        let collapsed_height = surface.bounds().size.height;

        window.click("tool-command-expand-preview", cx);
        window.render_frame(cx);
        assert_eq!(window.find("tool-command-expand-preview").label(), Some("Hide full command"));
        let expanded_height = window.find("tool-command-surface-preview").bounds().size.height;
        assert!(
            expanded_height > collapsed_height,
            "full command replaces the short preview: {collapsed_height:?} -> {expanded_height:?}"
        );

        window.click("tool-command-expand-preview", cx);
        window.render_frame(cx);
        assert_eq!(window.find("tool-command-expand-preview").label(), Some("Show full command"));
    })
    .unwrap();
}

#[test]
fn command_preview_hides_the_fourth_line_and_later_until_expanded() {
    use super::super::transcript_command::command_preview;

    let three = "one\ntwo\nthree";
    let four = "one\ntwo\nthree\nfour";
    let collapsed_three = command_preview(three, false);
    assert_eq!(collapsed_three.visible, three);
    assert!(!collapsed_three.has_more, "three lines fit the preview");

    let collapsed_four = command_preview(four, false);
    assert_eq!(collapsed_four.visible, "one\ntwo\nthree", "the fourth line is behind the disclosure");
    assert!(collapsed_four.has_more);

    let expanded_four = command_preview(four, true);
    assert_eq!(expanded_four.visible, four, "the disclosure reveals the whole command");
    assert!(expanded_four.has_more, "the disclosure stays available while expanded");
}

#[test]
fn command_preview_paints_a_prompt_without_leaking_it_into_the_label() {
    assert_eq!(
        super::super::transcript_command::prompt_command("printf 'one'\nprintf 'two'"),
        "$ printf 'one'\n  printf 'two'"
    );
    assert_eq!(super::super::transcript_command::prompt_command("echo one"), "$ echo one");
    // A trailing newline is not a command line: no phantom indented blank.
    assert_eq!(super::super::transcript_command::prompt_command("echo one\necho two\n"), "$ echo one\n  echo two");
    // CRLF commands use the same line model as the preview cutoff.
    assert_eq!(
        super::super::transcript_command::prompt_command("echo one\r\necho two\r\n"),
        "$ echo one\n  echo two"
    );
}

#[gpui_kit::test]
fn short_command_needs_no_disclosure(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let command = "printf 'one'\nprintf 'two'";
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new("prompt".into(), "tool".into(), "Ran command".into(), "done".into());
            item.command = Some(command.into());
            item.expanded = true;
            view.transcript.push(item);
        });
        window.render_frame(cx);
        assert_eq!(
            window.find("tool-command-surface-prompt").label(),
            Some(command),
            "copy and assistive tech see the command unchanged"
        );
        assert!(window.try_find("tool-command-expand-prompt").is_none(), "a short command needs no disclosure");
    })
    .unwrap();
}

#[gpui_kit::test]
fn keyboard_can_toggle_the_full_command(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let command = (0..5).map(|index| format!("echo {index}")).collect::<Vec<_>>().join("\n");
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item =
                TranscriptItem::new("keyboard-preview".into(), "tool".into(), "Ran command".into(), "done".into());
            item.command = Some(command.into());
            item.expanded = true;
            view.transcript.push(item);
        });
        window.render_frame(cx);
        focus_element_by_tab(window, "tool-command-expand-keyboard-preview", cx);
        assert_eq!(window.find("tool-command-expand-keyboard-preview").focused(), Some(true));
        window.press("enter", cx);
        window.render_frame(cx);
        assert_eq!(window.find("tool-command-expand-keyboard-preview").label(), Some("Hide full command"));
        assert!(
            view.read(cx)
                .transcript
                .items()
                .any(|item| item.id == "keyboard-preview" && item.command_expanded),
            "the toggle is owned by the transcript row"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_card_groups_the_prompt_and_captured_output(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new("grouped".into(), "tool".into(), "Ran printf".into(), "running".into());
            item.command = Some("printf 'hello'\necho one\necho two\necho three".into());
            item.output = Some("hello".into());
            item.expanded = true;
            view.transcript.push(item);
        });
        window.render_frame(cx);
        let card = window.find("tool-command-card-grouped").bounds();
        let code = window.find("tool-command-surface-grouped").bounds();
        let toggle = window.find("tool-command-expand-grouped").bounds();
        let output = window.find("tool-output-grouped").bounds();
        assert!(
            (code.left() - toggle.left()).abs() <= px(1.) && (code.left() - output.left()).abs() <= px(1.),
            "prompt, disclosure, and output share one spine: {code:?} {toggle:?} {output:?}"
        );
        assert!(
            card.left() <= code.left() && code.right() <= card.right(),
            "code stays inside the card: {card:?} {code:?}"
        );
        assert!(
            card.left() <= output.left() && output.right() <= card.right(),
            "output shares the card: {card:?} {output:?}"
        );
        assert!(output.top() > code.bottom(), "output follows the command: {code:?} {output:?}");
        assert_eq!(window.find("tool-output-grouped").label(), Some("hello"));
    })
    .unwrap();
}

fn projected_command(id: &str, aggregated_output: &str) -> vtcode_exec_events::ThreadItem {
    use vtcode_exec_events::*;
    ThreadItem {
        id: id.into(),
        context: None,
        details: ThreadItemDetails::CommandExecution(Box::new(CommandExecutionItem {
            command: "cargo check".into(),
            arguments: None,
            aggregated_output: aggregated_output.into(),
            exit_code: Some(0),
            status: CommandExecutionStatus::Completed,
        })),
    }
}

#[gpui_kit::test]
fn output_surfaces_never_show_the_structured_envelope(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let raw = "command output\nStructured output:\n{\"lifecycle_state\": \"exited\", \"exit_code\": 0}";
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.project_runtime_item(&projected_command("structured-command", raw), false);
            view.transcript.toggle_tool("structured-command");
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);

        // Projection strips the envelope, so neither surface can render it…
        assert!(window.try_find("output-body-structured").is_none());
        assert!(window.try_find("tool-output-structured-command-structured").is_none());
        // …and labels plus copies carry the same human text.
        assert_eq!(window.find("output-body").label(), Some("command output"));
        assert_eq!(window.find("tool-output-structured-command").label(), Some("command output"));
        window.click("copy-output", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some("command output"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn output_surfaces_leave_truncated_structured_json_as_plain_text(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let output = "command output\nStructured output:\n{\"lifecycle_state\": \"exited\",";
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            // Asymmetric with the stripping test: truncated JSON never parses,
            // so the fail-open projection keeps every byte and the surfaces
            // render it literally — noise, never loss.
            view.project_runtime_item(&projected_command("truncated-output", output), false);
            view.transcript.toggle_tool("truncated-output");
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);

        assert!(window.try_find("output-body-structured").is_none());
        assert!(window.try_find("tool-output-truncated-output-structured").is_none());
        assert_eq!(window.find("output-body").label(), Some(output));
        assert_eq!(window.find("tool-output-truncated-output").label(), Some(output));
    })
    .unwrap();
}

fn numbered_output_lines(count: usize) -> String {
    (0..count)
        .map(|index| format!("output line {index}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn exec_item_context(turn_id: &str) -> vtcode_exec_events::ItemContext {
    vtcode_exec_events::ItemContext {
        task_id: "task".into(),
        turn_id: turn_id.into(),
        actor_id: "actor".into(),
        parent_actor_id: None,
        timestamp: "2026-11-30T04:00:00+00:00".into(),
        activity: None,
    }
}

fn exec_invocation(status: vtcode_exec_events::ToolCallStatus) -> vtcode_exec_events::ThreadItem {
    use vtcode_exec_events::*;
    ThreadItem {
        id: "launch".into(),
        context: None,
        details: ThreadItemDetails::ToolInvocation(Box::new(ToolInvocationItem {
            tool_name: "exec_command".into(),
            arguments: Some(json!({"action": "run", "command": "cargo check"})),
            tool_call_id: None,
            status,
            outcome: None,
        })),
    }
}

fn exec_output_item(
    id: &str,
    call_id: &str,
    status: vtcode_exec_events::ToolCallStatus,
    output: &str,
    exit_code: Option<i32>,
    turn_id: Option<&str>,
) -> vtcode_exec_events::ThreadItem {
    use vtcode_exec_events::*;
    ThreadItem {
        id: id.into(),
        context: turn_id.map(exec_item_context).map(Box::new),
        details: ThreadItemDetails::ToolOutput(Box::new(ToolOutputItem {
            subagent_ids: Vec::new(),
            call_id: call_id.into(),
            tool_call_id: None,
            spool_path: None,
            output: output.into(),
            is_delta: None,
            exit_code,
            status,
            app_previews: Vec::new(),
        })),
    }
}

fn exec_notification(
    event: vtcode_exec_events::ThreadEvent,
    turn_id: &str,
) -> vtcode_desktop_protocol::ThreadEventNotification {
    exec_notification_with_turn(event, Some(turn_id))
}

fn exec_notification_with_turn(
    event: vtcode_exec_events::ThreadEvent,
    turn_id: Option<&str>,
) -> vtcode_desktop_protocol::ThreadEventNotification {
    vtcode_desktop_protocol::ThreadEventNotification {
        session_id: "session".into(),
        turn_id: turn_id.map(str::to_owned),
        event: vtcode_exec_events::VersionedThreadEvent::new(event),
    }
}

fn seed_yielded_command_card(view: &Entity<DesktopView>, cx: &mut TestAppContext) {
    use vtcode_exec_events::*;
    view.update(cx, |view, _| {
        view.handle_thread_event(exec_notification(
            ThreadEvent::ItemStarted(ItemStartedEvent { item: exec_invocation(ToolCallStatus::InProgress) }),
            "turn-1",
        ));
        view.handle_thread_event(exec_notification(
            ThreadEvent::ItemCompleted(ItemCompletedEvent { item: exec_invocation(ToolCallStatus::Completed) }),
            "turn-1",
        ));
        view.handle_thread_event(exec_notification(
            ThreadEvent::ItemCompleted(ItemCompletedEvent {
                item: exec_output_item(
                    "launch:output",
                    "launch",
                    ToolCallStatus::Completed,
                    "Blocking waiting for file lock on build directory",
                    None,
                    None,
                ),
            }),
            "turn-1",
        ));
        view.handle_thread_event(exec_notification(
            ThreadEvent::ItemUpdated(ItemUpdatedEvent {
                item: exec_output_item(
                    "launch:exec-session-output",
                    "launch",
                    ToolCallStatus::InProgress,
                    "Compiling aws-lc-sys v0.46.0",
                    None,
                    Some("turn-1"),
                ),
            }),
            "turn-1",
        ));
    });
}

#[gpui_kit::test]
fn yielded_command_card_follows_detached_session_across_turns(cx: &mut TestAppContext) {
    use vtcode_exec_events::*;
    let (_window, view) = open_desktop(cx);
    seed_yielded_command_card(&view, cx);
    view.update(cx, |view, _| {
        let rows: Vec<_> = view.transcript.items().filter(|row| row.is_tool()).collect();
        assert_eq!(rows.len(), 1, "live progress must stay on the original command card");
        assert_eq!(rows[0].id, "launch");
        assert!(rows[0].text.starts_with("in progress"), "text: {}", rows[0].text);
        assert_eq!(rows[0].output.as_deref(), Some("Compiling aws-lc-sys v0.46.0"));
        assert!(view.transcript.position_by_id("launch:exec-session-output").is_none());

        // The terminal result arrives while the user is in a later turn.
        view.handle_thread_event(exec_notification(
            ThreadEvent::ItemCompleted(ItemCompletedEvent {
                item: exec_output_item(
                    "launch:exec-session-output",
                    "launch",
                    ToolCallStatus::Completed,
                    "Finished `dev` profile in 9m 08s",
                    Some(0),
                    Some("turn-1"),
                ),
            }),
            "turn-2",
        ));

        let rows: Vec<_> = view.transcript.items().filter(|row| row.is_tool()).collect();
        assert_eq!(rows.len(), 1, "the cross-turn completion must not create an orphan output row");
        assert_eq!(rows[0].id, "launch");
        assert!(rows[0].text.starts_with("completed"), "text: {}", rows[0].text);
        assert_eq!(rows[0].output.as_deref(), Some("Finished `dev` profile in 9m 08s"));
    });
}

#[gpui_kit::test]
fn yielded_command_card_follows_idle_detached_completion(cx: &mut TestAppContext) {
    use vtcode_exec_events::*;
    let (_window, view) = open_desktop(cx);
    seed_yielded_command_card(&view, cx);
    view.update(cx, |view, _| {
        // The watcher can observe exit after the launch turn ended, with no
        // active turn id on the notification.
        view.handle_thread_event(exec_notification_with_turn(
            ThreadEvent::ItemCompleted(ItemCompletedEvent {
                item: exec_output_item(
                    "launch:exec-session-output",
                    "launch",
                    ToolCallStatus::Completed,
                    "Finished `dev` profile in 9m 08s",
                    Some(0),
                    Some("turn-1"),
                ),
            }),
            None,
        ));

        let rows: Vec<_> = view.transcript.items().filter(|row| row.is_tool()).collect();
        assert_eq!(rows.len(), 1, "idle completion must not create an orphan output row");
        assert_eq!(rows[0].id, "launch");
        assert!(rows[0].text.starts_with("completed"), "text: {}", rows[0].text);
        assert_eq!(rows[0].output.as_deref(), Some("Finished `dev` profile in 9m 08s"));
    });
}

/// Remaining scroll distance to the Output pane's live edge, read from the
/// raw handle state (independent of the production pinned predicate).
fn output_remaining_to_bottom(scroll: &gpui_kit::ScrollHandle) -> gpui_kit::Pixels {
    scroll.offset().y + scroll.max_offset().y
}

#[gpui_kit::test]
fn output_tab_follows_growing_output_while_pinned_to_bottom(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new(
                "streaming-output".into(),
                "tool".into(),
                "Streaming command".into(),
                "running".into(),
            );
            item.output = Some(numbered_output_lines(300).into());
            view.transcript.push(item);
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);

        let state = view.read(cx);
        assert!(state.inspector.output_scroll.max_offset().y > px(0.), "fixture must overflow the pane");
        assert!(
            output_remaining_to_bottom(&state.inspector.output_scroll) <= px(1.),
            "fresh output pins to its live edge"
        );
        assert!(window.try_find("output-jump-latest").is_none());

        view.update(cx, |view, _| {
            let mut grown = TranscriptItem::new(
                "streaming-output".into(),
                "tool".into(),
                "Streaming command".into(),
                "running".into(),
            );
            grown.output = Some(numbered_output_lines(400).into());
            view.transcript.upsert(grown);
        });
        window.render_frame(cx);

        let state = view.read(cx);
        assert!(
            output_remaining_to_bottom(&state.inspector.output_scroll) <= px(1.),
            "growth while pinned follows the live edge"
        );
        assert!(window.try_find("output-jump-latest").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn output_tab_follows_changed_tail_with_unchanged_byte_length(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let first = format!("{}{}", numbered_output_lines(300), " ".repeat(200));
        let next = format!("{}{}", numbered_output_lines(300), "\n".repeat(200));
        assert_eq!(first.len(), next.len());
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new("same-length".into(), "tool".into(), "Command".into(), "running".into());
            item.output = Some(first.into());
            view.transcript.push(item);
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);
        view.update(cx, |view, _| view.transcript.set_output("same-length", Some(next.into())));
        window.render_frame(cx);
        assert!(output_remaining_to_bottom(&view.read(cx).inspector.output_scroll) <= px(1.));
    })
    .unwrap();
}

#[gpui_kit::test]
fn output_tab_pauses_follow_when_scrolled_up_until_jump_to_latest(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new(
                "streaming-output".into(),
                "tool".into(),
                "Streaming command".into(),
                "running".into(),
            );
            item.output = Some(numbered_output_lines(300).into());
            view.transcript.push(item);
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);
        view.update(cx, |view, _| {
            let mid = view.inspector.output_scroll.max_offset().y / 2.;
            view.inspector.output_scroll.set_offset(point(px(0.), -mid));
        });
        window.render_frame(cx);

        let state = view.read(cx);
        assert!(state.inspector.output_scroll.max_offset().y > px(0.), "fixture must overflow the pane");
        assert!(
            output_remaining_to_bottom(&state.inspector.output_scroll) > px(1.),
            "scrolling up leaves the live edge"
        );
        let held_offset = state.inspector.output_scroll.offset();

        view.update(cx, |view, _| {
            let mut grown = TranscriptItem::new(
                "streaming-output".into(),
                "tool".into(),
                "Streaming command".into(),
                "running".into(),
            );
            grown.output = Some(numbered_output_lines(400).into());
            view.transcript.upsert(grown);
        });
        window.render_frame(cx);

        let state = view.read(cx);
        assert_eq!(state.inspector.output_scroll.offset(), held_offset, "growth must not move a reader");
        assert_eq!(window.find("output-jump-latest").label(), Some("Jump to latest output"));

        window.click("output-jump-latest", cx);
        window.render_frame(cx);

        let state = view.read(cx);
        assert!(output_remaining_to_bottom(&state.inspector.output_scroll) <= px(1.), "jump resumes the live edge");
        assert!(window.try_find("output-jump-latest").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn output_tab_filters_lines_by_query_with_counts_and_empty_state(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new(
                "filtered-output".into(),
                "tool".into(),
                "Filtered command".into(),
                "completed".into(),
            );
            item.output = Some("alpha one\nbeta two\nALPHA three\n".into());
            view.transcript.push(item);
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);

        assert!(window.try_find("output-filter-count").is_none(), "no count without a query");
        assert_eq!(window.find("output-body").label(), Some("alpha one\nbeta two\nALPHA three\n"));

        view.update(cx, |view, cx| {
            view.inspector
                .output_filter_input
                .update(cx, |input, cx| input.set_value("alpha", window, cx));
        });
        window.render_frame(cx);

        assert_eq!(window.find("output-body").label(), Some("alpha one\nALPHA three"));
        assert_eq!(window.find("output-filter-count").label(), Some("2 of 3 shown"));

        view.update(cx, |view, cx| {
            view.inspector
                .output_filter_input
                .update(cx, |input, cx| input.set_value("zzz", window, cx));
        });
        window.render_frame(cx);

        assert_eq!(window.find("output-filter-empty").label(), Some("No lines match this filter"));
        assert_eq!(window.find("output-filter-count").label(), Some("0 of 3 shown"));

        view.update(cx, |view, cx| {
            view.inspector
                .output_filter_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        });
        window.render_frame(cx);

        assert_eq!(window.find("output-body").label(), Some("alpha one\nbeta two\nALPHA three\n"));
        assert!(window.try_find("output-filter-count").is_none(), "clearing restores the full tail");
    })
    .unwrap();
}

#[gpui_kit::test]
fn output_tab_resets_scroll_when_switching_captures(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut running =
                TranscriptItem::new("running-output".into(), "tool".into(), "Running command".into(), "running".into());
            running.output = Some(numbered_output_lines(300).into());
            view.transcript.push(running);
            let mut done =
                TranscriptItem::new("done-output".into(), "tool".into(), "Done command".into(), "completed".into());
            done.output = Some(numbered_output_lines(350).into());
            view.transcript.push(done);
            view.inspector.selected_output_id = Some("running-output".into());
            view.inspector.inspector_tab = crate::desktop::inspector::InspectorTab::Output;
        });
        window.render_frame(cx);

        let state = view.read(cx);
        assert!(state.inspector.output_scroll.offset().y < px(0.), "running output must have followed away from top");

        view.update(cx, |view, _| {
            view.inspector.selected_output_id = Some("done-output".into());
        });
        window.render_frame(cx);

        let state = view.read(cx);
        assert_eq!(state.inspector.output_scroll.offset().y, px(0.), "a new capture starts at the top");
        assert_eq!(window.find("output-body").label(), Some(numbered_output_lines(350).as_str()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn standalone_output_text_stays_on_the_tool_title_spine(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut item = TranscriptItem::new("spine".into(), "tool".into(), "Ran printf".into(), "running".into());
            item.output = Some("hello".into());
            item.expanded = true;
            view.transcript.push(item);
        });
        window.render_frame(cx);

        let title = window.find("tool-title-spine").bounds();
        let output = window.find("tool-output-spine").bounds();
        let text_left = output.origin.x + super::super::themes::layout::padding::ROW_INSET.to_pixels(window.rem_size());
        assert!(
            (text_left - title.origin.x).abs() <= px(1.),
            "output text must share the 32px title spine: title={title:?} output={output:?}"
        );
    })
    .unwrap();
}
