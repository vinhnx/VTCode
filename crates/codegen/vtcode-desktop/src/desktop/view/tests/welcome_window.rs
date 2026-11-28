//! Welcome surface layout and window maximize/full-screen chrome.

use super::*;

#[gpui_kit::test]
fn welcome_signature_is_one_compact_row_on_the_composer_spine(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = false;
            view.inspector.inspector_open = false;
            view.workspace = Some(PathBuf::from("/projects/vtcode"));
            view.welcome_period = WelcomePeriod::Afternoon;
        });
        window.render_frame(cx);

        let signature = window.find("welcome-signature").bounds();
        let mark = window.find("welcome-brand-mark").bounds();
        let divider = window.find("welcome-signature-divider").bounds();
        let heading = window.find("welcome-prompt").bounds();
        let workspace = window.find("welcome-workspace").bounds();
        let composer = window.find("message-composer-frame").bounds();

        // One row: V, hairline, greeting share a single center line, in that
        // reading order — not merely overlapping vertical ranges.
        assert!((mark.center().y - divider.center().y).abs() <= px(1.));
        assert!((mark.center().y - heading.center().y).abs() <= px(1.));
        assert!(mark.right() <= divider.left() && divider.right() <= heading.left());
        assert_eq!(divider.size.width, px(1.), "the signature separator is a 1px hairline");
        assert!(
            mark.left() >= composer.left() && heading.right() <= composer.right(),
            "the signature stays inside the composer column: mark={mark:?} heading={heading:?} composer={composer:?}"
        );
        assert_eq!(signature.origin.x, mark.origin.x);

        // The workspace context and composer keep their original placement
        // below the signature; the compact row does not move the draft.
        assert!(workspace.top() >= heading.bottom());
        assert!(composer.top() >= workspace.bottom());
        assert_eq!(window.find("welcome-prompt").label(), Some("Good afternoon!"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn welcome_workspace_chip_insets_content_and_does_not_move_on_hover(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.workspace = Some(PathBuf::from("/projects/vtcode"));
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let chip = window.find("welcome-workspace").bounds();
        let label = window.find("welcome-workspace-label").bounds();
        let chevron = window.find("welcome-workspace-chevron").bounds();

        // The ghost hover fill paints the button bounds: the name and caret
        // must sit inside that pill, not flush against either edge, and the
        // insets have to match or the pill still reads as lopsided.
        let leading = label.left() - chip.left();
        let trailing = chip.right() - chevron.right();
        assert!(leading >= px(6.), "label hugs the chip edge: chip={chip:?} label={label:?}");
        assert!(trailing >= px(6.), "caret hugs the chip edge: chip={chip:?} chevron={chevron:?}");
        assert!(
            (leading - trailing).abs() <= px(1.),
            "chip content is lopsided: leading={leading:?} trailing={trailing:?}"
        );
        assert!(label.right() <= chevron.left(), "name and caret must not overlap");
        assert!((label.center().y - chip.center().y).abs() <= px(2.), "name must stay on the chip center line");
        assert!((chevron.center().y - chip.center().y).abs() <= px(2.), "caret must stay on the chip center line");

        window.hover("welcome-workspace", cx);
        window.render_frame(cx);
        assert_eq!(window.find("welcome-workspace").bounds(), chip, "hover must not reflow the chip");
        assert_eq!(
            window.find("welcome-workspace-label").bounds(),
            label,
            "hover must not shift the name inside the chip"
        );
        assert_eq!(
            window.find("welcome-workspace-chevron").bounds(),
            chevron,
            "hover must not shift the caret inside the chip"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn welcome_keeps_a_long_workspace_name_action_within_the_composer_column(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 600., 700.);
    let workspace_name = "A workspace with a deliberately long name for responsive welcome typography".repeat(3);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = false;
            view.inspector.inspector_open = false;
            view.welcome_period = WelcomePeriod::Afternoon;
            view.workspace = Some(PathBuf::from("/projects").join(&workspace_name));
        });
        window.render_frame(cx);
        let composer = window.find("message-composer-frame").bounds();
        let link = window.find("welcome-workspace");
        assert_eq!(link.role(), Some(gpui_kit::Role::Button));
        assert_eq!(link.label(), Some(format!("Change workspace, current: {workspace_name}").as_str()));
        assert!(
            link.bounds().left() >= composer.left() && link.bounds().right() <= composer.right(),
            "link {:?} vs composer {:?}",
            link.bounds(),
            composer
        );
        let heading = window.find("welcome-prompt");
        assert_eq!(heading.role(), Some(gpui_kit::Role::Heading));
        assert_eq!(heading.label(), Some("Good afternoon!"));
        assert!(heading.bounds().bottom() <= link.bounds().top());

        window.click("welcome-workspace", cx);
        window.render_frame(cx);
        assert!(window.try_find("open-workspace-folder").is_some(), "the chip opens the shared picker");
        window.click("open-workspace-folder", cx);
        assert!(view.read(cx).workspace_selection.workspace_picker_open);
        window.render_frame(cx);
        assert_eq!(window.find("welcome-workspace").disabled(), Some(true));
    })
    .unwrap();

    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.directories);
        None
    });
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        assert!(!view.read(cx).workspace_selection.workspace_picker_open);
        view.update(cx, |view, _| view.workspace = None);
        window.render_frame(cx);
        assert!(window.try_find("welcome-workspace").is_none());
        assert_eq!(window.find("welcome-prompt").label(), Some("Good afternoon!"));
        // With the sidebar collapsed, the window shortcut still opens the picker.
        window.press("cmd-o", cx);
        assert!(view.read(cx).workspace_selection.workspace_picker_open);
    })
    .unwrap();
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn window_maximized_state_persists_on_bounds_changes(cx: &mut TestAppContext) {
    let preferences_path = isolate_preferences();
    let (window, view) = open_desktop_sized_with_preferences_path(cx, 1280., 900., preferences_path.clone(), true);
    // Seed the file so the no-write check compares bytes: any save rewrites in pretty form.
    std::fs::write(&preferences_path, "{\"windowMaximized\":false}").expect("seed preferences file");
    view.update(cx, |view, _| {
        view.preferences.set_window_maximized(false);
    });
    cx.update_window(window, |_, window, cx| window.bounds_changed(cx)).unwrap();
    let seeded = std::fs::read_to_string(&preferences_path).expect("seeded file remains readable");
    assert_eq!(seeded, "{\"windowMaximized\":false}", "unchanged zoomed state must not rewrite preferences");
    // Headless windows report windowed, so flipping from maximized persists the change to disk.
    view.update(cx, |view, _| {
        view.preferences.set_window_maximized(true);
    });
    cx.update_window(window, |_, window, cx| window.bounds_changed(cx)).unwrap();
    let saved = std::fs::read_to_string(&preferences_path).expect("maximized flip is persisted");
    assert!(saved.contains("\"windowMaximized\": false"), "unexpected preferences content: {saved}");
    cx.update(|cx| {
        assert!(!view.read(cx).preferences.window_maximized());
    });
}

