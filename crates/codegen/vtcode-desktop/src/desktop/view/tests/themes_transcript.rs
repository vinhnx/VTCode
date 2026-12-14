use super::*;

#[gpui_kit::test]
fn command_palette_searches_all_loaded_sessions_and_workspace_files(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _| {
        view.backend = Some(BackendHandle { commands });
        view.session_list.sessions = (0..16)
            .map(|index| vtcode_desktop_protocol::SessionSummary {
                session_id: format!("archived-{index}"),
                title: Some(format!("Archived thread {index}")),
                workspace: std::env::temp_dir().display().to_string(),
                completed: true,
                resumable: true,
                size_bytes: 0,
                updated_at: None,
                needs_attention: None,
            })
            .collect();
        view.workspace_files.files = (0..60)
            .map(|index| FileEntry {
                rel_path: format!("src/generated-{index:02}.rs"),
                depth: 1,
                is_dir: false,
            })
            .collect();
    });

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_command_palette(window, cx));
        window.render_frame(cx);
        view.update(cx, |view, cx| view.focus_palette_state(window, cx));
        window.render_frame(cx);

        let older_thread = palette_action_id(&super::super::PaletteAction::LoadSession("archived-15".into()));
        window.within("command-palette").input("Archived thread 15", cx);
        window.render_frame(cx);
        let palette = view.read(cx).palette_panel.palette.as_ref().unwrap().clone();
        assert_eq!(palette.read(cx).matched_count(), 1);
        assert_eq!(window.find(older_thread).label(), Some("Open session: Archived thread 15"));

        let later_file = palette_action_id(&super::super::PaletteAction::PreviewFile("src/generated-59.rs".into()));
        window.within("command-palette").press("cmd-a", cx);
        window.within("command-palette").input("generated-59.rs", cx);
        window.render_frame(cx);
        assert_eq!(palette.read(cx).query(cx), "generated-59.rs");
        assert_eq!(palette.read(cx).matched_count(), 1);
        assert_eq!(window.find(later_file).label(), Some("Open file: src/generated-59.rs"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn sidebar_pinned_filter_does_not_hide_sessions_in_the_palette(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _| {
        view.backend = Some(BackendHandle { commands });
        let make = |id: &str, title: &str| vtcode_desktop_protocol::SessionSummary {
            session_id: id.to_owned(),
            title: Some(title.to_owned()),
            workspace: "/work".to_owned(),
            completed: true,
            resumable: true,
            size_bytes: 0,
            updated_at: Some(10),
            needs_attention: None,
        };
        view.workspace = Some(PathBuf::from("/work"));
        view.session_list.sessions = vec![make("pinned", "Pinned thread"), make("plain", "Plain thread")];
        assert!(view.preferences.pinned.toggle_thread("/work", "pinned"));
    });
    cx.update_window(window, |_, window, cx| window.dispatch_action(Box::new(super::super::SidebarFilterPinned), cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_command_palette(window, cx));
        window.render_frame(cx);
        view.update(cx, |view, cx| view.focus_palette_state(window, cx));
        window.render_frame(cx);
        let target = palette_action_id(&super::super::PaletteAction::LoadSession("plain".into()));
        window.within("command-palette").input("Plain thread", cx);
        window.render_frame(cx);
        assert_eq!(
            view.read(cx).palette_panel.palette.as_ref().unwrap().read(cx).matched_count(),
            1,
            "a sidebar-only filter must not remove an openable thread from the global palette"
        );
        assert_eq!(window.find(target).label(), Some("Open session: Plain thread"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_palette_caps_workspace_file_rows(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.workspace_files.files = (0..250)
            .map(|index| FileEntry {
                rel_path: format!("src/generated-{index:03}.rs"),
                depth: 1,
                is_dir: false,
            })
            .collect();
    });

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_command_palette(window, cx));
        window.render_frame(cx);
        view.update(cx, |view, cx| view.focus_palette_state(window, cx));
        window.render_frame(cx);
        let palette = view.read(cx).palette_panel.palette.as_ref().unwrap().clone();

        window.within("command-palette").input("generated-199", cx);
        window.render_frame(cx);
        assert_eq!(palette.read(cx).matched_count(), 1);
        let kept = palette_action_id(&super::super::PaletteAction::PreviewFile("src/generated-199.rs".into()));
        assert!(window.try_find(kept).is_some(), "rows inside the cap materialize");

        window.within("command-palette").press("cmd-a", cx);
        window.within("command-palette").input("generated-249", cx);
        window.render_frame(cx);
        assert_eq!(palette.read(cx).matched_count(), 0, "rows past the cap never materialize");
    })
    .unwrap();
}

