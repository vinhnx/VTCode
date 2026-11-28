//! Zen floating chrome: a compact top-right action band whose toggle never jumps.

use super::*;
use crate::desktop::view::InspectorTab;

#[gpui_kit::test]
fn zen_floating_chrome_keeps_the_toggle_slot_and_exposes_navigation(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    // Zen hides the navigation rail, which resizes the center column. Keep
    // navigation hidden here so the comparison isolates the chrome anchoring
    // from that separate column-width change.
    view.update(cx, |view, _| view.preferences.navigation_visible = Some(false));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let docked = window.find("zen-mode-toggle").bounds();

        view.update(cx, |view, cx| view.toggle_zen_mode(window, cx));
        window.render_frame(cx);
        let floating = window.find("zen-mode-toggle").bounds();
        assert_eq!(
            floating.origin.y, docked.origin.y,
            "toggle keeps its top y across the mode switch: docked={docked:?} floating={floating:?}"
        );
        assert_eq!(
            floating.origin.x, docked.origin.x,
            "toggle keeps its trailing x across the mode switch: docked={docked:?} floating={floating:?}"
        );

        let new_thread = window.find("nav-new-thread").bounds();
        let utilities = window.find("nav-utilities").bounds();
        let back = window.find("navigate-back").bounds();
        let forward = window.find("navigate-forward").bounds();
        assert!(new_thread.right() <= utilities.origin.x, "New thread leads Utilities: {new_thread:?} {utilities:?}");
        assert!(utilities.right() <= back.origin.x, "Utilities precedes Back: {utilities:?} {back:?}");
        assert!(back.right() <= forward.origin.x, "Back precedes Forward left-to-right: {back:?} {forward:?}");
        assert!(
            forward.right() <= floating.origin.x,
            "Forward sits before the trailing toggle: {forward:?} {floating:?}"
        );
        assert!(window.try_find("nav-home").is_none(), "Home stays out of the zen chrome");
        assert!(window.try_find("nav-browse-threads").is_none(), "Browse threads stays out of the zen chrome");

        // The group is right-anchored: changing navigation availability must
        // not shift the trailing toggle.
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        assert_ne!(window.find("navigate-back").disabled(), Some(true), "Back is live with a route open");
        assert_eq!(window.find("zen-mode-toggle").bounds(), floating, "toggle stays pinned as arrows become live");
        window.click("navigate-back", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).current_route(), Route::Workspace);
        assert_eq!(window.find("zen-mode-toggle").bounds(), floating, "toggle stays pinned after navigation");
    })
    .unwrap();
}

#[gpui_kit::test]
fn zen_chrome_removes_workspace_and_browse_threads_but_the_rail_keeps_them(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("nav-home").is_some(), "the normal rail keeps Home");
        assert!(window.try_find("nav-browse-threads").is_some(), "the normal rail keeps Browse threads");

        view.update(cx, |view, cx| view.toggle_zen_mode(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("nav-home").is_none(), "zen drops the Home button");
        assert!(window.try_find("nav-browse-threads").is_none(), "zen drops the Browse threads button");
    })
    .unwrap();
}

#[gpui_kit::test]
fn zen_home_action_returns_to_workspace_without_changing_the_sidebar(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| view.preferences.navigation_visible = Some(false));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.toggle_zen_mode(window, cx));
        window.render_frame(cx);

        let back = window.find("navigate-back").bounds();
        let forward = window.find("navigate-forward").bounds();
        let toggle = window.find("zen-mode-toggle").bounds();
        assert!(back.right() <= forward.origin.x, "Back precedes Forward");
        assert!(forward.right() <= toggle.origin.x, "Forward precedes the trailing toggle");

        // Open a route the way the palette would, then let Home bring the
        // workspace landing page back without touching rail/sidebar state.
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        assert_eq!(view.read(cx).current_route(), Route::Settings);
        let before = view.read(cx).pane_layout.sidebar_open;
        // The top-right Home button is gone; the documented ⌘⇧H path must
        // still reach the same handler from inside Zen.
        window.press("cmd-shift-h", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).current_route(), Route::Workspace);
        assert!(view.read(cx).pane_layout.zen_mode);
        assert_eq!(view.read(cx).pane_layout.sidebar_open, before);
        assert!(!view.read(cx).preferences.navigation_visible());
        assert!(window.try_find("primary-navigation").is_none());
        assert_eq!(window.find("zen-mode-toggle").bounds(), toggle, "toggle stays pinned after Home");

        // Already home, Home is a no-op rather than opening a route.
        window.press("cmd-shift-h", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).current_route(), Route::Workspace);
    })
    .unwrap();
}