#[gpui_kit::test]
fn full_screen_toggle_flips_state_and_keeps_launch_bounds(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.preferences.set_window_maximized(true);
    });
    // Enter full screen through the dispatched action: the same route the
    // View menu item and the ctrl-cmd-f binding take in production.
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleFullScreen), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, _| {
        assert!(window.is_fullscreen(), "ToggleFullScreen dispatch must enter full screen");
    })
    .unwrap();
    // The bounds observer runs during full-screen transitions: the guard must
    // skip persistence so leaving full screen cannot clobber the launch state.
    cx.update_window(window, |_, window, cx| window.bounds_changed(cx)).unwrap();
    cx.update(|cx| {
        assert!(view.read(cx).preferences.window_maximized(), "full screen must not persist as the launch state");
    });
    // Leaving full screen resumes the windowed state and persistence.
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleFullScreen), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, _| {
        assert!(!window.is_fullscreen(), "second ToggleFullScreen dispatch must exit full screen");
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.bounds_changed(cx)).unwrap();
    cx.update(|cx| {
        assert!(!view.read(cx).preferences.window_maximized(), "windowed state after full screen must persist again");
    });
}

#[gpui_kit::test]
fn full_screen_hugs_the_panes_to_the_toolbar(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    // Zen spans edge to edge by design, so measure the windowed pane rhythm:
    // zen is the default and must be off for this comparison.
    view.update(cx, |view, cx| {
        view.pane_layout.zen_mode = false;
        cx.notify();
    });
    let pane_top = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("workspace-surface").bounds().origin.y
        })
        .unwrap()
    };
    let windowed_top = pane_top(cx);
    let back_x = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("navigate-back").bounds().origin.x
        })
        .unwrap()
    };
    let windowed_back_x = back_x(cx);
    // Enter full screen: the deferred dispatch must settle before re-rendering,
    // and the headless platform needs an explicit notify to run the new layout.
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleFullScreen), cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |_, cx| cx.notify());
    let fullscreen_top = pane_top(cx);
    assert!(
        windowed_top - fullscreen_top == px(12.),
        "full screen must collapse the pane-root top padding (windowed {windowed_top}, fullscreen {fullscreen_top})"
    );
    // The hidden traffic lights free the leading cluster too: the nav arrows
    // hug the window edge instead of keeping their light-clearance offset.
    let fullscreen_back_x = back_x(cx);
    assert!(
        windowed_back_x >= px(80.) && windowed_back_x - fullscreen_back_x >= px(48.),
        "full screen must collapse the toolbar light clearance (windowed {windowed_back_x}, fullscreen {fullscreen_back_x})"
    );
    // HIG: the View item reads Exit Full Screen while full screen is active.
    // The headless platform fires bounds observers only on an explicit
    // bounds-changed call (real macOS fires them on the transition itself).
    cx.update_window(window, |_, window, cx| window.bounds_changed(cx)).unwrap();
    cx.update(|cx| {
        assert!(view.read(cx).menus_show_exit_full_screen, "menu labels must track full-screen state");
    });
    // Exiting restores the windowed rhythm exactly.
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::ToggleFullScreen), cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |_, cx| cx.notify());
    assert_eq!(pane_top(cx), windowed_top, "exiting full screen must restore the pane rhythm");
    assert_eq!(back_x(cx), windowed_back_x, "exiting full screen must restore the leading cluster");
    cx.update_window(window, |_, window, cx| window.bounds_changed(cx)).unwrap();
    cx.update(|cx| {
        assert!(!view.read(cx).menus_show_exit_full_screen, "exiting must restore the Enter Full Screen label");
    });
}