#[gpui_kit::test]
fn command_palette_keeps_dialog_accessible_with_reduced_motion(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_command_palette(window, cx));
        window.render_frame(cx);
        view.update(cx, |view, cx| view.focus_palette_state(window, cx));
        window.render_frame(cx);

        assert_eq!(window.find("command-palette").role(), Some(gpui_kit::Role::Dialog));
        assert_eq!(window.find("command-palette").label(), Some("Command palette"));
        assert!(view.read(cx).palette_panel.palette_focus.contains_focused(window, cx));
    })
    .unwrap();
}

#[gpui_kit::test]
fn context_usage_percent_handles_unknown_and_saturated_windows() {
    use super::super::context_format::context_usage_percent;
    use vtcode_exec_events::Usage;

    let usage = Usage {
        input_tokens: 30_000,
        cached_input_tokens: 10_000,
        cache_creation_tokens: 5_000,
        output_tokens: 5_000,
    };
    assert_eq!(context_usage_percent(&usage, 200_000), Some(25));
    assert_eq!(context_usage_percent(&usage, 0), None, "unknown window hides the field");
    let huge = Usage {
        input_tokens: u64::MAX,
        cached_input_tokens: u64::MAX,
        cache_creation_tokens: 0,
        output_tokens: 0,
    };
    assert_eq!(context_usage_percent(&huge, 100), Some(100), "saturates at 100");
}

#[gpui_kit::test]
fn saved_preferences_restore_theme_widths_and_inspector_state(cx: &mut TestAppContext) {
    let path = isolate_preferences();
    // Seed a preferences file with a non-default theme and pane widths.
    std::fs::write(
        &path,
        json!({
            "theme": "gruvbox-dark",
            "inspectorOpen": false,
            "sidebarWidth": 230.0,
            "inspectorWidth": 400.0,
        })
        .to_string(),
    )
    .expect("seed prefs");

    cx.update(gpui_kit::init);
    let (window, view) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            let theme_mode = ThemeMode::Light;
            let entity = cx.new(|cx| DesktopView::new(window, cx, theme_mode));
            entity.update(cx, |view, cx| view.load_preferences(window, cx));
            entity
        })
        .unwrap()
    });
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            assert_eq!(view.theme_id, super::super::themes::ThemeId::gruvbox::DARK);
            assert_eq!(view.theme_mode, ThemeMode::Dark);
            assert!(!view.inspector.inspector_open);
            assert!((view.pane_layout.sidebar_width - 230.0).abs() < f32::EPSILON);
            assert!((view.pane_layout.inspector_width - 400.0).abs() < f32::EPSILON);
            cx.notify();
        });
    })
    .unwrap();
    drop(std::fs::remove_file(&path));
}

