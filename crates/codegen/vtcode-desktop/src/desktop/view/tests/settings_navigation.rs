use super::*;

#[gpui_kit::test]
fn settings_navigation_selects_tabs_and_config_with_wrapping(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        for page in [
            "vtcode",
            "appearance",
            "storage",
            "computeruse",
            "configuration",
            "about",
        ] {
            assert!(window.try_find(format!("settings-nav-{page}")).is_some(), "{page} is missing from the navigation");
        }
        assert_eq!(window.find("settings-nav-configuration").label(), Some("Configuration"));

        // Pin the cycle start: Home selects the first tab (VT Code).
        window.press("home", cx);
        window.render_frame(cx);
        assert!(view.read(cx).current_route() == Route::Settings);
        assert!(!view.read(cx).config_page.config_page_open);
        assert!(window.try_find("vtcode-settings").is_some());

        // Backward wrap: VT Code (first) -> About (last).
        window.press("left", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).config_page.config_page_open);
        assert!(window.try_find("about-settings").is_some());
        assert!(window.try_find("vtcode-settings").is_none());

        // Forward wrap: About (last) -> VT Code (first).
        window.press("right", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).config_page.config_page_open);
        assert!(window.try_find("vtcode-settings").is_some());

        // Up and Down alias the movement and wrap at both ends.
        window.press("up", cx);
        window.render_frame(cx);
        assert!(window.try_find("about-settings").is_some());
        window.press("down", cx);
        window.render_frame(cx);
        assert!(window.try_find("vtcode-settings").is_some());

        // Cycling to storage renders its pane.
        for _ in 0..5 {
            window.press("down", cx);
            window.render_frame(cx);
        }
        assert!(!view.read(cx).config_page.config_page_open);
        assert!(window.try_find("storage-settings").is_some());

        // A click selects the page in the view, so the keyboard carries on
        // from the clicked page and not from the one shown before it.
        window.click("settings-nav-configuration", cx);
        window.render_frame(cx);
        assert!(view.read(cx).config_page.config_page_open);
        assert!(window.try_find("cli-config-page").is_some());
        assert_eq!(window.find("settings-nav-configuration").checked(), Some(true));
        assert_eq!(window.find("settings-nav-storage").checked(), Some(false));
        window.press("right", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).config_page.config_page_open);
        assert!(window.try_find("about-settings").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn settings_toggle_reaches_the_open_page_from_the_keyboard(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.toggle_settings(window, cx));
        window.render_frame(cx);
        assert!(view.read(cx).current_route() == Route::Settings);
        // The fullscreen page covers the toolbar, so the toggle path while
        // open is the keyboard binding (reachable now that no sheet layer
        // sits between the page and the body actions).
        window.press("cmd-,", cx);
        window.render_frame(cx);
        assert!(view.read(cx).current_route() != Route::Settings);
        window.press("cmd-,", cx);
        window.render_frame(cx);
        assert!(view.read(cx).current_route() == Route::Settings);
    })
    .unwrap();
}

/// Headings and the rule before About take places of their own in the scroller,
/// so the reveal has to count them: End in a short window brings About fully
/// into view, and Home brings the first page back.
#[gpui_kit::test]
fn keyboard_selection_reveals_its_row_in_a_short_window(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1100., 340.);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        let hidden = |window: &gpui_kit::Window, id: &'static str| {
            let list = window.find("settings-nav-list").bounds();
            window.try_find(id).is_none_or(|row| {
                row.bounds().top() < list.top() - px(1.) || row.bounds().bottom() > list.bottom() + px(1.)
            })
        };
        assert!(hidden(window, "settings-nav-about"), "the window must be too short for this to prove anything");
        for (key, id) in [
            ("end", "settings-nav-about"),
            ("home", "settings-nav-vtcode"),
            ("up", "settings-nav-about"),
        ] {
            window.press(key, cx);
            window.render_frame(cx);
            window.render_frame(cx);
            assert!(!hidden(window, id), "{key} must reveal {id}");
        }
        // The page above the last one proves the count is exact, not clamped.
        window.press("home", cx);
        for _ in 0..7 {
            window.press("down", cx);
        }
        window.render_frame(cx);
        window.render_frame(cx);
        assert!(!hidden(window, "settings-nav-computeruse"), "an inner page is revealed too");
    })
    .unwrap();
}

/// Pages share one scroller, so a page must not open at the depth the last one
/// was left at. Redrawing the same page keeps the reader's place.
#[gpui_kit::test]
fn a_new_settings_page_opens_at_its_top(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1280., 420.);
    cx.update(|cx| cx.set_reduce_motion(true));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        let offset = |cx: &gpui_kit::App| view.read(cx).settings_page.settings_scroll.offset().y;
        scroll_settings_by(window, px(-150.), cx);
        window.render_frame(cx);
        window.render_frame(cx);
        assert_eq!(offset(cx), px(-150.), "the same page keeps its place");

        window.click("settings-nav-vtcode", cx);
        window.render_frame(cx);
        assert_eq!(offset(cx), px(0.), "a tab opens at its top");

        scroll_settings_by(window, px(-90.), cx);
        window.render_frame(cx);
        assert_eq!(offset(cx), px(-90.));
        window.press("end", cx);
        window.press("left", cx);
        window.render_frame(cx);
        assert!(view.read(cx).config_page.config_page_open);
        assert_eq!(offset(cx), px(0.), "so does Configuration");
    })
    .unwrap();
}
