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
        view.update(cx, |view, cx| view.close_side_pane_tab(SidePaneTab::Terminal, window, cx));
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