#[gpui_kit::test]
fn dragging_pane_dividers_resizes_and_clamps_both_panes(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| view.preferences.navigation_on_right = Some(false));
        window.render_frame(cx);
        let handle = window.find("resize-sidebar").bounds();
        let start = point(handle.center().x, handle.center().y);
        let initial_sidebar_width = view.read(cx).pane_layout.sidebar_width;

        // Press on the divider, drag right by 60px, release.
        window.pointer_down(start, MouseButton::Left, cx);
        let resize = view.read(cx).pane_layout.resizing.expect("splitter press begins a resize");
        assert_eq!(resize.start_pointer, start.x, "drag start uses window-space pointer coordinates");
        assert_eq!(resize.start_size, px(initial_sidebar_width), "drag start retains pixel units for pane width");
        window.pointer_move(point(start.x + px(6.), start.y), Some(MouseButton::Left), cx);
        assert!(cx.has_active_drag(), "GPUI starts a typed resize drag");
        window.pointer_move(point(start.x + px(60.), start.y), Some(MouseButton::Left), cx);
        assert!(view.read(cx).pane_layout.resizing.is_some(), "splitter drag remains active");
        window.pointer_up(point(start.x + px(60.), start.y), MouseButton::Left, cx);
        let width = view.read(cx).pane_layout.sidebar_width;
        assert!(width > 300.0 && width < 340.0, "sidebar grew by the drag delta: {width}");

        // Dragging past the bound clamps. Re-find the handle: the first
        // drag moved it.
        let handle = window.find("resize-sidebar").bounds();
        let start = point(handle.center().x, handle.center().y);
        window.pointer_down(start, MouseButton::Left, cx);
        window.pointer_move(point(start.x + px(6.), start.y), Some(MouseButton::Left), cx);
        window.pointer_move(point(start.x + px(600.), start.y), Some(MouseButton::Left), cx);
        window.pointer_up(point(start.x + px(600.), start.y), MouseButton::Left, cx);
        let width = view.read(cx).pane_layout.sidebar_width;
        assert!((width - crate::desktop::preferences::MAX_PANE_WIDTH).abs() < f32::EPSILON, "clamped width: {width}");

        let inspector_start_width = view.read(cx).pane_layout.inspector_width;
        let handle = window.find("resize-inspector").bounds();
        let start = point(handle.center().x, handle.center().y);
        window.pointer_down(start, MouseButton::Left, cx);
        window.pointer_move(point(start.x - px(6.), start.y), Some(MouseButton::Left), cx);
        window.pointer_move(point(start.x - px(40.), start.y), Some(MouseButton::Left), cx);
        window.pointer_up(point(start.x - px(40.), start.y), MouseButton::Left, cx);
        let view_state = view.read(cx);
        assert!(view_state.pane_layout.resizing.is_none(), "splitter release ends the resize");
        assert!(
            view_state.pane_layout.inspector_width > inspector_start_width + 30.
                && view_state.pane_layout.inspector_width < inspector_start_width + 50.,
            "moving the inspector edge left grows it: {}",
            view_state.pane_layout.inspector_width
        );
        assert_eq!(view_state.preferences.inspector_width, Some(view_state.pane_layout.inspector_width));

        // Shrinking past the bound clamps at the minimum (the asymmetric
        // boundary to the sidebar maximum above). Re-find the handle: the
        // previous drag moved it. The +400px drag stays inside the 1280px
        // test viewport from the inspector edge.
        let handle = window.find("resize-inspector").bounds();
        let start = point(handle.center().x, handle.center().y);
        window.pointer_down(start, MouseButton::Left, cx);
        window.pointer_move(point(start.x + px(6.), start.y), Some(MouseButton::Left), cx);
        window.pointer_move(point(start.x + px(400.), start.y), Some(MouseButton::Left), cx);
        window.pointer_up(point(start.x + px(400.), start.y), MouseButton::Left, cx);
        let view_state = view.read(cx);
        assert!(
            (view_state.pane_layout.inspector_width - crate::desktop::preferences::MIN_PANE_WIDTH).abs() < f32::EPSILON,
            "shrinking past the bound clamps at the minimum: {}",
            view_state.pane_layout.inspector_width
        );
        assert_eq!(view_state.preferences.inspector_width, Some(view_state.pane_layout.inspector_width));

        view.update(cx, |view, cx| {
            view.preferences.navigation_on_right = Some(true);
            view.pane_layout.sidebar_width = 300.;
            cx.notify();
        });
        window.render_frame(cx);
        let initial_right_sidebar_width = view.read(cx).pane_layout.sidebar_width;
        let handle = window.find("resize-sidebar").bounds();
        let start = point(handle.center().x, handle.center().y);
        window.pointer_down(start, MouseButton::Left, cx);
        window.pointer_move(point(start.x - px(6.), start.y), Some(MouseButton::Left), cx);
        window.pointer_move(point(start.x - px(40.), start.y), Some(MouseButton::Left), cx);
        window.pointer_up(point(start.x - px(40.), start.y), MouseButton::Left, cx);
        assert!(
            view.read(cx).pane_layout.sidebar_width > initial_right_sidebar_width + 30.
                && view.read(cx).pane_layout.sidebar_width < initial_right_sidebar_width + 50.,
            "moving the right navigation edge left grows it: {}",
            view.read(cx).pane_layout.sidebar_width
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn pane_splitters_expose_accessibility_and_keyboard_resize(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| view.preferences.navigation_on_right = Some(false));
        window.render_frame(cx);
        let splitter = window.find("resize-sidebar");
        assert_eq!(splitter.role(), Some(gpui_kit::Role::Splitter));
        assert_eq!(splitter.label(), Some("Resize navigation"));

        for _ in 0..128 {
            if view.read(cx).pane_layout.sidebar_resize_focus.is_focused(window) {
                break;
            }
            window.press("tab", cx);
            window.render_frame(cx);
        }
        assert!(
            view.read(cx).pane_layout.sidebar_resize_focus.is_focused(window),
            "Tab reaches the sidebar splitter"
        );
        window.press("right", cx);
        assert_eq!(view.read(cx).pane_layout.sidebar_width, 280.);
        window.press("shift-right", cx);
        assert_eq!(view.read(cx).pane_layout.sidebar_width, 330.);
        window.press("left", cx);
        assert_eq!(view.read(cx).pane_layout.sidebar_width, 320.);
        assert_eq!(view.read(cx).preferences.sidebar_width, Some(320.));
        window.click("resize-sidebar", cx);
        assert!(
            view.read(cx).pane_layout.sidebar_resize_focus.is_focused(window),
            "pointer interaction focuses the splitter"
        );

        for _ in 0..128 {
            if view.read(cx).inspector.inspector_resize_focus.is_focused(window) {
                break;
            }
            window.press("tab", cx);
            window.render_frame(cx);
        }
        assert!(
            view.read(cx).inspector.inspector_resize_focus.is_focused(window),
            "Tab reaches the inspector splitter"
        );
        window.press("left", cx);
        assert_eq!(view.read(cx).pane_layout.inspector_width, 484.);
        window.press("shift-right", cx);
        assert_eq!(view.read(cx).pane_layout.inspector_width, 434.);
        assert_eq!(view.read(cx).preferences.inspector_width, Some(434.));
    })
    .unwrap();
}

