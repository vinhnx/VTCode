//! Welcome surface layout and window maximize/full-screen chrome.

use super::*;

#[gpui_kit::test]
fn welcome_stacks_the_mark_question_and_project_on_the_composer_spine(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = false;
            view.workspace = Some(PathBuf::from("/projects/vtcode"));
        });
        window.render_frame(cx);

        let signature = window.find("welcome-signature").bounds();
        let mark = window.find("welcome-brand-mark").bounds();
        let heading = window.find("welcome-prompt").bounds();
        let workspace = window.find("welcome-workspace").bounds();
        let composer = window.find("message-composer-frame").bounds();

        for (name, left) in [
            ("signature", signature.left()),
            ("mark", mark.left()),
            ("heading", heading.left()),
        ] {
            assert!((left - composer.left()).abs() <= px(1.), "{name} leaves the composer spine: {left:?}");
        }
        assert!(heading.right() <= composer.right() + px(1.));

        // Reading order runs down into the draft.
        assert!(heading.top() >= mark.bottom());
        assert!(workspace.top() >= heading.bottom());
        assert!(composer.top() >= workspace.bottom());
        assert_eq!(window.find("welcome-prompt").label(), Some("What are we building?"));

        // The composer keeps the bottom edge.
        let below = window.viewport_size().height - composer.bottom();
        assert!(below <= px(40.), "the composer leaves the bottom edge: {below:?}");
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
        assert_eq!(heading.label(), Some("What are we building?"));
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
        assert_eq!(window.find("welcome-prompt").label(), Some("What are we building?"));
        // With the sidebar collapsed, the window shortcut still opens the picker.
        window.press("cmd-o", cx);
        assert!(view.read(cx).workspace_selection.workspace_picker_open);
    })
    .unwrap();
    cx.simulate_path_prompt_response(|_| None);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn full_screen_toggle_flips_state(cx: &mut TestAppContext) {
    let (window, _view) = open_desktop(cx);
    // The dispatched action is the route the View menu item and the ctrl-cmd-f
    // binding take in production.
    for expected in [true, false] {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_action(Box::new(super::super::ToggleFullScreen), cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, _| assert_eq!(window.is_fullscreen(), expected))
            .unwrap();
    }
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
    assert_eq!(windowed_top, fullscreen_top, "the canvas meets the toolbar hairline in both window modes");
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

#[gpui_kit::test]
fn start_screen_without_a_folder_offers_one_and_promises_no_loading(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = false;
            view.workspace = None;
            view.configuration = None;
        });
        window.render_frame(cx);
        let choose = window.find("welcome-choose-folder");
        assert_eq!(choose.role(), Some(gpui_kit::Role::Button));
        assert_ne!(choose.disabled(), Some(true));
        let heading = window.find("welcome-prompt").bounds();
        assert!((choose.bounds().left() - heading.left()).abs() <= px(1.));
        for pill in ["composer-mode", "composer-effort"] {
            assert!(window.try_find(pill).is_none(), "{pill} waits for a value that never comes");
        }
        window.click("welcome-choose-folder", cx);
        assert!(view.read(cx).workspace_selection.workspace_picker_open);
    })
    .unwrap();
}
