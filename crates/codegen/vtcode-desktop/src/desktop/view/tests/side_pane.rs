//! Side pane host: placement, tabs, keyboard, resize, and persistence.

use super::super::side_pane_state::{
    CONVERSATION_MIN_WIDTH, CloseTabs, SIDE_PANE_MAX_WIDTH, SIDE_PANE_MIN_WIDTH, SidePaneState,
};
use super::super::{SidePanePlacement, ToggleSidePane};
use super::*;

/// Borrow the state out of a real view: its focus handles need a context.
fn with_state(cx: &mut TestAppContext, check: impl FnOnce(&mut SidePaneState)) {
    let (_, view) = open_desktop(cx);
    view.update(cx, |view, _| check(&mut view.side_pane));
}

fn open_tab(view: &Entity<DesktopView>, tab: SidePaneTab, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    view.update(cx, |view, cx| view.open_side_pane_tab(tab, window, cx));
    window.render_frame(cx);
}

fn composer_focused(view: &Entity<DesktopView>, window: &gpui_kit::Window, cx: &gpui_kit::App) -> bool {
    view.read(cx)
        .composer_panel
        .composer
        .read(cx)
        .focus_handle(cx)
        .is_focused(window)
}

#[gpui_kit::test]
fn placement_docks_only_while_the_conversation_keeps_its_minimum(cx: &mut TestAppContext) {
    with_state(cx, |pane| {
        pane.width = 500.;
        let fits = CONVERSATION_MIN_WIDTH + SIDE_PANE_MIN_WIDTH;
        assert_eq!(pane.placement(false, 2000., false), SidePanePlacement::Hidden);
        assert_eq!(pane.placement(true, 2000., false), SidePanePlacement::Beside(500.));
        // The pane yields before the conversation does.
        assert_eq!(pane.placement(true, CONVERSATION_MIN_WIDTH + 420., false), SidePanePlacement::Beside(420.));
        assert_eq!(pane.placement(true, fits, false), SidePanePlacement::Beside(SIDE_PANE_MIN_WIDTH));
        assert_eq!(pane.placement(true, fits - 1., false), SidePanePlacement::Hidden);
        assert_eq!(
            pane.placement(true, 2000., true),
            SidePanePlacement::Hidden,
            "the launcher never covers the conversation"
        );
        pane.select(SidePaneTab::Overview);
        assert_eq!(pane.placement(true, fits - 1., false), SidePanePlacement::Full);
        assert_eq!(pane.placement(true, 2000., true), SidePanePlacement::Full, "compact windows never dock a tab");
        pane.maximized = true;
        assert_eq!(pane.placement(true, 2000., false), SidePanePlacement::Full);
        assert!(pane.close(&SidePaneTab::Overview));
        assert!(!pane.maximized, "closing the last tab clears maximize");
        pane.maximized = true;
        assert_eq!(
            pane.placement(true, 2000., false),
            SidePanePlacement::Beside(500.),
            "the launcher never covers the conversation"
        );
        assert_eq!(pane.placement(false, 2000., false), SidePanePlacement::Hidden);
    });
}

#[gpui_kit::test]
fn closing_the_active_tab_moves_to_a_neighbour_then_the_launcher(cx: &mut TestAppContext) {
    with_state(cx, |pane| {
        pane.select(SidePaneTab::Overview);
        pane.select(SidePaneTab::Changes);
        pane.select(SidePaneTab::Overview);
        assert_eq!(pane.tabs, [SidePaneTab::Overview, SidePaneTab::Changes], "a tab opens at most once");
        assert!(pane.close(&SidePaneTab::Overview));
        assert_eq!(pane.active, Some(SidePaneTab::Changes));
        assert!(!pane.close(&SidePaneTab::Overview), "already closed");
        assert!(pane.close(&SidePaneTab::Changes));
        assert_eq!((&pane.active, &pane.highlighted), (&None, &None));
    });
}