#[gpui_kit::test]
fn pane_splitter_assistive_set_value_resizes_persists_and_clamps(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        // Same no-dispatch constraint as the assistive step test: drive the
        // exact method the SetValue handler calls, with its persist flag.
        let edge = super::super::ResizeEdge::Sidebar;
        view.update(cx, |view, _| assert!(view.set_pane_size(edge, 300., true)));
        assert_eq!(view.read(cx).pane_layout.sidebar_width, 300.);
        assert_eq!(crate::desktop::preferences::Preferences::load().sidebar_width, Some(300.));
        view.update(cx, |view, _| {
            assert!(view.set_pane_size(edge, 10_000., true), "oversized set still moves");
            assert!(!view.set_pane_size(edge, 10_000., true), "at-maximum set is a no-op");
        });
        assert_eq!(view.read(cx).pane_layout.sidebar_width.to_bits(), super::super::MAX_PANE_WIDTH.to_bits());
        assert_eq!(crate::desktop::preferences::Preferences::load().sidebar_width, Some(super::super::MAX_PANE_WIDTH));
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn held_splitter_arrow_defers_the_preferences_write_until_release(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| view.preferences.navigation_on_right = Some(false));
        window.render_frame(cx);
        for _ in 0..128 {
            if view.read(cx).pane_layout.sidebar_resize_focus.is_focused(window) {
                break;
            }
            window.press("tab", cx);
            window.render_frame(cx);
        }
        assert!(
            view.read(cx).pane_layout.sidebar_resize_focus.is_focused(window),
            "Tab reaches the sidebar splitter"
        );

        for _ in 0..5 {
            window.key_down("right", true, cx);
        }
        assert_eq!(view.read(cx).pane_layout.sidebar_width, 320., "key repeat keeps resizing the pane");
        assert_eq!(
            view.read(cx).preferences.sidebar_width,
            None,
            "five key-downs must not cause five fsync-backed preference writes"
        );

        window.key_up("right", cx);
        assert_eq!(view.read(cx).preferences.sidebar_width, Some(320.));
        assert!(!view.read(cx).pane_layout.layout_save_pending, "release retires the deferred write");
    })
    .unwrap();
}

