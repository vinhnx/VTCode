use super::*;

fn press_keys(window: AnyWindowHandle, keys: &[&str], cx: &mut TestAppContext) {
    cx.update_window(window, |_, window, cx| {
        for key in keys {
            window.press(key, cx);
        }
    })
    .unwrap();
}

fn grid_text(view: &DesktopView) -> String {
    view.terminal_panel
        .terminal
        .as_ref()
        .unwrap()
        .screen
        .grid()
        .display_iter()
        .map(|cell| cell.square.c())
        .collect()
}

/// Pump until the grid shows `marker` `count` times (login shells source
/// profiles; wait generously, assert fast), then settle a frame. Typed input
/// echoes, so executed output needs a count of two to prove the shell ran it.
fn pump_until_grid_count(
    window: AnyWindowHandle,
    view: &Entity<DesktopView>,
    marker: &str,
    count: usize,
    cx: &mut TestAppContext,
) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (found, text) = view.update(cx, |view, cx| {
            assert!(view.pump_terminal_once(view.terminal_panel.terminal_pump_generation, cx));
            let text = grid_text(view);
            (text.match_indices(marker).count() >= count, text)
        });
        if found {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "grid never showed {marker} {count}x; grid was {text:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn terminal_typing_executes_in_shell(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_workspace_terminal(cx);
    press_keys(window, &["e", "c", "h", "o", "space", "z", "x", "q", "j", "9", "enter"], cx);
    pump_until_grid_count(window, &view, "zxqj9", 2, cx);
}

#[gpui_kit::test]
fn terminal_backspace_erases_before_execute(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_workspace_terminal(cx);
    press_keys(
        window,
        &[
            "e",
            "c",
            "h",
            "o",
            "space",
            "z",
            "x",
            "q",
            "X",
            "backspace",
            "j",
            "9",
            "enter",
        ],
        cx,
    );
    pump_until_grid_count(window, &view, "zxqj9", 1, cx);
    view.update(cx, |view, _| {
        assert!(!grid_text(view).contains("zxqXqj9"), "X must be erased, not executed");
    });
}

#[gpui_kit::test]
fn terminal_ctrl_c_interrupts_foreground_job(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_workspace_terminal(cx);
    // Byte order, not timing: the shell forks sleep, then reads ETX while it
    // runs. If the interrupt failed, the echo below would queue behind the
    // 30s sleep and the pump below would time out instead of passing.
    press_keys(window, &["s", "l", "e", "e", "p", "space", "3", "0", "enter"], cx);
    press_keys(window, &["ctrl-c"], cx);
    press_keys(window, &["e", "c", "h", "o", "space", "z", "x", "q", "j", "9", "enter"], cx);
    pump_until_grid_count(window, &view, "zxqj9", 2, cx);
}

#[gpui_kit::test]
fn terminal_cmd_v_pastes_clipboard(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_workspace_terminal(cx);
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("PASTE_ME".to_string())));
    cx.update_window(window, |_, window, cx| {
        window.press("cmd-v", cx);
    })
    .unwrap();
    pump_until_grid_count(window, &view, "PASTE_ME", 1, cx);
}