#[gpui_kit::test]
fn saved_layouts_drop_unknown_and_repeated_tabs(cx: &mut TestAppContext) {
    let saved: crate::desktop::preferences::Preferences = serde_json::from_value(json!({
        "sidePaneWidth": 5.0,
        "sidePaneOpen": true,
        "sidePaneTabs": ["changes", "browser-from-the-future", "changes", "overview"],
        "sidePaneActive": "browser-from-the-future",
    }))
    .unwrap();
    let old: crate::desktop::preferences::Preferences = serde_json::from_str("{}").unwrap();
    with_state(cx, |pane| {
        pane.restore(&saved);
        assert!(pane.open);
        assert_eq!(pane.tabs, [SidePaneTab::Changes, SidePaneTab::Overview]);
        assert_eq!(pane.active, Some(SidePaneTab::Changes));
        assert!((pane.width - SIDE_PANE_MIN_WIDTH).abs() < f32::EPSILON);
        let mut round_trip = old.clone();
        pane.save_to(&mut round_trip);
        assert_eq!(round_trip.side_pane_active.as_deref(), Some("changes"));

        pane.restore(&old);
        assert!(!pane.open && pane.tabs.is_empty() && pane.active.is_none());
    });
}

#[gpui_kit::test]
fn the_pane_docks_beside_a_mounted_conversation(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let before = window.find("conversation-column").bounds();
        assert!(window.try_find("side-pane").is_none());
        window.click("side-pane-toggle", cx);
        window.render_frame(cx);
        let conversation = window.find("conversation-column").bounds();
        let pane = window.find("side-pane").bounds();
        assert!(conversation.right() <= pane.left(), "{conversation:?} overlaps {pane:?}");
        assert!(conversation.size.width < before.size.width);
        assert_eq!(pane.top(), window.find("title-bar").bounds().top(), "both headers share one band");
        assert_eq!(
            window.find("side-pane-header").bounds().bottom(),
            window.find("title-bar").bounds().bottom(),
            "the hairline under both headers is one line"
        );
        // Nothing open yet: the launcher offers every destination.
        for tab in SidePaneTab::ALL {
            let name = window.find(gpui_kit::SharedString::from(format!("side-pane-launch-{}", tab.id())));
            assert!(name.label().unwrap().starts_with(&tab.label()));
        }
        window.click("side-pane-launch-overview", cx);
        window.render_frame(cx);
        assert!(window.find("side-pane-overview").visible());
        assert!(window.try_find("conversation-column").is_some());
        assert!(view.read(cx).side_pane_contains_focus(window, cx));

        window.click("side-pane-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find("side-pane").is_none());
        assert_eq!(window.find("conversation-column").bounds(), before);
        assert!(composer_focused(&view, window, cx), "hiding the pane returns to the composer");
    })
    .unwrap();
}

/// The transcript wraps by arithmetic, so it must match what layout resolves
/// for every pane state and font size.
#[gpui_kit::test]
fn the_reading_column_matches_layout_in_every_pane_state(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1400., 900.);
    for font_size in [16_u8, 22] {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.preferences
                    .set_chat_width(crate::desktop::preferences::ChatWidth::FullExtend);
                view.side_pane.hide();
                view.pane_layout.sidebar_open = false;
                view.preferences.ui_font_size = Some(font_size);
                view.apply_typography(cx);
            });
            for width in [None, Some(320.), Some(600.)] {
                if let Some(width) = width {
                    view.update(cx, |view, _| view.side_pane.width = width);
                    open_tab(&view, SidePaneTab::Overview, window, cx);
                }
                window.render_frame(cx);
                let expected = view.read(cx).conversation_width(window);
                let column = window.find("conversation-column").bounds().size.width.as_f32();
                assert!((column - expected).abs() <= 1., "pane {width:?} at {font_size}px: {column} vs {expected}");
            }
        })
        .unwrap();
    }
}

