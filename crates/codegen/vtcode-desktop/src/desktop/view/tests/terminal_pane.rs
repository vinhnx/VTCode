//! Terminal tab against a real `/bin/sh`: keys, focus, selection, sizing, and
//! the shell's lifetime.

use super::super::SidePaneTab;
use super::*;
use gpui_kit::point;
use std::time::Instant;

fn open_terminal(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<DesktopView>, tempfile::TempDir) {
    cx.executor().allow_parking();
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, _| view.workspace = Some(dir.path().to_path_buf()));
    cx.update_window(window, |_, window, cx| {
        window.press("cmd-j", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).terminal_pane.focus.is_focused(window), "ready for typing");
    })
    .unwrap();
    (window, view, dir)
}

fn screen_text(view: &DesktopView) -> String {
    let tab = view.terminal_pane.tab.as_ref().unwrap();
    tab.display_rows()
        .iter()
        .map(|row| row.iter().map(|run| run.text.as_str()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn screen_text_of(view: &Entity<DesktopView>, cx: &mut TestAppContext) -> String {
    view.read_with(cx, |view, _| screen_text(view))
}

/// Drain the PTY until `done`, on real time: the shell is a real process.
fn wait_until(
    view: &Entity<DesktopView>,
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&DesktopView) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (finished, text) = view.update(cx, |view, cx| {
            let _more = view.drain_terminal(cx);
            (done(view), screen_text(view))
        });
        if finished {
            return;
        }
        assert!(Instant::now() < deadline, "{what} never happened; screen was {text:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn type_line(window: AnyWindowHandle, line: &str, cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        for character in line.chars() {
            let key = if character == ' ' {
                "space".to_owned()
            } else {
                character.to_string()
            };
            window.press(&key, cx);
        }
        window.press("enter", cx);
    })
    .unwrap();
}

/// Typed text echoes once; a second copy proves the shell ran it.
fn shows_twice(marker: &'static str) -> impl FnMut(&DesktopView) -> bool {
    move |view| screen_text(view).matches(marker).count() >= 2
}

#[gpui_kit::test]
fn typing_runs_in_the_shell_and_ctrl_c_interrupts(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    // A Ctrl-C that lands before the shell has started its command interrupts
    // nothing, so first see the command answer.
    type_line(window, "cat", cx);
    type_line(window, "ready", cx);
    wait_until(&view, cx, "the copy from cat", shows_twice("ready"));
    cx.update_window(window, |_, window, cx| window.press("ctrl-c", cx)).unwrap();
    // Only a shell drops the quotes; cat would repeat them.
    type_line(window, "echo zx''qj9", cx);
    wait_until(&view, cx, "the echo", |view| screen_text(view).contains("zxqj9"));
}