#[gpui_kit::test]
fn file_change_items_render_as_toggleable_diff_cards(cx: &mut TestAppContext) {
    use vtcode_desktop_protocol::ThreadEventNotification;
    use vtcode_exec_events::{
        FileChangeItem, FileUpdateChange, ItemCompletedEvent, PatchApplyStatus, PatchChangeKind, ThreadEvent,
        ThreadItem, ThreadItemDetails,
    };

    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.handle_thread_event(ThreadEventNotification {
                session_id: "session-d".to_string(),
                turn_id: Some("turn-1".to_string()),
                event: vtcode_exec_events::VersionedThreadEvent::new(ThreadEvent::ItemCompleted(ItemCompletedEvent {
                    item: ThreadItem {
                        context: None,
                        id: "change-1".to_string(),
                        details: ThreadItemDetails::FileChange(Box::new(FileChangeItem {
                            diff_incomplete: Some(false),
                            changes: vec![FileUpdateChange {
                                path: "src/main.rs".to_string(),
                                kind: PatchChangeKind::Update,
                                terminators_normalized: None,
                            }],
                            status: PatchApplyStatus::Completed,
                            unified_diff: Some("@@ -1,2 +1,3 @@\n context\n-old line\n+new line\n".to_string()),
                            additions: Some(1),
                            deletions: Some(1),
                        })),
                    },
                })),
            });
            let item = view.transcript.get(0).expect("diff row");
            assert_eq!(item.role, "diff");
            let diff = item.diff.as_ref().expect("structured diff payload");
            assert_eq!(diff.files.len(), 1);
            assert_eq!(diff.files[0].path, "src/main.rs");
            assert_eq!(diff.additions, Some(1));
            assert_eq!(diff.deletions, Some(1));
            assert!(!diff.failed);
            assert!(diff.patch.contains("+new line"));
        });
        window.render_frame(cx);

        // New diff cards arrive collapsed: the header summarizes the change
        // while the patch and its export stay one toggle away.
        assert!(!view.read(cx).transcript.get(0).unwrap().expanded, "diff collapsed by default");
        assert!(window.try_find("diff-lines-change-1").is_none());
        assert!(
            window.try_find("copy-patch-change-1").is_none(),
            "collapsed cards hide the export with the patch it copies"
        );

        window.click("diff-change-1", cx);
        assert!(view.read(cx).transcript.get(0).unwrap().expanded);
        assert!(window.try_find("diff-lines-change-1").is_some());
        window.click("copy-patch-change-1", cx);
        assert!(
            cx.read_from_clipboard().unwrap().text().unwrap().contains("+new line"),
            "copy patch must copy the raw unified diff"
        );

        let updated_patch = "@@ -1 +1 @@\n-old line\n+latest line\n";
        view.update(cx, |view, cx| {
            view.upsert_diff_card(
                "change-1".into(),
                &FileChangeItem {
                    diff_incomplete: Some(false),
                    changes: vec![FileUpdateChange {
                        path: "src/main.rs".into(),
                        kind: PatchChangeKind::Update,
                        terminators_normalized: None,
                    }],
                    status: PatchApplyStatus::Completed,
                    unified_diff: Some(updated_patch.into()),
                    additions: Some(1),
                    deletions: Some(1),
                },
            );
            cx.notify();
        });
        assert!(view.read(cx).transcript.get(0).unwrap().expanded, "streaming updates preserve the user's toggle");
        window.click("copy-patch-change-1", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some(updated_patch));

        // Collapsing again hides the patch view but keeps the card.
        window.click("diff-change-1", cx);
        assert!(!view.read(cx).transcript.get(0).unwrap().expanded);
        window.render_frame(cx);
        assert!(window.try_find("diff-lines-change-1").is_none());

        // Narrow-conversation regression: the header actions stay inside the
        // card (and clickable) even at the widest inspector setting, with the
        // title truncating instead of the buttons overflowing.
        view.update(cx, |view, cx| {
            view.pane_layout.inspector_width = crate::desktop::preferences::MAX_PANE_WIDTH;
            cx.notify();
        });
        window.render_frame(cx);
        window.click("diff-change-1", cx);
        assert!(view.read(cx).transcript.get(0).unwrap().expanded);
        assert!(window.try_find("diff-lines-change-1").is_some());
        window.click("copy-patch-change-1", cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some(updated_patch),
            "copy stays clickable at the narrowest conversation width"
        );
    })
    .unwrap();
}