/// With more tabs than fit, the one whose content shows must be in the strip's
/// view after a restart too, not only after a click.
#[gpui_kit::test]
fn a_restored_active_tab_is_scrolled_into_view(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let saved: crate::desktop::preferences::Preferences = serde_json::from_value(json!({
        "sidePaneWidth": SIDE_PANE_MIN_WIDTH,
        "sidePaneOpen": true,
        "sidePaneTabs": ["overview", "plan", "changes", "files", "terminal", "activity"],
        "sidePaneActive": "activity",
    }))
    .unwrap();
    view.update(cx, |view, cx| {
        view.workspace = Some(std::env::temp_dir());
        view.side_pane.restore(&saved);
        cx.notify();
    });
    for _ in 0..2 {
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        cx.run_until_parked();
    }
    cx.update_window(window, |_, window, _| {
        let strip = window.find("side-pane-header").bounds();
        let active = window.find("side-pane-tab-activity").bounds();
        assert!(active.left() >= strip.left() && active.right() <= strip.right(), "{active:?} in {strip:?}");
        assert!(window.find("side-pane-tab-overview").bounds().left() < strip.left(), "the strip overflows");
    })
    .unwrap();
}

#[gpui_kit::test]
fn narrow_windows_give_the_pane_the_whole_slot(cx: &mut TestAppContext) {
    for (width, docks) in [(899., false), (1101., true)] {
        let (window, view) = open_desktop_sized(cx, width, 700.);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, _| view.pane_layout.sidebar_open = false);
            open_tab(&view, SidePaneTab::Overview, window, cx);
            assert_eq!(window.try_find("conversation-column").is_some(), docks, "{width}px");
            assert_eq!(window.try_find("side-pane-maximize").is_some(), docks, "{width}px");
            // Asking for the composer uncovers it when the pane is on top.
            window.press("cmd-l", cx);
            window.render_frame(cx);
            assert!(window.try_find("conversation-column").is_some(), "{width}px");
            assert_eq!(window.try_find("side-pane").is_some(), docks, "{width}px");
            assert!(composer_focused(&view, window, cx));
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn maximize_covers_the_conversation_and_restores_the_docked_width(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        open_tab(&view, SidePaneTab::Overview, window, cx);
        let docked = window.find("side-pane").bounds();
        window.click("side-pane-maximize", cx);
        window.render_frame(cx);
        assert!(window.try_find("conversation-column").is_none());
        assert!(window.find("side-pane").bounds().size.width > docked.size.width);
        assert!(window.try_find("title-bar").is_some(), "window chrome stays");
        window.click("side-pane-maximize", cx);
        window.render_frame(cx);
        assert_eq!(window.find("side-pane").bounds(), docked);
    })
    .unwrap();
}

/// The strip is one tab stop. Arrows only move the highlight, so passing over
/// a tab never starts what it does.
#[gpui_kit::test]
fn the_tab_strip_highlights_with_arrows_and_opens_with_enter(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        open_tab(&view, SidePaneTab::Overview, window, cx);
        open_tab(&view, SidePaneTab::Changes, window, cx);
        view.update(cx, |view, cx| view.side_pane.strip_focus.focus(window, cx));
        window.render_frame(cx);
        window.press("home", cx);
        window.press("left", cx);
        assert_eq!(view.read(cx).side_pane.highlighted, Some(SidePaneTab::Overview));
        assert_eq!(view.read(cx).side_pane.active, Some(SidePaneTab::Changes));
        window.press("enter", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).side_pane.active, Some(SidePaneTab::Overview));
        view.update(cx, |view, cx| view.side_pane.strip_focus.focus(window, cx));
        window.press("end", cx);
        assert_eq!(view.read(cx).side_pane.highlighted, Some(SidePaneTab::Changes));

        window.click("side-pane-close-overview", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).side_pane.tabs, [SidePaneTab::Changes], "close must not reopen its tab");
    })
    .unwrap();
}

