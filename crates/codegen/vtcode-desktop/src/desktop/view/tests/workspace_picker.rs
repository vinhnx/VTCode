use super::*;

/// Seed a workspace switch that stops at the pending service transition, so
/// picker tests exercise the real click path without launching a helper.
fn seed_recent_target(
    view: &Entity<DesktopView>,
    cx: &mut TestAppContext,
) -> (tempfile::TempDir, PathBuf, tokio::sync::mpsc::Receiver<BackendCommand>) {
    let target = tempfile::tempdir().unwrap();
    let target_path = target.path().to_path_buf();
    let (commands, received) = tokio::sync::mpsc::channel(1);
    view.update(cx, |view, cx| {
        view.workspace = Some(PathBuf::from("/project/alpha"));
        view.preferences.recent_workspaces = vec![target_path.display().to_string()];
        view.backend = Some(BackendHandle { commands });
        cx.notify();
    });
    (target, target_path, received)
}

#[gpui_kit::test]
fn sidebar_header_opens_the_shared_workspace_picker(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, view) = open_desktop(cx);
    let (_target, target_path, mut received) = seed_recent_target(&view, cx);

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("choose-workspace").is_some());
        window.click("choose-workspace", cx);
        window.render_frame(cx);

        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, Some(WorkspacePickerSurface::Sidebar));
        assert_eq!(window.find("open-workspace-folder").label(), Some("Choose folder…"));
        assert!(
            window.find("workspace-picker-list").bounds().top() > window.find("choose-workspace").bounds().bottom(),
            "sidebar picker must open below its trigger"
        );
        let row_id = opaque_path_element_id("recent-workspace-popover", &target_path.display().to_string());
        assert!(window.try_find(row_id.clone()).is_some(), "picker lists the recent project");

        window.click(row_id, cx);
        window.render_frame(cx);
        assert_eq!(
            view.read(cx).workspace_selection.workspace_picker_popover,
            None,
            "choosing a recent closes the picker"
        );
    })
    .unwrap();

    cx.run_until_parked();
    cx.update(|cx| {
        assert!(
            view.read(cx).workspace_selection.workspace_selection_pending || view.read(cx).pending_workspace.is_some()
        );
    });
    assert!(matches!(received.try_recv(), Ok(BackendCommand::Stop)));
}

#[gpui_kit::test]
fn welcome_chip_opens_the_same_workspace_picker(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, view) = open_desktop(cx);
    let (_target, target_path, mut received) = seed_recent_target(&view, cx);

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("welcome-workspace").label(), Some("Change workspace, current: alpha"));
        window.click("welcome-workspace", cx);
        window.render_frame(cx);

        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, Some(WorkspacePickerSurface::Welcome));
        assert_eq!(window.find("open-workspace-folder").label(), Some("Choose folder…"));
        assert!(
            window.find("workspace-picker-list").bounds().top() > window.find("welcome-workspace").bounds().bottom(),
            "welcome picker must open below its trigger"
        );
        let row_id = opaque_path_element_id("recent-workspace-popover", &target_path.display().to_string());
        assert!(window.try_find(row_id.clone()).is_some(), "main container lists the recent project");

        window.click(row_id, cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, None);
    })
    .unwrap();

    cx.run_until_parked();
    assert!(matches!(received.try_recv(), Ok(BackendCommand::Stop)));
}

#[gpui_kit::test]
fn only_one_workspace_picker_body_is_mounted(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.workspace = Some(PathBuf::from("/project/alpha"));
        view.preferences.recent_workspaces = vec!["/project/alpha".into()];
        cx.notify();
    });

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("choose-workspace", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, Some(WorkspacePickerSurface::Sidebar));
        assert_eq!(window.find_all("open-workspace-folder").len(), 1);

        window.press("escape", cx);
        window.render_frame(cx);
        window.click("welcome-workspace", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, Some(WorkspacePickerSurface::Welcome));
        assert_eq!(window.find_all("open-workspace-folder").len(), 1, "switching triggers must not stack two pickers");
    })
    .unwrap();
}

#[gpui_kit::test]
fn sidebar_picker_opens_from_a_route_panel(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.preferences.recent_workspaces = vec!["/project/alpha".into()];
        cx.notify();
    });

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_settings(window, cx));
        window.render_frame(cx);
        assert!(window.try_find("choose-workspace").is_some(), "sidebar stays open on Settings");
        window.click("choose-workspace", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, Some(WorkspacePickerSurface::Sidebar));
        assert!(window.try_find("open-workspace-folder").is_some(), "picker must open on a non-workspace route");
    })
    .unwrap();
}