/// `ctrl-b` toggles the sidebar and Escape leaves a view everywhere else.
#[gpui_kit::test]
fn app_chords_without_cmd_go_to_the_shell(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    let sidebar = view.read_with(cx, |view, _| view.pane_layout.sidebar_open);
    type_line(window, "cat -v", cx);
    cx.update_window(window, |_, window, cx| {
        window.press("ctrl-b", cx);
        window.press("escape", cx);
        window.press("enter", cx);
    })
    .unwrap();
    wait_until(&view, cx, "the control characters", |view| screen_text(view).contains("^B^["));
    cx.update_window(window, |_, window, cx| {
        let view = view.read(cx);
        assert_eq!(view.pane_layout.sidebar_open, sidebar);
        assert!(view.terminal_pane.focus.is_focused(window));
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_shortcut_returns_to_the_composer_and_keeps_the_shell(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    type_line(window, "echo zxqj9", cx);
    wait_until(&view, cx, "the echo", shows_twice("zxqj9"));
    cx.update_window(window, |_, window, cx| {
        window.press("cmd-j", cx);
        window.render_frame(cx);
        assert!(window.try_find("terminal-grid").is_none());
        let composer = view.read(cx).composer_panel.composer.clone();
        assert!(composer.read(cx).focus_handle(cx).is_focused(window));
        window.press("cmd-j", cx);
        window.render_frame(cx);
        assert!(screen_text(view.read(cx)).contains("zxqj9"), "same shell, same screen");
    })
    .unwrap();
}

#[gpui_kit::test]
fn selecting_copying_and_pasting(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    view.update(cx, |view, _| {
        let tab = view.terminal_pane.tab.as_mut().unwrap();
        let _events = tab.screen.process(b"\x1b[2J\x1b[Halpha\r\nbravo\r\ncharlie");
    });
    cx.update_window(window, |_, window, cx| {
        let grid = view.read(cx).terminal_pane.grid.get().expect("painted");
        let cell = |row: f32, column: f32| {
            grid.bounds.origin + point(px((column + 0.5) * grid.char_width), px((row + 0.5) * grid.row_height))
        };
        // Both directions select the same span, ends included.
        for (from, to) in [(cell(0., 1.), cell(1., 3.)), (cell(1., 3.), cell(0., 1.))] {
            window.drag(from, to, cx);
            window.press("cmd-c", cx);
            let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap();
            assert_eq!(copied.replace(' ', ""), "lpha\nbrav");
        }
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("echo pas\x1bted\n".into()));
        window.press("cmd-v", cx);
    })
    .unwrap();
    wait_until(&view, cx, "the pasted command", shows_twice("pasted"));
}

#[gpui_kit::test]
fn the_shell_follows_the_pane_size(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    let before = view.read_with(cx, |view, _| view.terminal_pane.tab.as_ref().unwrap().grid_size());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.side_pane.maximized = true;
            cx.notify();
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let after = view.read_with(cx, |view, _| view.terminal_pane.tab.as_ref().unwrap().grid_size());
    assert!(after.cols > before.cols, "{before:?} -> {after:?}");
    let expected = format!("{} {}", after.rows, after.cols);
    type_line(window, "stty size", cx);
    wait_until(&view, cx, "the new size", move |view| screen_text(view).contains(&expected));
}

#[gpui_kit::test]
fn an_ended_shell_says_so_and_restarts(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    type_line(window, "exit", cx);
    wait_until(&view, cx, "the exit", |view| !view.terminal_pane.running());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find("terminal-ended").visible());
        window.click("terminal-start", cx);
        window.render_frame(cx);
        assert!(view.read(cx).terminal_pane.running());
        assert!(window.try_find("terminal-ended").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn closing_the_tab_or_changing_workspace_ends_the_shell(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.close_side_pane_tab(&SidePaneTab::Terminal, window, cx));
        assert!(view.read(cx).terminal_pane.tab.is_none());
        window.press("cmd-j", cx);
        assert!(view.read(cx).terminal_pane.tab.is_some());
    })
    .unwrap();
    let other = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| view.prepare_workspace(other.path(), cx));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).terminal_pane.tab.is_none());
        assert!(window.find("terminal-ended").visible(), "nothing starts by itself");
    })
    .unwrap();
}

/// Digits commit an approval, so one arriving mid-command must not take focus.
#[gpui_kit::test]
fn an_approval_does_not_take_focus_from_the_shell(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    let interaction = interaction_choices::tool_loop_interaction(None);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("session".into());
            view.event_tx.send(BackendEvent::Interaction(interaction)).unwrap();
            let _ = view.drain_events(window, cx);
            assert!(view.interaction_panel.interaction.is_some());
        });
        window.render_frame(cx);
        assert!(view.read(cx).terminal_pane.focus.is_focused(window));
    })
    .unwrap();
}

fn after_the_prompt_wait(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
}

/// Until a new shell has had time to run a slow profile.
fn after_the_startup_wait(cx: &mut TestAppContext) {
    after_the_prompt_wait(cx);
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
}

fn is_busy(view: &DesktopView) -> bool {
    view.terminal_pane.tab.as_ref().is_some_and(|item| item.is_busy())
}

/// The marker appears once: the prompt shows it and nothing ran it.
#[gpui_kit::test]
fn a_command_from_the_conversation_waits_for_return(cx: &mut TestAppContext) {
    let (window, view, dir) = open_terminal(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.type_in_terminal("  touch zxqj9\r\n\n", window, cx));
    })
    .unwrap();
    after_the_prompt_wait(cx);
    wait_until(&view, cx, "the typed command", |view| screen_text(view).contains("touch zxqj9"));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!dir.path().join("zxqj9").exists(), "only the user presses Return");
    cx.update_window(window, |_, window, cx| {
        assert!(view.read(cx).terminal_pane.focus.is_focused(window));
        window.press("enter", cx);
    })
    .unwrap();
    wait_until(&view, cx, "the command", |_| dir.path().join("zxqj9").exists());
}