/// The divider follows the pointer: left grows the pane, whichever side the
/// navigation is on.
#[gpui_kit::test]
fn dragging_and_keys_resize_the_pane_within_bounds(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1800., 900.);
    for navigation_on_right in [false, true] {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, _| {
                view.preferences.navigation_on_right = Some(navigation_on_right);
                view.side_pane.width = 400.;
            });
            open_tab(&view, SidePaneTab::Overview, window, cx);
            let handle = window.find("resize-side-pane").bounds().center();
            window.drag(handle, point(handle.x - px(60.), handle.y), cx);
            window.render_frame(cx);
            let grown = view.read(cx).side_pane.width;
            assert!((grown - 460.).abs() <= 2., "right={navigation_on_right}: {grown}");

            view.update(cx, |view, cx| view.side_pane.resize_focus.focus(window, cx));
            window.render_frame(cx);
            window.press("right", cx);
            assert!(view.read(cx).side_pane.width < grown, "Right shrinks a right-hand pane");
            for (key, limit) in [
                ("shift-right", SIDE_PANE_MIN_WIDTH),
                ("shift-left", SIDE_PANE_MAX_WIDTH),
            ] {
                for _ in 0..20 {
                    window.press(key, cx);
                }
                assert_eq!(view.read(cx).side_pane.width, limit, "{key} stops at the bound");
            }
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn zen_hides_an_open_pane_until_asked_and_keeps_chrome_clear(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.selected_session_id = Some("session".into());
            view.transcript
                .push(TranscriptItem::new("message".into(), "user".into(), "User".into(), "hello".into()));
        });
        open_tab(&view, SidePaneTab::Overview, window, cx);
        view.update(cx, |view, cx| view.toggle_zen_mode(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("side-pane").is_none(), "focus mode starts clean");
        window.dispatch_action(Box::new(ToggleSidePane), cx);
    })
    .unwrap();
    cx.run_until_parked();
    settle_fade_animations(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let pane = window.find("side-pane").bounds();
        let toggle = window.find("side-pane-toggle").bounds();
        assert!(toggle.right() <= pane.left(), "zen chrome stays over the conversation: {toggle:?} {pane:?}");
        window.click("side-pane-maximize", cx);
        window.render_frame(cx);
        let header = window.find("side-pane-header").bounds();
        assert!(window.find("side-pane-toggle").bounds().bottom() <= header.top(), "chrome clears a full pane");
        view.update(cx, |view, cx| view.toggle_zen_mode(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("side-pane").is_some(), "leaving zen brings the pane back");
    })
    .unwrap();
}

#[gpui_kit::test]
fn toggle_sidebar_opens_the_sidebar_in_zen(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        // The fixture opens with the panel pinned; collapse it so the toggle
        // has to do the expanding, as in the rail-only fullscreen state.
        view.update(cx, |view, _| view.pane_layout.sidebar_open = false);
        view.update(cx, |view, cx| view.toggle_zen_mode(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("navigation-rail").is_none(), "zen starts without the sidebar");
        window.dispatch_action(Box::new(super::super::ToggleSidebar), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("navigation-rail").is_some(), "an explicit toggle must open the sidebar even in zen");
        assert!(
            window.try_find("project-thread-sidebar").is_some(),
            "the toggle must expand the panel, not just the rail"
        );
        assert!(view.read(cx).pane_layout.sidebar_open, "the zen toggle must pin the panel open, not peek it");
        assert!(view.read(cx).pane_layout.zen_mode, "opening the sidebar must not leave zen");
    })
    .unwrap();
}

/// Pinning a peeked sidebar in Zen must reveal the lane, not pin a hidden
/// panel: the peek floats over the conversation, so the lane mounts only
/// once the pin also wins over Zen's hiding.
#[gpui_kit::test]
fn pinning_a_peeked_sidebar_in_zen_reveals_the_lane(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = false;
            view.pane_layout.zen_sidebar_open = true;
            view.pane_layout.navigation_peek = true;
        });
        view.update(cx, |view, cx| view.toggle_zen_mode(window, cx));
        view.update(cx, |view, _| view.pane_layout.navigation_peek = true);
        window.dispatch_action(Box::new(super::super::ToggleSidebar), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.sidebar_open, "the toggle must pin the peeked panel");
        assert!(view.read(cx).pane_layout.zen_sidebar_open, "pinning in zen must reveal the lane");
        assert!(!view.read(cx).pane_layout.zen_hides_sidebar(), "the pinned sidebar must not stay hidden");
        assert!(window.try_find("project-thread-sidebar").is_some(), "the pinned panel must render");
    })
    .unwrap();
}