#[test]
fn transcript_diff_classification_is_bounded_and_preserves_line_kinds() {
    // Git framing is skipped (the card's file rows already name each path)
    // while every visible kind still classifies.
    let patch = "diff --git a/file.rs b/file.rs\n--- a/file.rs\n+++ b/file.rs\n@@ -1 +1 @@\n-old\n+new\n context\n";
    let mut lines = super::super::ClassifiedDiffLines::new(patch);
    let classified = lines.by_ref().map(|line| (line.kind, line.text)).collect::<Vec<_>>();
    assert!(!lines.truncated);
    assert_eq!(
        classified,
        [
            (super::super::DiffLineKind::Hunk, "@@ -1 +1 @@"),
            (super::super::DiffLineKind::Removed, "-old"),
            (super::super::DiffLineKind::Added, "+new"),
            (super::super::DiffLineKind::Context, " context"),
        ]
    );

    // Framing-only patches yield nothing and never truncate.
    let mut lines = super::super::ClassifiedDiffLines::new("diff --git a/f b/f\n--- a/f\n+++ b/f\n");
    assert_eq!(lines.by_ref().count(), 0);
    assert!(!lines.truncated);

    let at_limit = (0..super::super::MAX_DIFF_LINES)
        .map(|index| format!("+line-{index}\n"))
        .collect::<String>();
    let mut lines = super::super::ClassifiedDiffLines::new(&at_limit);
    assert_eq!(lines.by_ref().count(), super::super::MAX_DIFF_LINES);
    assert!(!lines.truncated);

    // Asymmetric bounds: framing past the budget is free, one more visible
    // line truncates.
    let framed_at_limit = format!("{at_limit}--- a/f\n+++ b/f\n");
    let mut lines = super::super::ClassifiedDiffLines::new(&framed_at_limit);
    assert_eq!(lines.by_ref().count(), super::super::MAX_DIFF_LINES);
    assert!(!lines.truncated, "trailing framing must not truncate a fully-rendered patch");

    let oversized = (0..super::super::MAX_DIFF_LINES + 1)
        .map(|index| format!("+line-{index}\n"))
        .collect::<String>();
    let mut lines = super::super::ClassifiedDiffLines::new(&oversized);
    assert_eq!(lines.by_ref().count(), super::super::MAX_DIFF_LINES);
    assert!(lines.truncated);
}

#[gpui_kit::test]
fn measured_transcript_follows_tall_messages_and_preserves_scroll_away(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let scroller = cx.update(|cx| {
        view.update(cx, |view, _| {
            for index in 0..20 {
                view.transcript.push(TranscriptItem::new(
                    format!("message-{index}"),
                    "assistant".to_string(),
                    "VT Code".into(),
                    format!("Message {index}\n\n{}", "wrapped words ".repeat(index + 1)),
                ));
            }
            view.transcript.push(TranscriptItem::new(
                "stream".to_string(),
                "assistant".to_string(),
                "VT Code".into(),
                "A tall paragraph.\n\n".repeat(100),
            ));
            view.message_scroller.clone()
        })
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.within("pane-root").find_by_label("Conversation").role(), Some(gpui_kit::Role::Region));
        let last = window.find("transcript-row-stream").bounds();
        let viewport = window.find("transcript-scroll").bounds();
        assert!(last.size.height > viewport.size.height);
        assert!(last.bottom() <= viewport.bottom() + px(1.));
        assert!(last.bottom() >= viewport.bottom() - px(32.), "last={last:?}, viewport={viewport:?}");
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        // Positive pixel delta scrolls up, away from the tail.
        window.scroll("transcript-scroll", gpui_kit::ScrollDelta::Pixels(point(px(0.), px(120.))), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let anchor = scroller.read(cx).logical_scroll_top();
        assert!(!scroller.read(cx).is_following_tail());
        assert!(scroller.read(cx).is_scrolled_up());
        view.update(cx, |view, _| {
            view.append_or_update_item(
                "stream".to_string(),
                "assistant",
                "VT Code",
                &"Additional text.\n\n".repeat(150),
                false,
            );
        });
        window.render_frame(cx);
        let after = scroller.read(cx).logical_scroll_top();
        assert_eq!(after.item_ix, anchor.item_ix);
        assert!((after.offset_in_item - anchor.offset_in_item).abs() <= px(1.));
        assert_eq!(
            window
                .within("transcript-scroller")
                .find_by_label("Jump to latest message")
                .role(),
            Some(gpui_kit::Role::Button)
        );
        window.click((gpui_kit::ElementId::from("transcript-scroller"), "jump-to-latest"), cx);
        window.render_frame(cx);
        assert!(scroller.read(cx).is_following_tail());
    })
    .unwrap();
}

