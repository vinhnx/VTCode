use super::super::tabs::ToggleThreadPin;
use super::*;

fn session(id: &str, workspace: &str) -> vtcode_desktop_protocol::SessionSummary {
    vtcode_desktop_protocol::SessionSummary {
        session_id: id.into(),
        title: Some(format!("Thread {id}")),
        workspace: workspace.into(),
        completed: true,
        resumable: true,
        size_bytes: 0,
        updated_at: Some(20),
        needs_attention: None,
    }
}

fn seed_sessions(
    view: &Entity<DesktopView>,
    cx: &mut gpui_kit::App,
    sessions: Vec<vtcode_desktop_protocol::SessionSummary>,
) {
    view.update(cx, |view, cx| {
        view.session_list.sessions = sessions;
        view.preferences.pinned = Default::default();
        cx.notify();
    });
}

#[gpui_kit::test]
fn pinned_thread_leads_the_session_list_and_renders_in_the_pinned_section(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        seed_sessions(&view, cx, vec![session("newest", "/work/alpha"), session("older", "/work/alpha")]);
        // Pin the *second* row: an unchanged list would fail this assertion.
        view.update(cx, |view, cx| view.toggle_pin_thread("/work/alpha", "older", cx));
        window.render_frame(cx);

        let ordered = view.read(cx).context_sessions();
        assert_eq!(ordered[0].session_id, "older");
        assert_eq!(ordered[1].session_id, "newest");
        assert_eq!(view.read(cx).session_list.sessions[0].session_id, "newest", "raw history is untouched");
        assert!(window.try_find("pinned-section").is_some());
        assert!(window.try_find("pinned-thread-older").is_some());
        assert!(window.try_find("pinned-thread-newest").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn pinned_project_survives_mru_eviction_and_stays_at_the_head(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.preferences.recent_workspaces = (0..8).map(|index| format!("/recent/{index}")).collect();
            let _ = view.preferences.pinned.toggle_workspace("/kept/project");
            cx.notify();
        });
        window.render_frame(cx);

        let visible = view.read(cx).visible_recent_workspaces();
        assert_eq!(visible.len(), 9, "the pin is separate from the capped recent list");
        assert_eq!(visible[0], "/kept/project");
        assert_eq!(visible[1], "/recent/0");
        assert_eq!(visible[2], "/recent/1");
        let pin_id = format!("pin-{}", opaque_path_element_id("pinned-workspace", "/kept/project"));
        assert!(window.try_find(pin_id).is_some(), "pinned project row is rendered");
    })
    .unwrap();
}