/// Clicking a peeked sidebar pins it (`sidebar.rs` click handler). In Zen
/// that pin must also reveal the lane, or the panel vanishes the moment the
/// peek clears.
#[gpui_kit::test]
fn clicking_a_peeked_sidebar_in_zen_reveals_the_lane(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = false;
            view.pane_layout.zen_sidebar_open = true;
            view.pane_layout.navigation_peek = true;
        });
        view.update(cx, |view, cx| view.toggle_zen_mode(window, cx));
        view.update(cx, |view, _| view.pane_layout.navigation_peek = true);
        let pinned = view.update(cx, |view, _| view.pane_layout.pin_peek());
        assert!(pinned, "the click pin must report the pin");
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.sidebar_open, "the click must pin the peeked panel");
        assert!(view.read(cx).pane_layout.zen_sidebar_open, "click-pinning in zen must reveal the lane");
        assert!(!view.read(cx).pane_layout.zen_hides_sidebar(), "the pinned sidebar must not stay hidden");
        assert!(window.try_find("project-thread-sidebar").is_some(), "the pinned panel must render");
    })
    .unwrap();
}

#[gpui_kit::test]
fn opening_a_tab_from_settings_returns_to_the_conversation(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        open_tab(&view, SidePaneTab::Overview, window, cx);
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("side-pane").is_none(), "settings owns the slot");
        window.press("cmd-alt-b", cx);
        window.render_frame(cx);
        assert!(view.read(cx).current_route() == Route::Workspace);
        assert!(window.find("side-pane").visible());
        window.press("cmd-alt-b", cx);
        window.render_frame(cx);
        assert!(window.try_find("side-pane").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn overview_shows_only_what_is_known(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.workspace = Some("/work/shop".into());
            view.git_branch = None;
        });
        open_tab(&view, SidePaneTab::Overview, window, cx);
        assert_eq!(window.find("overview-row-workspace").label(), Some("Workspace: /work/shop"));
        for id in ["overview-row-branch", "overview-usage", "overview-progress"] {
            assert!(window.try_find(id).is_none(), "{id} has nothing to say yet");
        }
        view.update(cx, |view, cx| {
            view.git_branch = Some("fix/login".into());
            view.last_usage = Some(vtcode_exec_events::Usage {
                input_tokens: 12_500,
                cached_input_tokens: 0,
                cache_creation_tokens: 0,
                output_tokens: 640,
            });
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("overview-row-branch").label(), Some("Branch: fix/login"));
        assert_eq!(window.find("overview-row-input").label(), Some("Input tokens: 12.5k"));
        assert_eq!(window.find("overview-row-output").label(), Some("Output tokens: 640"));
        assert!(window.try_find("overview-row-context").is_none(), "no window size, no percentage");
        assert!(window.try_find("overview-row-cached").is_none());
        window.click("overview-open-changes", cx);
        window.render_frame(cx);
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Changes));
    })
    .unwrap();
}

#[gpui_kit::test]
fn every_tab_lines_up_with_the_header_and_three_fit_the_default_width(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            for tab in [SidePaneTab::Files, SidePaneTab::Changes, SidePaneTab::Terminal] {
                view.side_pane.select(tab);
            }
            view.open_side_pane_tab(SidePaneTab::Files, window, cx);
        });
        window.render_frame(cx);
        let header = window.find("side-pane-add").bounds();
        let strip = window.find("side-pane-tabs").bounds();
        for tab in ["files", "changes", "terminal"] {
            let bounds = window.find(format!("side-pane-tab-{tab}")).bounds();
            assert!((bounds.center().y - header.center().y).abs() <= px(1.), "{tab} sits off the header line");
            assert!(bounds.right() <= strip.right(), "{tab} is cut off: {bounds:?} in {strip:?}");
        }
    })
    .unwrap();
}

fn open_all(pane: &mut SidePaneState) {
    use SidePaneTab::{Activity, Changes, Files, Overview, Terminal};
    pane.tabs = vec![Overview, Activity, Changes, Files, Terminal];
}