#[gpui_kit::test]
fn fullscreen_zen_browser_keeps_the_browser_header_reachable(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 600., 700.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.toggle_zen_mode(window, cx));
        window.dispatch_action(Box::new(super::super::ToggleFullScreen), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.is_fullscreen());
        // The top-right Browse threads button is gone; ⌘T is the documented
        // replacement and must still open the browser from inside Zen.
        window.press("cmd-t", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).current_route(), Route::Browser);

        let dismiss = window.find("browser-dismiss").bounds();
        let floating = window.find("zen-mode-toggle").bounds();
        assert!(
            dismiss.top() >= floating.bottom(),
            "browser actions clear floating chrome: dismiss={dismiss:?} floating={floating:?}"
        );
        window.click("browser-dismiss", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).current_route(), Route::Workspace);
    })
    .unwrap();
}

#[gpui_kit::test]
fn zen_utilities_button_opens_the_utilities_without_exiting_zen(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(std::env::temp_dir());
            view.toggle_zen_mode(window, cx);
        });
        window.render_frame(cx);
        let button = window.find("nav-utilities");
        assert_eq!(button.role(), Some(gpui_kit::Role::Button));
        assert_eq!(button.label(), Some("Workspace utilities"));
        window.click("nav-utilities", cx);
        window.render_frame(cx);
        assert!(view.read(cx).inspector.inspector_open, "Zen Utilities opens the inspector");
        assert_eq!(view.read(cx).inspector.inspector_tab, InspectorTab::Utilities);
        assert!(view.read(cx).pane_layout.zen_mode, "opening Utilities keeps the user's Zen choice");
        assert!(window.try_find("utilities-pane").is_some(), "the dock renders beside the Zen conversation");

        // Closing the revealed dock stays in Zen: the panel is an explicit
        // reveal, not a mode switch.
        window.click("close-inspector", cx);
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.zen_mode);
        assert!(!view.read(cx).inspector.inspector_open);
        assert!(window.try_find("utilities-pane").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn fullscreen_zen_utilities_dock_clears_the_floating_chrome(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 900., 700.);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(std::env::temp_dir());
            view.toggle_zen_mode(window, cx);
        });
        window.dispatch_action(Box::new(super::super::ToggleFullScreen), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_utilities(cx));
        window.render_frame(cx);
        assert!(window.is_fullscreen());
        assert!(view.read(cx).pane_layout.zen_mode);
        let chrome = window.find("zen-mode-toggle").bounds();
        let utilities = window.find("utilities-pane").bounds();
        assert!(
            utilities.top() >= chrome.bottom(),
            "a revealed dock clears the fullscreen floating chrome: chrome={chrome:?} utilities={utilities:?}"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn zen_new_thread_button_starts_a_thread(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(2);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.workspace = Some(std::env::temp_dir());
            view.toggle_zen_mode(window, cx);
        });
        window.render_frame(cx);
        let button = window.find("nav-new-thread");
        assert_eq!(button.role(), Some(gpui_kit::Role::Button));
        assert_eq!(button.label(), Some("New thread"));
        assert_ne!(button.disabled(), Some(true), "new thread is available in Zen");
        window.click("nav-new-thread", cx);
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.zen_mode);
    })
    .unwrap();
}