#[gpui_kit::test]
fn an_app_command_runs_alone_even_after_a_half_typed_line(cx: &mut TestAppContext) {
    let (window, view, dir) = open_terminal(cx);
    type_line(window, "vtcode() { touch \"$@\"; }; echo ready", cx);
    wait_until(&view, cx, "the prompt", shows_twice("ready"));
    cx.update_window(window, |_, window, cx| {
        // The cursor ends up between `a` and `b`: both halves must go.
        for key in ["a", "b", "ctrl-b"] {
            window.press(key, cx);
        }
        view.update(cx, |view, cx| view.run_in_terminal("vtcode login zxqj9", window, cx));
    })
    .unwrap();
    after_the_prompt_wait(cx);
    wait_until(&view, cx, "the command", |_| dir.path().join("zxqj9").exists());
    assert!(dir.path().join("login").exists());
    assert!(!screen_text_of(&view, cx).contains("command not found"));
}

/// A provider name comes from settings that a repository can carry.
#[gpui_kit::test]
fn an_app_command_with_extra_words_is_only_typed(cx: &mut TestAppContext) {
    let (window, view, dir) = open_terminal(cx);
    type_line(window, "vtcode() { touch zxqj9; }; echo ready", cx);
    wait_until(&view, cx, "the prompt", shows_twice("ready"));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.run_in_terminal("vtcode login x --config zxqj9", window, cx));
    })
    .unwrap();
    after_the_prompt_wait(cx);
    wait_until(&view, cx, "the typed command", |view| screen_text(view).contains("login x --config"));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!dir.path().join("zxqj9").exists());
}

#[gpui_kit::test]
fn a_command_never_reaches_a_running_program(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    type_line(window, "cat", cx);
    type_line(window, "ready", cx);
    wait_until(&view, cx, "the copy from cat", shows_twice("ready"));
    wait_until(&view, cx, "the running program", is_busy);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.type_in_terminal("echo zxqj9", window, cx));
    })
    .unwrap();
    after_the_startup_wait(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("terminal-notice").role(), Some(gpui_kit::Role::Alert));
        window.press("a", cx);
        window.render_frame(cx);
        assert!(window.try_find("terminal-notice").is_none(), "the next key clears it");
    })
    .unwrap();
    assert!(!view.read_with(cx, |view, _| screen_text(view)).contains("zxqj9"));
}

#[gpui_kit::test]
fn the_busy_notice_goes_when_the_program_ends(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    type_line(window, "cat", cx);
    wait_until(&view, cx, "the running program", is_busy);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.type_in_terminal("echo zxqj9", window, cx));
    })
    .unwrap();
    after_the_startup_wait(cx);
    view.update(cx, |view, _| {
        assert!(view.terminal_pane.notice.is_some());
        view.terminal_pane.tab.as_ref().unwrap().input(vec![0x04]).unwrap();
    });
    wait_until(&view, cx, "the notice to go", |view| view.terminal_pane.notice.is_none());
    // Another notice is not about the program, so output leaves it alone.
    view.update(cx, |view, cx| {
        view.terminal_pane.notice = Some("other".to_owned());
        let _more = view.drain_terminal(cx);
        assert_eq!(view.terminal_pane.notice.as_deref(), Some("other"));
    });
}

/// A slow profile looks like a running program until the prompt appears.
#[gpui_kit::test]
fn a_command_waits_while_the_shell_is_starting(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    type_line(window, "cat", cx);
    wait_until(&view, cx, "the running program", is_busy);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.type_in_terminal("echo zxqj9", window, cx));
    })
    .unwrap();
    after_the_prompt_wait(cx);
    view.update(cx, |view, _| {
        assert!(view.terminal_pane.pending.is_some() && view.terminal_pane.notice.is_none());
        view.terminal_pane.tab.as_ref().unwrap().input(vec![0x04]).unwrap();
    });
    wait_until(&view, cx, "the typed command", |view| screen_text(view).contains("echo zxqj9"));
}

/// Without bracketed paste a tab would complete a file name.
#[gpui_kit::test]
fn a_command_with_a_tab_is_not_typed_as_keys(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.type_in_terminal("echo a\tzxqj9", window, cx));
    })
    .unwrap();
    after_the_startup_wait(cx);
    view.read_with(cx, |view, _| assert!(view.terminal_pane.notice.is_some()));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!screen_text_of(&view, cx).contains("zxqj9"));
}