#[gpui_kit::test]
fn a_tab_menu_closes_exactly_the_tabs_it_names(cx: &mut TestAppContext) {
    use SidePaneTab::{Activity, Changes, Files, Overview, Terminal};
    with_state(cx, |pane| {
        open_all(pane);
        assert_eq!(pane.tabs_to_close(&Changes, CloseTabs::This), [Changes]);
        assert_eq!(pane.tabs_to_close(&Changes, CloseTabs::Others), [Overview, Activity, Files, Terminal]);
        assert_eq!(pane.tabs_to_close(&Changes, CloseTabs::ToTheRight), [Files, Terminal]);
        assert_eq!(pane.tabs_to_close(&Overview, CloseTabs::ToTheRight), [Activity, Changes, Files, Terminal]);
        assert!(pane.tabs_to_close(&Terminal, CloseTabs::ToTheRight).is_empty());
        assert_eq!(pane.tabs_to_close(&Changes, CloseTabs::All), pane.tabs);
        assert!(pane.close(&Changes));
        assert!(pane.tabs_to_close(&Changes, CloseTabs::All).is_empty(), "a closed tab has no menu");
    });
}

#[gpui_kit::test]
fn reordering_stops_at_both_ends(cx: &mut TestAppContext) {
    use SidePaneTab::{Activity, Changes, Overview};
    with_state(cx, |pane| {
        pane.tabs = vec![Overview, Activity, Changes];
        assert!(!pane.can_reorder(&Overview, false) && !pane.reorder(&Overview, false));
        assert!(!pane.can_reorder(&Changes, true) && !pane.reorder(&Changes, true));
        assert!(pane.reorder(&Overview, true));
        assert_eq!(pane.tabs, [Activity, Overview, Changes]);
        assert!(pane.reorder(&Changes, false));
        assert_eq!(pane.tabs, [Activity, Changes, Overview]);
        assert!(!pane.reorder(&SidePaneTab::Files, true), "not open");
    });
}