#[gpui_kit::test]
fn project_pin_button_toggles_from_the_sidebar_and_the_picker(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let inline_id = format!("pin-{}", opaque_path_element_id("pinned-workspace", "/ws/alpha"));
    let picker_id = format!("pin-{}", opaque_path_element_id("recent-workspace-popover", "/ws/alpha"));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.preferences.recent_workspaces = vec!["/ws/alpha".into()];
            let _ = view.preferences.pinned.toggle_workspace("/ws/alpha");
            cx.notify();
        });
        window.render_frame(cx);
        window.click(inline_id.clone(), cx);
        window.render_frame(cx);
        assert!(!view.read(cx).preferences.pinned.is_workspace_pinned("/ws/alpha"));
    })
    .unwrap();

    cx.update_window(window, |_, window, cx| {
        window.click("choose-workspace", cx);
        window.render_frame(cx);
        let before = window.find(picker_id.clone());
        assert_eq!(before.checked(), Some(false), "unpinned row reports unchecked: {before:?}");
        assert_eq!(before.label(), Some("Pin project alpha"));
        // The reported defect: a pinned workspace looked identical to an
        // unpinned one because bare `toggled` paints nothing. The selected
        // fill must appear on the pin button itself.
        let active_fill: gpui_kit::Background = cx.theme().colors.button_active.into();
        let pin_paints_active = |window: &gpui_kit::Window| {
            let bounds = window.find(picker_id.clone()).bounds().scale(window.scale_factor());
            window.painted_quads().iter().any(|quad| {
                quad.background == active_fill
                    && quad.bounds.contains(&bounds.center())
                    && (quad.bounds.size.width.0 - bounds.size.width.0).abs() <= 1.0
                    && (quad.bounds.size.height.0 - bounds.size.height.0).abs() <= 1.0
            })
        };
        assert!(!pin_paints_active(window), "unpinned row paints no selected fill");
        window.click(picker_id.clone(), cx);
        window.render_frame(cx);
        assert!(view.read(cx).preferences.pinned.is_workspace_pinned("/ws/alpha"));
        let after = window.find(picker_id.clone());
        assert_eq!(
            after.checked(),
            Some(true),
            "pin click must repaint the pinned state while the picker stays open: {after:?}"
        );
        assert!(pin_paints_active(window), "pinned row must paint its selected fill while the picker stays open");
        assert_eq!(after.label(), Some("Unpin project alpha"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn pinned_section_ignores_an_unrelated_tag_filter(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        seed_sessions(&view, cx, vec![session("alpha-thread", "/ws/alpha")]);
        view.update(cx, |view, cx| {
            view.preferences.recent_workspaces = vec!["/ws/alpha".into(), "/ws/beta".into()];
            let _ = view.preferences.workspace_tags.add_tag("/ws/alpha", "work");
            let _ = view.preferences.workspace_tags.add_tag("/ws/beta", "infra");
            let _ = view.preferences.pinned.toggle_workspace("/ws/alpha");
            cx.notify();
        });
        view.update(cx, |view, cx| view.toggle_pin_thread("/ws/alpha", "alpha-thread", cx));

        // A tag from the other project narrows the normal lists but must not
        // hide the explicit pins.
        view.update(cx, |view, cx| view.toggle_tag_filter("infra", false, window, cx));
        window.render_frame(cx);

        assert_eq!(view.read(cx).context_sessions().len(), 0, "normal list stays filtered");
        assert!(window.try_find("pinned-thread-alpha-thread").is_some());
        let project_pin = format!("pin-{}", opaque_path_element_id("pinned-workspace", "/ws/alpha"));
        assert!(window.try_find(project_pin).is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn most_recently_pinned_thread_leads_the_list(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        seed_sessions(&view, cx, vec![session("first", "/ws/alpha"), session("second", "/ws/alpha")]);
        view.update(cx, |view, cx| {
            view.toggle_pin_thread("/ws/alpha", "first", cx);
            view.toggle_pin_thread("/ws/alpha", "second", cx);
        });
        window.render_frame(cx);

        let ordered = view.read(cx).context_sessions();
        assert_eq!(ordered[0].session_id, "second");
        assert_eq!(ordered[1].session_id, "first");
        assert!(window.try_find("pinned-thread-second").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn pinned_tag_is_a_quick_filter_and_does_not_change_the_active_context(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.preferences.recent_workspaces = vec!["/ws/alpha".into(), "/ws/beta".into()];
            let _ = view.preferences.workspace_tags.add_tag("/ws/alpha", "work");
            let _ = view.preferences.workspace_tags.add_tag("/ws/beta", "infra");
            view.toggle_pin_tag("work", cx);
            cx.notify();
        });
        window.render_frame(cx);

        assert!(view.read(cx).preferences.workspace_tags.active.is_empty());
        assert!(window.try_find("pinned-tag-work").is_some());
        window.click("pinned-tag-work", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).preferences.workspace_tags.active, ["work".to_owned()]);
        assert!(view.read(cx).preferences.pinned.is_tag_pinned("work"), "filtering does not unpin");

        window.click("pinned-tag-work", cx);
        window.render_frame(cx);
        assert!(view.read(cx).preferences.workspace_tags.active.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn tag_picker_pin_button_toggles_without_changing_the_filter(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.preferences.recent_workspaces = vec!["/ws/alpha".into()];
            let _ = view.preferences.workspace_tags.add_tag("/ws/alpha", "work");
            cx.notify();
        });
        window.render_frame(cx);
        window.click("project-tag-filter", cx);
        window.render_frame(cx);
        window.click("tag-filter-pin-work", cx);
        window.render_frame(cx);
        assert!(view.read(cx).preferences.pinned.is_tag_pinned("work"));
        assert_eq!(window.find("tag-filter-pin-work").checked(), Some(true));
        assert!(view.read(cx).preferences.workspace_tags.active.is_empty());
        assert!(window.try_find("pinned-tag-work").is_some());

        window.click("tag-filter-pin-work", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).preferences.pinned.is_tag_pinned("work"));
        assert!(window.try_find("pinned-section").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn deleting_a_thread_drops_only_its_pin(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _window, cx| {
        seed_sessions(&view, cx, vec![session("doomed", "/ws/alpha"), session("kept", "/ws/alpha")]);
        view.update(cx, |view, cx| {
            view.toggle_pin_thread("/ws/alpha", "doomed", cx);
            view.toggle_pin_thread("/ws/alpha", "kept", cx);
        });
        view.update(cx, |view, cx| {
            view.apply_session_delete(json!({ "sessionId": "doomed", "deleted": true }), cx);
        });
        let pinned = &view.read(cx).preferences.pinned;
        assert!(!pinned.is_thread_pinned("/ws/alpha", "doomed"));
        assert!(pinned.is_thread_pinned("/ws/alpha", "kept"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn pinned_thread_row_honors_the_session_switch_gate(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        seed_sessions(&view, cx, vec![session("thread-a", "/ws/alpha")]);
        view.update(cx, |view, cx| view.toggle_pin_thread("/ws/alpha", "thread-a", cx));
        window.render_frame(cx);
        assert!(window.try_find("pinned-thread-thread-a").is_some());
    })
    .unwrap();

    view.update(cx, |view, cx| {
        view.backend = None;
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("pinned-thread-thread-a", cx);
        window.render_frame(cx);
        assert_eq!(
            view.read(cx).session_list.keyboard_focused_session.as_deref(),
            None,
            "a gated pinned row must neither anchor the highlight nor load"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn thread_header_pin_button_is_keyboard_reachable(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        seed_sessions(&view, cx, vec![session("thread-a", "/ws/alpha")]);
        view.update(cx, |view, cx| {
            view.selected_session_id = Some("thread-a".into());
            cx.notify();
        });
        window.render_frame(cx);
        window.click("thread-header-pin", cx);
        window.render_frame(cx);
        assert!(view.read(cx).preferences.pinned.is_thread_pinned("/ws/alpha", "thread-a"));
        assert_eq!(window.find("thread-header-pin").label(), Some("Unpin thread"));
        assert_eq!(window.find("thread-header-pin").checked(), Some(true));

        window.click("thread-header-pin", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).preferences.pinned.is_thread_pinned("/ws/alpha", "thread-a"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn pin_action_toggles_from_the_thread_menu_and_collapse_hides_rows(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        seed_sessions(&view, cx, vec![session("thread-a", "/ws/alpha")]);
        window.render_frame(cx);
        window.dispatch_action(
            Box::new(ToggleThreadPin {
                session_id: "thread-a".into(),
                workspace: "/ws/alpha".into(),
            }),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        assert!(view.read(cx).preferences.pinned.is_thread_pinned("/ws/alpha", "thread-a"));
        window.render_frame(cx);
        assert!(window.try_find("pinned-thread-thread-a").is_some());

        window.click("pinned-section-toggle", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).pinned_section_expanded);
        assert!(window.try_find("pinned-thread-thread-a").is_none());

        window.click("pinned-section-toggle", cx);
        window.render_frame(cx);
        view.update(cx, |view, cx| view.toggle_pin_thread("/ws/alpha", "thread-a", cx));
        window.render_frame(cx);
        assert!(window.try_find("pinned-section").is_none(), "an empty section must not take space");
    })
    .unwrap();
}

/// One project is one row: pinning moves it, and folding Pinned gives it back.
#[gpui_kit::test]
fn a_pinned_project_is_listed_once(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let pinned_row = opaque_path_element_id("pinned-workspace", "/ws/alpha");
    let inline_row = opaque_path_element_id("workspace", "/ws/alpha");
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some("/ws/alpha".into());
            view.preferences.recent_workspaces = vec!["/ws/alpha".into(), "/ws/beta".into()];
            let _ = view.preferences.pinned.toggle_workspace("/ws/alpha");
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find(pinned_row.clone()).is_some());
        assert!(window.try_find(inline_row.clone()).is_none(), "the pinned project is not repeated");
        assert!(window.try_find(opaque_path_element_id("workspace", "/ws/beta")).is_some());

        window.click("pinned-section-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find(pinned_row.clone()).is_none());
        assert!(window.try_find(inline_row.clone()).is_some(), "a folded section must not hide the project");
    })
    .unwrap();
}

/// The hidden pin button keeps its lane, so hovering a row moves nothing.
#[gpui_kit::test]
fn hovering_a_project_row_moves_nothing(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let row = opaque_path_element_id("workspace", "/ws/beta");
    let pin = format!("pin-{row}");
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.preferences.recent_workspaces = vec!["/ws/beta".into()];
            cx.notify();
        });
        window.render_frame(cx);
        let before = (window.find(row.clone()).bounds(), window.find(pin.clone()).bounds());
        assert!(before.1.size.width > px(0.) && before.1.left() >= before.0.right());
        window.hover(row.clone(), cx);
        window.render_frame(cx);
        assert_eq!((window.find(row.clone()).bounds(), window.find(pin.clone()).bounds()), before);
    })
    .unwrap();
}
