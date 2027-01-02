//! Sidebar organization and workspace-pin interaction coverage.

use super::*;
use crate::desktop::sidebar_organization::ThreadGrouping;

fn summary(id: &str, workspace: &str, updated_at: Option<u64>) -> vtcode_desktop_protocol::SessionSummary {
    vtcode_desktop_protocol::SessionSummary {
        session_id: id.to_owned(),
        title: None,
        workspace: workspace.to_owned(),
        completed: true,
        resumable: true,
        size_bytes: 0,
        updated_at,
        needs_attention: None,
    }
}

#[gpui_kit::test]
fn organize_actions_change_the_shared_projection(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.session_list.sessions = vec![
                summary("fresh", "/work/b", Some(50)),
                summary("pinned", "/work/a", Some(10)),
                summary("old", "/work/a", Some(5)),
            ];
            view.workspace = Some(PathBuf::from("/work/a"));
            view.pane_layout.sidebar_open = true;
            assert!(view.preferences.pinned.toggle_thread("/work/a", "pinned"));
        });
        window.render_frame(cx);
        assert!(window.try_find("sidebar-menu-pinned").is_some());
        assert!(window.try_find("sidebar-menu-projects").is_some());
        assert!(window.try_find("sidebar-menu-recents").is_some());
        assert_eq!(window.find("projects-section-header").role(), Some(gpui_kit::Role::Group));
        assert_eq!(window.find("projects-section-header").label(), Some("Projects"));
        assert_eq!(window.find("recents-section-header").role(), Some(gpui_kit::Role::Group));
        assert_eq!(window.find("recents-section-header").label(), Some("Recent threads"));
    })
    .unwrap();

    cx.update_window(window, |_, window, cx| window.dispatch_action(Box::new(super::super::SidebarGroupByProject), cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.dispatch_action(Box::new(super::super::SidebarFilterPinned), cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);

        view.update(cx, |view, _| {
            assert!(view.preferences.sidebar_organization.pinned_only);
            assert_eq!(view.preferences.sidebar_organization.grouping, ThreadGrouping::ByProject);
            let sessions = view.context_sessions();
            let ids = sessions.iter().map(|session| session.session_id.as_str()).collect::<Vec<_>>();
            assert_eq!(ids, ["pinned"], "pin filter intersects the grouped projection");
        });
        assert!(window.try_find("filter-chip-pinned").is_some());
    })
    .unwrap();

    cx.update_window(window, |_, window, cx| window.dispatch_action(Box::new(super::super::SidebarClearFilters), cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |view, _| {
            assert!(!view.preferences.sidebar_organization.pinned_only);
            assert_eq!(view.context_sessions().len(), 3);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn section_menus_expose_organize_sort_show_and_new_section(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.pane_layout.sidebar_open = true;
        view.workspace = Some(PathBuf::from("/work/a"));
        view.session_list.sessions = vec![summary("pinned", "/work/a", Some(10))];
        assert!(view.preferences.pinned.toggle_thread("/work/a", "pinned"));
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("sidebar-menu-recents", cx);
        window.render_frame(cx);
        let menu = window.within("dropdown-menu:Name(\"sidebar-menu-recents\")");
        assert_eq!(menu.find("popup-menu").role(), Some(gpui_kit::Role::Menu));
        assert_eq!(menu.find(0usize).label(), Some("Organize sidebar"));
        assert_eq!(menu.find(1usize).label(), Some("Sort by"));
        assert_eq!(menu.find(2usize).label(), Some("Show"));
        assert_eq!(menu.find(4usize).label(), Some("New section…"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn custom_sections_are_created_rendered_and_removed(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.pane_layout.sidebar_open = true;
            view.workspace = Some(PathBuf::from("/work/a"));
            view.session_list.sessions = vec![
                summary("pinned", "/work/a", Some(10)),
                summary("other", "/work/b", Some(5)),
            ];
            assert!(view.preferences.pinned.toggle_thread("/work/a", "pinned"));
        });
        window.dispatch_action(Box::new(super::super::SidebarNewSection), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let input = view
                .confirm_dialogs
                .custom_section_dialog
                .as_ref()
                .expect("new-section dialog")
                .name_input
                .clone();
            input.update(cx, |input, cx| input.set_value("Review", window, cx));
        });
        window.render_frame(cx);
        assert!(window.try_find("custom-section-dialog").is_some());
        assert_eq!(window.find("custom-section-dialog").role(), Some(gpui_kit::Role::Dialog));
        assert_eq!(window.find("custom-section-dialog").label(), Some("New section…"));
        assert_eq!(window.find("custom-section-name").focused(), Some(true));
        window.click("custom-section-create", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        view.update(cx, |view, _| {
            let sections = &view.preferences.sidebar_organization.custom_sections;
            assert_eq!(sections.len(), 1);
            assert_eq!(sections[0].label, "Review");
            assert_eq!(sections[0].filter, crate::desktop::sidebar_organization::CustomSectionFilter::Pinned);
        });
        assert!(window.try_find("custom-section-dialog").is_none());
    })
    .unwrap();

    let section_id = cx.update(|cx| view.read(cx).preferences.sidebar_organization.custom_sections[0].id.clone());
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::SidebarRemoveSection { section_id: section_id.into() }), cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert!(view.preferences.sidebar_organization.custom_sections.is_empty());
    });
}