#[gpui_kit::test]
fn closing_other_tabs_moves_only_when_the_active_one_closed(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        for tab in [SidePaneTab::Overview, SidePaneTab::Activity, SidePaneTab::Changes] {
            open_tab(&view, tab, window, cx);
        }
        open_tab(&view, SidePaneTab::Overview, window, cx);
        view.update(cx, |view, cx| {
            view.close_side_pane_tabs(&SidePaneTab::Activity, CloseTabs::ToTheRight, window, cx);
            assert_eq!(view.side_pane.tabs, [SidePaneTab::Overview, SidePaneTab::Activity]);
            assert_eq!(view.side_pane.active, Some(SidePaneTab::Overview), "the shown tab stayed open");
            view.close_side_pane_tabs(&SidePaneTab::Activity, CloseTabs::Others, window, cx);
            assert_eq!(view.side_pane.active, Some(SidePaneTab::Activity));
            view.close_side_pane_tabs(&SidePaneTab::Activity, CloseTabs::All, window, cx);
            assert_eq!((&view.side_pane.active, view.side_pane.tabs.len()), (&None, 0));
        });
        window.render_frame(cx);
        assert!(window.find("side-pane-launcher").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_launcher_never_covers_the_conversation(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.click("side-pane-toggle", cx);
        window.render_frame(cx);
        assert!(window.find("side-pane-launcher").visible());
        assert!(window.try_find("conversation-column").is_some(), "the welcome stays visible");
        assert!(window.try_find("side-pane-maximize").is_none(), "the launcher has nothing to maximize");

        open_tab(&view, SidePaneTab::Overview, window, cx);
        window.click("side-pane-maximize", cx);
        window.render_frame(cx);
        assert!(window.try_find("conversation-column").is_none());

        view.update(cx, |view, cx| {
            view.close_side_pane_tabs(&SidePaneTab::Overview, CloseTabs::All, window, cx);
        });
        window.render_frame(cx);
        let state = view.read(cx);
        assert_eq!(state.side_pane.active, None);
        assert!(!state.side_pane.maximized);
        assert_ne!(state.side_pane_placement(window), SidePanePlacement::Full);
        assert!(window.find("side-pane-launcher").visible());
        assert!(window.try_find("conversation-column").is_some());
        assert!(window.try_find("side-pane-maximize").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_empty_session_opens_the_default_launcher_without_taking_focus(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.preferences.side_pane_open = Some(false);
            view.preferences.side_pane_tabs = Some(Vec::new());
            view.preferences.side_pane_active = None;
            view.focus_composer(window, cx);
            view.load_preferences(window, cx);
        });
        window.render_frame(cx);
        let state = view.read(cx);
        assert!(state.side_pane.open);
        assert_eq!(state.side_pane.active, None);
        assert!(state.side_pane.tabs.is_empty());
        assert!(composer_focused(&view, window, cx), "opening the launcher leaves typing alone");
        assert!(window.find("side-pane-launcher").visible());
        assert!(window.try_find("conversation-column").is_some(), "the welcome stays visible");
        assert_ne!(state.side_pane_placement(window), SidePanePlacement::Full);
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_empty_session_preserves_an_open_utility_tab(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.preferences.side_pane_open = Some(false);
            view.preferences.side_pane_tabs = Some(vec!["overview".into()]);
            view.preferences.side_pane_active = Some("overview".into());
            view.load_preferences(window, cx);
        });
        window.render_frame(cx);
        let state = view.read(cx);
        assert!(state.side_pane.open);
        assert_eq!(state.side_pane.active, Some(SidePaneTab::Overview));
        assert!(window.find("side-pane-overview").visible());
        assert!(window.try_find("side-pane-launcher").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_new_thread_opens_the_default_launcher(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let (commands, _events) = tokio::sync::mpsc::channel(1);
            view.backend = Some(BackendHandle { commands });
            view.side_pane.hide();
            assert!(view.begin_new_thread(cx));
        });
        window.render_frame(cx);
        let state = view.read(cx);
        assert!(state.side_pane.open);
        assert_eq!(state.side_pane.active, None);
        assert!(window.find("side-pane-launcher").visible());
        assert!(window.try_find("conversation-column").is_some());
        assert_ne!(state.side_pane_placement(window), SidePanePlacement::Full);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_nonempty_session_keeps_the_side_pane_state(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("session".into());
            view.transcript
                .push(TranscriptItem::new("message".into(), "user".into(), "User".into(), "hello".into()));
            view.side_pane.hide();
            view.open_side_pane_for_empty_session(cx);
        });
        window.render_frame(cx);
        assert!(!view.read(cx).side_pane.open);
        assert!(window.try_find("side-pane").is_none());
    })
    .unwrap();
}

/// 899px leaves no room to dock the pane beside the conversation.
#[gpui_kit::test]
fn the_toggle_opens_a_tab_where_the_launcher_has_no_room(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 899., 700.);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("side-pane-toggle", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).side_pane.active, Some(SidePaneTab::Overview));
        assert!(window.find("side-pane-overview").visible());
        assert!(view.read(cx).side_pane_contains_focus(window, cx));

        window.press("cmd-l", cx);
        window.render_frame(cx);
        assert!(window.try_find("side-pane").is_none());
        assert!(composer_focused(&view, window, cx));
    })
    .unwrap();
}

