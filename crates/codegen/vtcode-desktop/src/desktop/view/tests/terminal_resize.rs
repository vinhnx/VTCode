use super::*;

#[gpui_kit::test]
fn terminal_keyboard_resize_adjusts_height_and_grid(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| {
        view.prepare_workspace(dir.path(), cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleTerminal), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let before = cx.update(|cx| view.read(cx).terminal_panel.terminal_panel_height);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.terminal_panel.terminal_resize_focus.focus(window, cx);
        });
        window.press("up", cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(view.read(cx).terminal_panel.terminal_panel_height, before + 10.0);
    });
    view.update(cx, |view, cx| {
        assert!(view.pump_terminal_once(view.terminal_panel.terminal_pump_generation, cx));
        let expected =
            terminal_content_rows(view.terminal_panel.terminal_panel_height, view.terminal_panel.terminal_font_size)
                .unwrap();
        assert_eq!(view.terminal_panel.terminal.as_ref().unwrap().grid_size().rows, expected);
    });
    // Rendered pixels must track the preference, not a fixed constant.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let laid_out = window.find("terminal-panel").bounds().size.height.as_f32();
        assert_eq!(laid_out, view.read(cx).terminal_panel.terminal_panel_height);
    })
    .unwrap();
}

#[gpui_kit::test]
fn terminal_keyboard_resize_adjusts_side_width_with_sign(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| {
        view.prepare_workspace(dir.path(), cx);
        view.set_terminal_position(crate::desktop::preferences::TerminalPosition::Left, cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleTerminal), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.terminal_panel.terminal_resize_focus.focus(window, cx);
        });
        window.press("right", cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(view.read(cx).terminal_panel.terminal_panel_width, 370.0);
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.set_terminal_position(crate::desktop::preferences::TerminalPosition::Right, cx);
            view.terminal_panel.terminal_resize_focus.focus(window, cx);
        });
        window.press("left", cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(view.read(cx).terminal_panel.terminal_panel_width, 380.0);
    });
}

#[gpui_kit::test]
fn terminal_drag_resizes_side_panel_width(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| {
        view.prepare_workspace(dir.path(), cx);
        view.set_terminal_position(crate::desktop::preferences::TerminalPosition::Left, cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleTerminal), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let before = cx.update(|cx| view.read(cx).terminal_panel.terminal_panel_width);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let start = window.find("terminal-resize-left").bounds().center();
        window.drag(start, point(start.x + px(60.), start.y), cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(view.read(cx).terminal_panel.terminal_panel_width - before, 60.0);
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.set_terminal_position(crate::desktop::preferences::TerminalPosition::Right, cx);
        });
        window.render_frame(cx);
        let start = window.find("terminal-resize-right").bounds().center();
        window.drag(start, point(start.x - px(60.), start.y), cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(view.read(cx).terminal_panel.terminal_panel_width - before, 120.0);
    });
}

#[gpui_kit::test]
fn terminal_pump_syncs_rows_to_measured_height(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| {
        view.prepare_workspace(dir.path(), cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleTerminal), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let rows_before = cx.update(|cx| view.read(cx).terminal_panel.terminal.as_ref().unwrap().grid_size().rows);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.terminal_panel.terminal_resize_focus.focus(window, cx);
        });
        window.press("up", cx);
        window.press("up", cx);
        window.press("up", cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    view.update(cx, |view, cx| {
        assert!(view.pump_terminal_once(view.terminal_panel.terminal_pump_generation, cx));
        let measured = view.terminal_panel.terminal_grid_bounds.get().unwrap().size.height.as_f32();
        let expected =
            terminal_rows_for_height(measured, terminal_row_height(view.terminal_panel.terminal_font_size)).unwrap();
        assert_eq!(view.terminal_panel.terminal.as_ref().unwrap().grid_size().rows, expected);
        // +30px must actually move the row count, or the sync is a no-op.
        assert_eq!(view.terminal_panel.terminal_panel_height, 270.0);
        assert!(expected > rows_before, "measured sync must add rows: {rows_before} -> {expected}");
    });
}