#[gpui_kit::test]
fn terminal_select_all_and_copy_round_trips_viewport_text(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_workspace_terminal(cx);
    press_keys(window, &["e", "c", "h", "o", "space", "c", "o", "p", "y", "m", "e", "enter"], cx);
    pump_until_grid_count(window, &view, "copyme", 2, cx);
    cx.update_window(window, |_, window, cx| {
        window.press("cmd-a", cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.press("cmd-c", cx);
    })
    .unwrap();
    cx.update(|cx| {
        let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap();
        assert!(copied.contains("copyme"), "{copied:?}");
    });
    view.update(cx, |view, _| {
        assert!(view.terminal_panel.terminal.as_ref().unwrap().selected_text().is_some(), "copy keeps the selection");
    });
}

#[gpui_kit::test]
fn terminal_escape_clears_selection(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_workspace_terminal(cx);
    press_keys(window, &["e", "c", "h", "o", "space", "s", "e", "l", "x", "enter"], cx);
    pump_until_grid_count(window, &view, "selx", 2, cx);
    cx.update_window(window, |_, window, cx| {
        window.press("cmd-a", cx);
    })
    .unwrap();
    view.update(cx, |view, _| {
        assert!(view.terminal_panel.terminal.as_ref().unwrap().selected_text().is_some());
    });
    cx.update_window(window, |_, window, cx| {
        window.press("escape", cx);
    })
    .unwrap();
    view.update(cx, |view, _| {
        assert!(view.terminal_panel.terminal.as_ref().unwrap().selected_text().is_none());
    });
}

#[gpui_kit::test]
fn terminal_escape_reaches_shell_without_selection(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_workspace_terminal(cx);
    press_keys(window, &["e", "c", "h", "o", "space", "r", "d", "y", "enter"], cx);
    pump_until_grid_count(window, &view, "rdy", 2, cx);
    // `command` bypasses user aliases/functions (a `cat=bat` alias turns
    // `cat -v` into a clap error and the escape never reaches a reader).
    press_keys(
        window,
        &[
            "c", "o", "m", "m", "a", "n", "d", "space", "c", "a", "t", "space", "-", "v", "enter",
        ],
        cx,
    );
    // Let the fork land: an escape pressed while zsh still holds the line
    // is swallowed by line editing instead of reaching cat.
    std::thread::sleep(Duration::from_millis(500));
    press_keys(window, &["escape"], cx);
    pump_until_grid_count(window, &view, "^[", 1, cx);
}

#[gpui_kit::test]
fn terminal_focused_history_chords_yield_to_shell(cx: &mut TestAppContext) {
    use super::super::PaletteKind;

    // Workspace-backed so the terminal panel (and its focus node) is really
    // rendered; focusing the handle of a hidden panel would not exercise the
    // dispatch path production uses.
    let (window, view, _dir) = open_workspace_terminal(cx);
    cx.update_window(window, |_, window, cx| {
        let terminal_focus = view.read(cx).terminal_panel.terminal_focus.clone();
        window.focus(&terminal_focus, cx);
        assert!(terminal_focus.is_focused(window));
        window.press("ctrl-s", cx);
        window.press("ctrl-r", cx);
    })
    .unwrap();
    view.update(cx, |view, _| {
        assert!(view.palette_panel.palette.is_none(), "ctrl-s/ctrl-r with terminal focus must not open history");
    });
    // Control: the same chords keep opening history from the composer, so the
    // gate is focus-dependent rather than a blanket disable.
    cx.update_window(window, |_, window, cx| {
        let composer_focus = view.read(cx).composer_panel.composer.read(cx).focus_handle(cx);
        window.focus(&composer_focus, cx);
        window.press("ctrl-s", cx);
    })
    .unwrap();
    view.update(cx, |view, _| {
        assert!(view.palette_panel.palette.is_some());
        assert!(matches!(view.palette_panel.palette_kind, PaletteKind::PromptHistory));
    });
}

#[gpui_kit::test]
fn terminal_ctrl_g_reaches_shell(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_workspace_terminal(cx);
    press_keys(window, &["e", "c", "h", "o", "space", "r", "d", "y", "enter"], cx);
    pump_until_grid_count(window, &view, "rdy", 2, cx);
    press_keys(
        window,
        &[
            "c", "o", "m", "m", "a", "n", "d", "space", "c", "a", "t", "space", "-", "v", "enter",
        ],
        cx,
    );
    std::thread::sleep(Duration::from_millis(500));
    press_keys(window, &["ctrl-g"], cx);
    pump_until_grid_count(window, &view, "^G", 1, cx);
}

#[gpui_kit::test]
fn terminal_ctrl_r_reaches_shell_instead_of_opening_history(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_workspace_terminal(cx);
    press_keys(window, &["e", "c", "h", "o", "space", "r", "d", "y", "enter"], cx);
    pump_until_grid_count(window, &view, "rdy", 2, cx);
    press_keys(
        window,
        &[
            "c", "o", "m", "m", "a", "n", "d", "space", "c", "a", "t", "space", "-", "v", "enter",
        ],
        cx,
    );
    std::thread::sleep(Duration::from_millis(500));
    press_keys(window, &["ctrl-r"], cx);
    pump_until_grid_count(window, &view, "^R", 1, cx);
    view.update(cx, |view, _| {
        assert!(view.palette_panel.palette.is_none(), "ctrl-r with terminal focus must not open history");
    });
}

#[gpui_kit::test]
fn terminal_alt_up_reaches_shell(cx: &mut TestAppContext) {
    let (window, view, _dir) = open_workspace_terminal(cx);
    press_keys(window, &["e", "c", "h", "o", "space", "r", "d", "y", "enter"], cx);
    pump_until_grid_count(window, &view, "rdy", 2, cx);
    // A fixed sleep raced slow login shells: keys sent while the line editor
    // or a preexec hook still owned the tty never reached `cat`. The marker
    // prints after the shell has finished that setup and is running the line,
    // so input queued from then on is read by `cat`.
    press_keys(
        window,
        &[
            "e", "c", "h", "o", "space", "c", "a", "t", "o", "k", ";", "space", "c", "o", "m", "m", "a", "n", "d",
            "space", "c", "a", "t", "space", "-", "v", "enter",
        ],
        cx,
    );
    pump_until_grid_count(window, &view, "catok", 2, cx);
    press_keys(window, &["alt-up"], cx);
    pump_until_grid_count(window, &view, "^[[A", 1, cx);
}
