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
            assert!(view.preferences.pinned.toggle_thread("/work/a", "pinned"));
        });
        window.render_frame(cx);
        assert!(window.try_find("sidebar-organize").is_some());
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
        window.dispatch_action(Box::new(super::super::SidebarFilterCurrentWorkspace), cx)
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
        window.dispatch_action(Box::new(super::super::SidebarFilterCurrentWorkspace), cx)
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