#[gpui_kit::test]
fn terminal_grid_follows_terminal_font_size_without_resizing_code_font(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| {
        view.prepare_workspace(dir.path(), cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleTerminal), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let rows_before = cx.update(|cx| view.read(cx).terminal_panel.terminal.as_ref().unwrap().grid_size().rows);
    view.update(cx, |view, cx| {
        // Code font changes must not leak into the embedded terminal.
        view.preferences.code_font_size = Some(20);
        view.apply_typography(cx);
        assert_eq!(cx.theme().mono_font_size, px(20.));
        assert_eq!(
            view.terminal_panel.terminal_font_size,
            px(f32::from(crate::desktop::preferences::DEFAULT_TERMINAL_FONT_SIZE))
        );

        // The dedicated override, however, must resize the terminal grid.
        view.preferences.set_terminal_font_size(28);
        view.apply_typography(cx);
        assert_eq!(view.terminal_panel.terminal_font_size, px(28.));
        assert_eq!(cx.theme().mono_font_size, px(20.));
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    view.update(cx, |view, cx| {
        assert!(view.pump_terminal_once(view.terminal_panel.terminal_pump_generation, cx));
        let rows_after = view.terminal_panel.terminal.as_ref().unwrap().grid_size().rows;
        assert!(rows_after < rows_before, "bigger terminal font must shrink the grid: {rows_before} -> {rows_after}");
    });
}

#[gpui_kit::test]
fn terminal_pump_syncs_columns_to_laid_out_width(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| {
        view.prepare_workspace(dir.path(), cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleTerminal), cx);
    })
    .unwrap();
    cx.run_until_parked();
    // No spawn-default assert here: the retained pump loop may already have
    // synced columns during settle. The pump below makes it deterministic.
    let laid_out = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find(("terminal-row", 0usize)).bounds().size.width.as_f32()
        })
        .unwrap();
    view.update(cx, |view, cx| {
        assert!(view.pump_terminal_once(view.terminal_panel.terminal_pump_generation, cx));
        let char_width = view.terminal_panel.terminal_font_size.as_f32() * 0.6;
        let expected = terminal_cols_for_width(laid_out, char_width).unwrap();
        let cols = view.terminal_panel.terminal.as_ref().unwrap().grid_size().cols;
        assert_ne!(cols, 80, "pump must leave the spawn default");
        assert_eq!(cols, expected);
    });
}

#[gpui_kit::test]
fn terminal_measured_row_matches_laid_out_height(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| {
        view.prepare_workspace(dir.path(), cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleTerminal), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let laid_out = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find(("terminal-row", 0usize)).bounds().size.height.as_f32()
        })
        .unwrap();
    let measured = cx.update(|cx| terminal_row_height(view.read(cx).terminal_panel.terminal_font_size));
    assert_eq!(laid_out, measured);
}

#[gpui_kit::test]
fn terminal_drag_resizes_panel_height(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| {
        view.prepare_workspace(dir.path(), cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleTerminal), cx);
    })
    .unwrap();
    cx.run_until_parked();
    let before = cx.update(|cx| view.read(cx).terminal_panel.terminal_panel_height);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let start = window.find("terminal-resize").bounds().center();
        window.drag(start, point(start.x, start.y - px(60.)), cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert_eq!(view.read(cx).terminal_panel.terminal_panel_height - before, 60.0);
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let laid_out = window.find("terminal-panel").bounds().size.height.as_f32();
        assert_eq!(laid_out, view.read(cx).terminal_panel.terminal_panel_height);
    })
    .unwrap();
}

#[gpui_kit::test]
fn terminal_keyboard_resize_clamps_at_bounds(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let dir = tempfile::tempdir().unwrap();
    view.update(cx, |view, cx| {
        view.prepare_workspace(dir.path(), cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleTerminal), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.terminal_panel.terminal_resize_focus.focus(window, cx);
        });
        for _ in 0..6 {
            window.press("shift-down", cx);
        }
    })
    .unwrap();
    cx.update(|cx| {
        let height = view.read(cx).terminal_panel.terminal_panel_height;
        assert!(
            (height - crate::desktop::preferences::MIN_TERMINAL_PANEL_HEIGHT).abs() < 0.001,
            "clamps at minimum: {height}"
        );
    });
    cx.update_window(window, |_, window, cx| {
        for _ in 0..12 {
            window.press("shift-up", cx);
        }
    })
    .unwrap();
    cx.update(|cx| {
        let height = view.read(cx).terminal_panel.terminal_panel_height;
        assert!(
            (height - crate::desktop::preferences::MAX_TERMINAL_PANEL_HEIGHT).abs() < 0.001,
            "clamps at maximum: {height}"
        );
    });
}