#[gpui_kit::test]
fn transcript_eviction_preserves_reader_anchor(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let scroller = cx.update(|cx| {
        view.update(cx, |view, _| {
            for index in 0..MAX_TRANSCRIPT_ITEMS {
                view.transcript.push(TranscriptItem::new(
                    index.to_string(),
                    "assistant".to_string(),
                    "VT Code".into(),
                    format!("Message {index}"),
                ));
            }
            view.message_scroller.clone()
        })
    });

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        scroller.update(cx, |state, cx| assert!(state.scroll_to_item(12, cx)));
        window.render_frame(cx);
        assert_eq!(scroller.read(cx).logical_scroll_top().item_ix, 12);

        view.update(cx, |view, _| {
            view.transcript.push(TranscriptItem::new(
                "newest".to_string(),
                "assistant".to_string(),
                "VT Code".into(),
                "Newest message".to_string(),
            ));
        });
        window.render_frame(cx);

        let anchor = scroller.read(cx).logical_scroll_top();
        assert_eq!(view.read(cx).transcript.get(anchor.item_ix).unwrap().id, "12");
        assert_eq!(scroller.read(cx).item_count(), MAX_TRANSCRIPT_ITEMS);
        assert!(!scroller.read(cx).is_following_tail());
    })
    .unwrap();
}

#[gpui_kit::test]
fn user_message_copy_action_copies_raw_prompt_text(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let source = "Summarize **these** changes";
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.transcript.push(TranscriptItem::new(
                "user-copy".to_string(),
                "user".to_string(),
                "You".into(),
                source.to_string(),
            ));
        });
        window.render_frame(cx);
        // Hidden until the row reveals on hover, matching assistant rows.
        assert!(window.try_find("copy-message-user-copy").is_none());
        window.hover("transcript-row-user-copy", cx);
        window.render_frame(cx);
        window.click("copy-message-user-copy", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some(source));
        assert_eq!(window.notifications(cx).len(), 1);
    })
    .unwrap();
}

#[gpui_kit::test]
fn rich_transcript_copy_actions_keep_raw_markdown_and_exact_code(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let source = "# Review\n\n**Bold** and <b>inline HTML</b>\n\n```rust\nfn sample() -> u8 { 7 }\n```";
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.transcript.push(TranscriptItem::new(
                "copy-test".to_string(),
                "assistant".to_string(),
                "VT Code".into(),
                source.to_string(),
            ));
        });
        window.render_frame(cx);
        // Message actions reveal on hover; keyboard users copy via the palette command.
        window.hover("transcript-row-copy-test", cx);
        window.render_frame(cx);
        window.click("copy-message-copy-test", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().as_deref(), Some(source));
        assert_eq!(window.notifications(cx).len(), 1);
        focus_element_by_tab(window, "copy-code", cx);
        window.press("space", cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap().trim_end(), "fn sample() -> u8 { 7 }");
        assert_eq!(window.notifications(cx).len(), 1);
    })
    .unwrap();
}