#[gpui_kit::test]
fn several_lines_are_typed_only_where_line_breaks_do_not_run_them(cx: &mut TestAppContext) {
    let (window, view, dir) = open_terminal(cx);
    let hand_over = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.type_in_terminal("touch zxqj9\ntouch other", window, cx));
        })
        .unwrap();
        after_the_startup_wait(cx);
    };
    hand_over(cx);
    view.read_with(cx, |view, _| assert!(view.terminal_pane.notice.is_some()));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!dir.path().join("zxqj9").exists());
    // A shell that takes pastes as text gets both lines.
    type_line(window, "printf '\\033[?2004h'", cx);
    wait_until(&view, cx, "bracketed paste", |view| {
        view.terminal_pane.tab.as_ref().is_some_and(|tab| tab.screen.brackets_paste())
    });
    hand_over(cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.terminal_pane.notice, None);
        assert!(view.terminal_pane.pending.is_none());
    });
}

#[gpui_kit::test]
fn typing_or_pasting_first_drops_the_waiting_command(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    cx.update_window(window, |_, window, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("cd ".into()));
        for key in ["a", "cmd-v"] {
            view.update(cx, |view, cx| view.type_in_terminal("echo zxqj9", window, cx));
            assert!(view.read(cx).terminal_pane.pending.is_some());
            window.press(key, cx);
            assert!(view.read(cx).terminal_pane.pending.is_none(), "{key}");
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_command_starts_a_new_shell_after_the_last_one_ended(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    type_line(window, "exit", cx);
    wait_until(&view, cx, "the exit", |view| !view.terminal_pane.running());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.type_in_terminal("echo zxqj9", window, cx));
    })
    .unwrap();
    after_the_prompt_wait(cx);
    wait_until(&view, cx, "the typed command", |view| screen_text(view).contains("echo zxqj9"));
}

#[gpui_kit::test]
fn a_selection_joins_the_draft_and_is_not_sent(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    let secret = concat!("sk-", "test1234567890abcdef");
    type_line(window, &format!("echo {secret}"), cx);
    wait_until(&view, cx, "the echo", |view| screen_text(view).matches("sk-").count() >= 2);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.replace_composer_text("Why?", window, cx));
        window.press("cmd-shift-l", cx);
        view.update(cx, |view, _| assert!(view.terminal_pane.notice.is_some(), "nothing selected"));
        window.press("cmd-a", cx);
        window.press("cmd-shift-l", cx);
        window.render_frame(cx);
        let view = view.read(cx);
        let composer = view.composer_panel.composer.clone();
        let draft = composer.read(cx).value().to_string();
        assert!(draft.starts_with("Why?\n\n```text\n") && draft.trim_end().ends_with("```"), "{draft}");
        assert!(draft.contains("[REDACTED_SECRET]") && !draft.contains(secret), "{draft}");
        assert!(composer.read(cx).focus_handle(cx).is_focused(window));
        assert!(view.transcript.is_empty() && !view.running);
    })
    .unwrap();
}

/// The shortcut works anywhere, so what it does has to be in view.
#[gpui_kit::test]
fn adding_a_selection_shows_the_draft_or_the_reason(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    type_line(window, "echo zxqj9", cx);
    wait_until(&view, cx, "the echo", shows_twice("zxqj9"));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_side_pane_tab(SidePaneTab::Files, window, cx));
        window.render_frame(cx);
        window.press("cmd-shift-l", cx);
        window.render_frame(cx);
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Terminal));
        assert!(window.try_find("terminal-notice").is_some());
        window.press("cmd-a", cx);
        view.update(cx, |view, cx| view.toggle_settings(window, cx));
        window.render_frame(cx);
        window.press("cmd-shift-l", cx);
        let view = view.read(cx);
        assert_eq!(view.current_route(), Route::Workspace);
        let composer = view.composer_panel.composer.read(cx);
        assert!(composer.value().contains("zxqj9") && composer.focus_handle(cx).is_focused(window));
    })
    .unwrap();
}