#[gpui_kit::test]
fn tab_reaches_the_workspace_trigger(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.pane_layout.sidebar_open = false;
            view.focus_handle.focus(window, cx);
        });
        focus_element_by_tab(window, "nav-home", cx);
        assert!(view.read(cx).pane_layout.home_focus.is_focused(window), "Tab reaches Home");
    })
    .unwrap();
}

#[gpui_kit::test]
fn keyboard_focus_peeks_and_enter_pins_with_ctrl_b_parity(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.activate_window();
        view.update(cx, |view, cx| {
            view.pane_layout.sidebar_open = false;
            view.pane_layout.navigation_peek = false;
            view.focus_handle.focus(window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.pane_layout.home_focus.clone().focus(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.home_focus.is_focused(window), "Home is focused");
        assert!(view.read(cx).pane_layout.navigation_peek, "focus observer peeks immediately");
        assert!(!view.read(cx).pane_layout.sidebar_open, "focus alone is transient");

        window.press("enter", cx);
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.sidebar_open, "Enter pins the focused trigger");
        assert!(!view.read(cx).pane_layout.navigation_peek);

        window.press("ctrl-b", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).pane_layout.sidebar_open, "Ctrl+B uses the same toggle state");

        view.update(cx, |view, cx| view.focus_handle.focus(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(!view.read(cx).pane_layout.navigation_peek, "leaving navigation retires the peek");
    })
    .unwrap();
}

#[gpui_kit::test]
fn hover_preeks_then_clicks_pin_and_unpin(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.pane_layout.sidebar_open = false;
            view.focus_handle.focus(window, cx);
        });
        window.render_frame(cx);

        window.hover("nav-home", cx);
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.navigation_peek);
        assert!(!view.read(cx).pane_layout.sidebar_open, "hover alone is transient");

        window.click("nav-home", cx);
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.sidebar_open, "clicking the trigger pins the peek");
        assert!(!view.read(cx).pane_layout.navigation_peek);

        window.click("nav-home", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).pane_layout.sidebar_open, "a second click unpins");

        // Move off and back so `on_hover(true)` fires again for the same icon.
        window.hover("nav-browse-threads", cx);
        window.render_frame(cx);
        window.hover("nav-home", cx);
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.navigation_peek);
        window.click("project-thread-sidebar", cx);
        window.render_frame(cx);
        assert!(view.read(cx).pane_layout.sidebar_open, "clicking the peeked sidebar pins it");
        assert!(!view.read(cx).pane_layout.navigation_peek);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_scope_chip_can_be_cleared_after_the_workspace_closes(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.workspace = None;
        view.preferences.sidebar_organization.current_workspace_only = true;
    });
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::SidebarFilterCurrentWorkspace), cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert!(
            !view.preferences.sidebar_organization.current_workspace_only,
            "a visible filter chip must stay removable when its workspace is gone"
        );
    });
    let before = cx.update(|cx| view.read(cx).preferences.sidebar_organization.current_workspace_only);
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(super::super::SidebarFilterCurrentWorkspace), cx);
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert_eq!(
            view.preferences.sidebar_organization.current_workspace_only, before,
            "the same action cannot re-enable a scope filter without a workspace"
        );
    });
}

#[gpui_kit::test]
fn ctrl_b_aliases_the_sidebar_toggle(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.pane_layout.sidebar_open = false;
            view.focus_handle.focus(window, cx);
        });
        window.press("ctrl-b", cx);
        assert!(view.read(cx).pane_layout.sidebar_open);
        window.press("ctrl-b", cx);
        assert!(!view.read(cx).pane_layout.sidebar_open);
    })
    .unwrap();
}

#[gpui_kit::test]
fn attention_sessions_show_a_badge_and_announce_why(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::SessionAttentionKind;
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.session_list.sessions = vec![
                vtcode_desktop_protocol::SessionSummary {
                    needs_attention: Some(SessionAttentionKind::AwaitingInput),
                    ..summary("waiting", "/work/a", Some(30))
                },
                vtcode_desktop_protocol::SessionSummary {
                    needs_attention: Some(SessionAttentionKind::Failed),
                    ..summary("broken", "/work/a", Some(20))
                },
                summary("quiet", "/work/a", Some(10)),
            ];
            view.workspace = Some(PathBuf::from("/work/a"));
            view.pane_layout.sidebar_open = true;
        });
        window.render_frame(cx);
        assert!(window.try_find("session-attention-waiting").is_some());
        assert!(window.try_find("session-attention-broken").is_some());
        assert!(window.try_find("session-attention-quiet").is_none());
        let waiting = window.find("session-waiting").label().unwrap_or_default().to_owned();
        assert!(waiting.ends_with("(needs your input)"), "{waiting}");
        let broken = window.find("session-broken").label().unwrap_or_default().to_owned();
        assert!(broken.ends_with("(failed)"), "{broken}");
    })
    .unwrap();
}

#[test]
fn running_outranks_attention_which_outranks_current_thread_in_row_labels() {
    use super::super::sidebar::session_row_accessibility_label as label;
    use vtcode_desktop_protocol::SessionAttentionKind::Blocked;
    assert!(label("Fix", true, Some(Blocked), true).contains("Fix"));
    assert!(!label("Fix", true, Some(Blocked), true).contains("blocked"));
    assert_eq!(label("Fix", false, Some(Blocked), true), "Fix (blocked)");
    assert_eq!(label("Fix", false, None, true), "Fix (current thread)");
    assert_eq!(label("Fix", false, None, false), "Fix");
}