#[gpui_kit::test]
fn transcript_remeasures_wrapped_markdown_when_window_narrows(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let wide_height = cx
        .update_window(window, |_, window, cx| {
            view.update(cx, |view, _| {
                view.transcript.push(TranscriptItem::new(
                    "resize".to_string(),
                    "assistant".to_string(),
                    "VT Code".into(),
                    format!("## Summary\n\n{}", "A longer paragraph that wraps naturally. ".repeat(50)),
                ));
            });
            window.render_frame(cx);
            window.find("transcript-row-resize").bounds().size.height
        })
        .unwrap();

    cx.simulate_window_resize(window, size(px(720.), px(900.)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let row = window.find("transcript-row-resize").bounds();
        assert!(row.size.height > wide_height);
        let scroller = view.read(cx).message_scroller.clone();
        assert!(scroller.read(cx).is_following_tail());
        assert!(row.bottom() <= window.find("transcript-scroll").bounds().bottom() + px(1.));
    })
    .unwrap();
}

#[gpui_kit::test]
fn slash_theme_accepts_capitalized_ids_like_the_cli(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(4);
    view.update(cx, |view, _| {
        view.backend = Some(BackendHandle { commands });
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.composer_panel
                .composer
                .update(cx, |input, cx| input.set_value("/theme CIAPRE-DARK", window, cx));
            view.submit_prompt(window, cx);
        });
        window.render_frame(cx);
        assert_eq!(view.read(cx).theme_id, super::super::themes::ThemeId::ciapre::DARK);
        assert!(view.read(cx).error.is_none());

        view.update(cx, |view, cx| {
            view.composer_panel
                .composer
                .update(cx, |input, cx| input.set_value("/theme NoSuchTheme", window, cx));
            view.submit_prompt(window, cx);
        });
        window.render_frame(cx);
        assert_eq!(
            view.read(cx).theme_id,
            super::super::themes::ThemeId::ciapre::DARK,
            "unknown ids keep the active theme"
        );
        assert_eq!(
            view.read(cx).error.as_deref(),
            Some("Theme 'NoSuchTheme' is not available. Choose a theme from Appearance settings.")
        );
    })
    .unwrap();
}

#[test]
fn tool_titles_stay_dim_for_every_state() {
    for palette in super::super::themes::all_themes() {
        let mut colors = gpui_kit::component::theme::ThemeColor::default();
        colors.primary = palette.accent;
        colors.success = palette.success;
        colors.danger = palette.danger;
        colors.warning = palette.warning;
        colors.foreground = palette.foreground;
        colors.popover = palette.background;

        // Codex-style callouts: every state renders on the muted ramp so
        // primary prose keeps the column; state rides the icon shape and
        // status label instead. The dim tone stays AA-legible on every theme.
        for state in [
            ActivityState::Running,
            ActivityState::Completed,
            ActivityState::Failed,
            ActivityState::Interrupted,
            ActivityState::Other,
        ] {
            let tone = DesktopView::tool_row_title_color(state, colors);
            assert_eq!(tone, super::super::themes::muted_text(&colors), "{} dims {state:?} tool titles", palette.id);
            let ratio = super::super::themes::contrast_ratio(tone, colors.popover);
            assert!(ratio >= 4.5, "{}: {state:?} tool title unreadable ({ratio:.2})", palette.id);
        }
    }
}

#[test]
fn transcript_tool_icons_stay_monochrome() {
    for palette in super::super::themes::all_themes() {
        let mut colors = gpui_kit::component::theme::ThemeColor::default();
        colors.primary = palette.accent;
        colors.success = palette.success;
        colors.danger = palette.danger;
        colors.warning = palette.warning;
        colors.foreground = palette.foreground;
        colors.popover = palette.background;

        // Transcript callouts never take the semantic status colors: one dim
        // tone for every state, Codex-style. State rides the icon shape and
        // the status label instead.
        let tone = DesktopView::transcript_tool_icon_color(colors);
        assert_eq!(tone, super::super::themes::muted_text(&colors), "{} dims tool icons", palette.id);
        for semantic in [colors.primary, colors.success, colors.danger, colors.warning] {
            assert_ne!(tone, semantic, "{} keeps tool icons off the semantic ramp", palette.id);
        }
        let ratio = super::super::themes::contrast_ratio(tone, colors.popover);
        assert!(ratio >= 4.5, "{}: dimmed tool icon unreadable ({ratio:.2})", palette.id);
    }
}