/// The kit's own table has no English, so its keys would show as they are.
#[gpui_kit::test]
fn the_right_click_menu_acts_on_the_selection(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_terminal(cx);
    type_line(window, "echo zxqj9", cx);
    wait_until(&view, cx, "the echo", shows_twice("zxqj9"));
    cx.update_window(window, |_, window, cx| {
        window.press("cmd-a", cx);
        window.right_click("terminal-grid", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let items = window.within("popup-menu").elements();
        for label in ["Add selection to message", "Copy", "Paste", "Select All"] {
            assert!(items.iter().any(|item| item.label() == Some(label)), "{label}");
        }
        for key in ["down", "down", "enter"] {
            window.press(key, cx);
        }
        let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
        assert!(copied.contains("zxqj9"), "{copied:?}");
    })
    .unwrap();
}

/// Both Settings buttons hand over the shown command and leave Settings. The
/// commands never run here: the view closes before the prompt wait ends.
#[gpui_kit::test]
fn settings_run_buttons_use_the_terminal(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(dir.path().to_path_buf());
            view.handle_backend_event(
                BackendEvent::Response {
                    method: vtcode_desktop_protocol::method::CONFIG_DISCOVER.to_string(),
                    result: Some(json!({
                        "provider": "ollama",
                        "model": "gpt-oss:20b",
                        "authenticated": true,
                        "credentialSetupCommand": "vtcode login ollama",
                    })),
                    error: None,
                },
                cx,
            );
        });
        for (category, button, command) in [
            (SettingsTab::VtCode, "run-credential-command", "vtcode login ollama"),
            (SettingsTab::Connections, "continue-builtin-terminal", "vtcode"),
        ] {
            view.update(cx, |view, cx| view.toggle_settings(window, cx));
            window.render_frame(cx);
            select_settings_category(window, category, cx);
            window.render_frame(cx);
            if let Some(copy) = window.try_find("copy-credential-command") {
                assert_eq!(copy.label(), Some("Copy"));
            }
            window.click(button, cx);
            view.update(cx, |view, cx| {
                assert!(view.side_pane_shows(&SidePaneTab::Terminal), "{button} shows the terminal");
                let pending = view.terminal_pane.pending.as_ref().expect("waiting for the prompt");
                assert_eq!((pending.text.as_str(), pending.run), (command, true), "{button}");
                view.close_side_pane_tab(&SidePaneTab::Terminal, window, cx);
                assert!(view.terminal_pane.pending.is_none());
            });
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_transcript_command_goes_to_the_terminal_without_running(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (window, view) = open_desktop_sized(cx, 1280., 900.);
    let dir = tempfile::tempdir().unwrap();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.workspace = Some(dir.path().to_path_buf());
            let mut row = TranscriptItem::new("row".into(), "tool".into(), "Ran it".into(), "completed".into());
            row.command = Some("cargo check".into());
            view.transcript.push(row);
        });
        window.render_frame(cx);
        window.click("activity-group-row", cx);
        window.render_frame(cx);
        window.click("tool-row", cx);
        window.render_frame(cx);
        assert_eq!(window.find("terminal-tool-command-row").label(), Some("Type in terminal"));
        window.click("terminal-tool-command-row", cx);
        let pending = view.read(cx).terminal_pane.pending.as_ref().expect("waiting for the prompt");
        assert_eq!((pending.text.as_str(), pending.run), ("cargo check", false));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_bulk_close_asks_before_ending_a_running_program(cx: &mut TestAppContext) {
    use super::super::side_pane_state::CloseTabs;
    let (window, view, _dir) = open_terminal(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_side_pane_tab(SidePaneTab::Files, window, cx);
            assert!(!view.closing_interrupts_terminal(&SidePaneTab::Files, CloseTabs::Others), "an idle prompt");
            view.open_side_pane_tab(SidePaneTab::Terminal, window, cx);
        });
    })
    .unwrap();
    type_line(window, "cat", cx);
    wait_until(&view, cx, "the running program", is_busy);
    view.read_with(cx, |view, _| {
        assert!(view.closing_interrupts_terminal(&SidePaneTab::Files, CloseTabs::Others));
        assert!(view.closing_interrupts_terminal(&SidePaneTab::Files, CloseTabs::All));
        assert!(!view.closing_interrupts_terminal(&SidePaneTab::Terminal, CloseTabs::Others), "it stays open");
        assert!(!view.closing_interrupts_terminal(&SidePaneTab::Terminal, CloseTabs::This), "named by the user");
    });
}