#[gpui_kit::test]
fn picker_rows_follow_the_active_tag_filter(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.preferences.recent_workspaces = vec!["/ws/work".into(), "/ws/home".into()];
        let _ = view
            .preferences
            .workspace_tags
            .workspaces
            .insert("/ws/work".into(), vec!["work".into()]);
        let _ = view
            .preferences
            .workspace_tags
            .workspaces
            .insert("/ws/home".into(), vec!["home".into()]);
        view.preferences.workspace_tags.active = vec!["work".into()];
        cx.notify();
    });

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("choose-workspace", cx);
        window.render_frame(cx);
        let work = opaque_path_element_id("recent-workspace-popover", "/ws/work");
        let home = opaque_path_element_id("recent-workspace-popover", "/ws/home");
        assert!(window.try_find(work).is_some(), "tagged project stays in the picker");
        assert!(window.try_find(home).is_none(), "filtered-out project must not be offered");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_new_thread_transition_retires_the_welcome_picker(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, view) = open_desktop(cx);

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("welcome-workspace", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, Some(WorkspacePickerSurface::Welcome));

        // The pending new-thread page replaces the welcome chip with a shimmer.
        view.update(cx, |view, cx| {
            view.session_load.session_request = Some(vtcode_desktop_protocol::method::SESSION_CLOSE);
            view.session_load.pending_new_thread = true;
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, None);

        view.update(cx, |view, cx| {
            view.session_load.session_request = None;
            view.session_load.pending_new_thread = false;
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("open-workspace-folder").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn welcome_chip_cap_accounts_for_a_side_terminal(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1280., 900.);
    let long_name = "A workspace with a deliberately long name for responsive welcome typography".repeat(3);
    view.update(cx, |view, cx| {
        view.workspace = Some(PathBuf::from("/projects").join(long_name));
        view.preferences
            .set_chat_width(crate::desktop::preferences::ChatWidth::FullExtend);
        view.preferences
            .set_terminal_position(crate::desktop::preferences::TerminalPosition::Left);
        view.terminal_panel.terminal_visible = true;
        cx.notify();
    });

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let composer = window.find("message-composer-frame").bounds();
        let chip = window.find("welcome-workspace").bounds();
        assert!(
            chip.right() <= composer.right(),
            "chip {:?} must stay inside the column narrowed by the terminal {:?}",
            chip,
            composer
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_picker_whose_trigger_unmounts_does_not_reopen_later(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.workspace = Some(PathBuf::from("/project/alpha"));
        cx.notify();
    });

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("welcome-workspace", cx);
        window.render_frame(cx);
        assert!(view.read(cx).workspace_selection.workspace_picker_popover.is_some());

        // A workspace change removes the chip; a stale open flag would make
        // the popover spring back open when the chip returns.
        view.update(cx, |view, cx| {
            view.workspace = None;
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(
            view.read(cx).workspace_selection.workspace_picker_popover,
            None,
            "unmounting the chip must retire its open flag"
        );

        view.update(cx, |view, cx| {
            view.workspace = Some(PathBuf::from("/project/alpha"));
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("open-workspace-folder").is_none(), "picker must not reopen by itself");
    })
    .unwrap();
}

#[gpui_kit::test]
fn collapsing_the_sidebar_retires_its_open_picker(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, view) = open_desktop(cx);

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("choose-workspace", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, Some(WorkspacePickerSurface::Sidebar));

        view.update(cx, |view, cx| {
            view.pane_layout.sidebar_open = false;
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, None);

        view.update(cx, |view, cx| {
            view.pane_layout.sidebar_open = true;
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("open-workspace-folder").is_none(), "picker must not reopen with the sidebar");
    })
    .unwrap();
}

#[gpui_kit::test]
fn escape_dismisses_the_workspace_picker(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.preferences.recent_workspaces = vec!["/project/alpha".into()];
        cx.notify();
    });

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("choose-workspace", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, Some(WorkspacePickerSurface::Sidebar));

        window.press("escape", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).workspace_selection.workspace_picker_popover, None);
        assert!(window.try_find("open-workspace-folder").is_none());
    })
    .unwrap();
}