#[gpui_kit::test]
fn closing_the_last_tab_without_room_returns_focus_to_the_composer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 899., 700.);
    cx.update_window(window, |_, window, cx| {
        open_tab(&view, SidePaneTab::Overview, window, cx);
        view.update(cx, |view, cx| view.close_side_pane_tab(&SidePaneTab::Overview, window, cx));
        window.render_frame(cx);
        assert!(window.try_find("conversation-column").is_some());
        assert!(composer_focused(&view, window, cx), "typing must not land in an unmounted pane");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_pane_that_opened_itself_never_covers_the_composer(cx: &mut TestAppContext) {
    for (width, shown) in [(899., false), (1280., true)] {
        let (window, view) = open_desktop_sized(cx, width, 700.);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.preferences.side_pane_open = Some(false);
                view.preferences.side_pane_tabs = Some(vec!["overview".into()]);
                view.preferences.side_pane_active = Some("overview".into());
                view.load_preferences(window, cx);
            });
            window.render_frame(cx);
            assert!(window.try_find("conversation-column").is_some(), "{width}px");
            assert_eq!(window.try_find("side-pane").is_some(), shown, "{width}px");
            assert_eq!(view.read(cx).side_pane_shows(&SidePaneTab::Overview), shown, "{width}px");
            assert_eq!(view.read(cx).preferences.side_pane_open, Some(false), "the saved choice is the user's");

            // Asking for the pane shows it, over the conversation if it must.
            view.update(cx, |view, cx| view.open_side_pane_tab(SidePaneTab::Overview, window, cx));
            window.render_frame(cx);
            assert!(window.find("side-pane-overview").visible(), "{width}px");
            assert_eq!(view.read(cx).preferences.side_pane_open, Some(true));
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn narrowing_the_window_keeps_a_self_opened_tab_only_while_someone_works_in_it(cx: &mut TestAppContext) {
    for working in [false, true] {
        let (window, view) = open_desktop_sized(cx, 1280., 700.);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.preferences.side_pane_tabs = Some(vec!["overview".into()]);
                view.preferences.side_pane_active = Some("overview".into());
                view.load_preferences(window, cx);
            });
            window.render_frame(cx);
            assert!(window.find("side-pane-overview").visible());
            view.update(cx, |view, cx| {
                if working {
                    view.focus_side_pane_content(window, cx);
                } else {
                    view.focus_composer(window, cx);
                }
            });
        })
        .unwrap();
        cx.simulate_window_resize(window, size(px(899.), px(700.)));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.try_find("side-pane").is_some(), working);
            assert_eq!(view.read(cx).side_pane_contains_focus(window, cx), working);
            assert_eq!(composer_focused(&view, window, cx), !working);
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn a_loaded_thread_with_messages_closes_only_a_pane_that_opened_itself(cx: &mut TestAppContext) {
    for asked in [false, true] {
        let (window, view) = open_desktop(cx);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.preferences.side_pane_open = Some(false);
                view.load_preferences(window, cx);
                assert!(view.side_pane.open, "the empty start opens the pane");
                if asked {
                    view.open_side_pane_tab(SidePaneTab::Overview, window, cx);
                }
                view.selected_session_id = Some("session".into());
                view.transcript.push(TranscriptItem::new(
                    "message".into(),
                    "user".into(),
                    "User".into(),
                    "hello".into(),
                ));
                view.settle_side_pane_for_loaded_session(cx);
            });
            assert_eq!(view.read(cx).side_pane.open, asked);
        })
        .unwrap();
    }
}

/// Tabs open in the order Overview, Changes, with Changes active.
#[gpui_kit::test]
fn the_tab_menu_opens_from_the_keyboard_and_the_pointer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        open_tab(&view, SidePaneTab::Overview, window, cx);
        open_tab(&view, SidePaneTab::Changes, window, cx);
        view.update(cx, |view, cx| view.side_pane.strip_focus.focus(window, cx));
        window.render_frame(cx);
        window.press("home", cx);
        window.render_frame(cx);
        window.press("shift-f10", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("popup-menu").role(), Some(gpui_kit::Role::Menu));
        // The first entry closes the highlighted tab, not the active one.
        window.press("down", cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).side_pane.tabs, [SidePaneTab::Changes]);
        window.right_click("side-pane-tab-changes", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn tabbing_through_the_strip_never_lands_on_a_hidden_close_button(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        for tab in [SidePaneTab::Overview, SidePaneTab::Activity, SidePaneTab::Changes] {
            open_tab(&view, tab, window, cx);
        }
        view.update(cx, |view, cx| view.side_pane.strip_focus.focus(window, cx));
        window.render_frame(cx);
        window.press("home", cx);
        window.render_frame(cx);
        let mut reached = Vec::new();
        for _ in 0..3 {
            window.press("tab", cx);
            window.render_frame(cx);
            for tab in ["overview", "activity", "changes"] {
                if window.find(format!("side-pane-close-{tab}")).focused() == Some(true) {
                    reached.push(tab);
                }
            }
        }
        assert_eq!(reached, ["overview", "changes"], "the highlighted tab, then the active one");
    })
    .unwrap();
}
