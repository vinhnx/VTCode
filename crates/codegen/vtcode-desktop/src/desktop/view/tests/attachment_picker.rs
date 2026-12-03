use super::*;

fn seed_workspace_files(view: &Entity<DesktopView>, cx: &mut TestAppContext, workspace: &Path) {
    view.update(cx, |view, _| {
        view.workspace = Some(workspace.to_path_buf());
        view.workspace_files.files = vec![
            FileEntry {
                rel_path: "notes.md".into(),
                depth: 0,
                is_dir: false,
            },
            FileEntry {
                rel_path: "shot.png".into(),
                depth: 0,
                is_dir: false,
            },
            FileEntry { rel_path: "src".into(), depth: 0, is_dir: true },
        ];
        view.workspace_files.file_directory_paths = std::sync::Arc::new(
            view.workspace_files
                .files
                .iter()
                .filter(|entry| entry.is_dir)
                .map(|entry| entry.rel_path.clone())
                .collect(),
        );
    });
}

#[gpui_kit::test]
fn attachment_picker_opens_with_workspace_tree(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(
            view.read(cx).attachment_panel.attachment_picker.is_some(),
            "picker state must be open after open_attachment_picker"
        );
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Children of the anchored popover resolve in the test tree; the
        // focus-trap wrapper consumes the root id itself.
        assert!(window.try_find("attachment-picker-tabs").is_some(), "tabs render");
        assert_eq!(
            window
                .within("attachment-picker-tabs")
                .find_all_by_role(gpui_kit::Role::Tab)
                .len(),
            2,
            "workspace and computer tabs mount"
        );
        assert!(window.try_find("picker-file-list").is_some(), "the workspace tab shows a file tree");
        assert!(window.try_find("picker-file-notes.md").is_some(), "workspace file rows render");
        assert!(window.try_find("picker-file-shot.png").is_some());
        assert!(window.try_find("picker-file-src").is_some(), "directories render as collapsed rows");
    })
    .unwrap();
}

#[gpui_kit::test]
fn attachment_picker_indents_nested_entries(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    view.update(cx, |view, _| {
        view.workspace_files.files.push(FileEntry {
            rel_path: "src/nested.rs".into(),
            depth: 1,
            is_dir: false,
        });
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("picker-file-src", cx);
        window.render_frame(cx);
        assert!(
            window.find("picker-file-label-src/nested.rs").bounds().origin.x
                > window.find("picker-file-label-src").bounds().origin.x
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn attachment_picker_rows_toggle_attachments(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    std::fs::write(workspace.path().join("notes.md"), "hello").unwrap();
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("picker-file-notes.md", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        let state = view.read(cx);
        assert_eq!(state.attachment_panel.attachments.len(), 1, "clicking a row attaches the file");
        assert_eq!(state.attachment_panel.attachments[0].path, "notes.md");
        assert!(state.attachment_panel.attachment_picker.is_some(), "the picker stays open for multi-attach");
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("picker-file-notes.md").label(),
            Some("File: notes.md (attached)"),
            "attached state joins the spoken row label"
        );
    })
    .unwrap();
    // A second click detaches; the check needs no separate remove control.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("picker-file-notes.md", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert!(view.read(cx).attachment_panel.attachments.is_empty(), "clicking an attached row detaches it");
    });
    // Enter runs the same toggle through the real tree key context. The
    // click above focused the tree; selection is set explicitly because
    // headless clicks carry no native selection update.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("picker-file-notes.md").label(), Some("File: notes.md"));
        view.update(cx, |view, cx| {
            view.attachment_panel
                .picker_tree
                .update(cx, |tree, cx| tree.set_selected_index(Some(0), cx));
        });
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    // Attaching settles on the background executor, like the click path.
    cx.run_until_parked();
    cx.update(|cx| {
        let state = view.read(cx);
        assert_eq!(state.attachment_panel.attachments.len(), 1, "Enter attaches the selected row");
        assert_eq!(state.attachment_panel.attachments[0].path, "notes.md");
    });
}

#[gpui_kit::test]
fn attachment_picker_computer_tab_hands_off_to_native_picker(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    view.update(cx, |view, _| {
        view.workspace_files.test_launch_intercept = Some(TestLaunchIntercept::default());
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.within("attachment-picker-tabs").click(1usize, cx);
        window.render_frame(cx);
        assert!(window.try_find("picker-choose-files").is_some(), "the computer tab offers the native picker");
        window.click("picker-choose-files", cx);
    })
    .unwrap();
    cx.update(|cx| {
        assert!(
            view.read(cx).attachment_panel.attachment_picker.is_none(),
            "choosing from this computer closes the picker before the native dialog"
        );
    });
}

#[gpui_kit::test]
fn escape_dismisses_the_attachment_picker_and_restores_focus(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(
            view.read(cx)
                .composer_panel
                .composer
                .read(cx)
                .focus_handle(cx)
                .is_focused(window),
            "dismissal restores composer focus"
        );
    })
    .unwrap();
    cx.update(|cx| {
        assert!(view.read(cx).attachment_panel.attachment_picker.is_none(), "Escape closes the picker");
    });
}

#[gpui_kit::test]
fn attachment_picker_shows_an_empty_state_without_files(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    view.update(cx, |view, _| {
        view.workspace_files.files.clear();
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("attachment-picker-tabs").is_some(), "the empty picker stays mounted");
        assert!(window.try_find("picker-files-empty").is_some(), "the empty picker names its state");
        assert!(window.try_find("picker-file-notes.md").is_none());
    })
    .unwrap();
    cx.update(|cx| {
        assert!(view.read(cx).attachment_panel.attachment_picker.is_some(), "the empty picker stays open");
    });
}

#[gpui_kit::test]
fn attachment_picker_filter_narrows_to_file_hits(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // `set_value` emits no Change headless, so the subscription handler
        // runs explicitly, like the inspector filter test.
        view.update(cx, |view, cx| {
            view.attachment_panel
                .picker_filter_input
                .update(cx, |input, cx| input.set_value("notes", window, cx));
            view.rebuild_picker_tree(cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("picker-file-notes.md").is_some());
        assert!(window.try_find("picker-file-shot.png").is_none());
        assert!(window.try_find("picker-file-src").is_none());
        assert_eq!(window.find("picker-file-filter-count").label(), Some("1 of 2 shown"));
        view.update(cx, |view, cx| {
            view.attachment_panel
                .picker_filter_input
                .update(cx, |input, cx| input.set_value("src", window, cx));
            view.rebuild_picker_tree(cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("picker-file-src").is_none(), "directories never rank as attachable hits");
        view.update(cx, |view, cx| {
            view.attachment_panel
                .picker_filter_input
                .update(cx, |input, cx| input.set_value("zzz-no-match", window, cx));
            view.rebuild_picker_tree(cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("picker-file-filter-empty").is_some(), "misses name their state");
        view.update(cx, |view, cx| {
            view.attachment_panel
                .picker_filter_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            view.rebuild_picker_tree(cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("picker-file-notes.md").is_some());
        assert!(window.try_find("picker-file-shot.png").is_some());
        assert!(window.try_find("picker-file-src").is_some(), "clearing restores the hierarchy");
    })
    .unwrap();
}

#[gpui_kit::test]
fn workspace_switch_clears_picker_rows_until_rescan(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let other = tempfile::TempDir::new().expect("other workspace");
    let (window, view) = open_desktop(cx);
    let (commands, _requests) = tokio::sync::mpsc::channel(8);
    seed_workspace_files(&view, cx, workspace.path());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.backend = Some(BackendHandle { commands });
            view.open_attachment_picker(window, cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("picker-file-notes.md").is_some());
        // No parking after the switch: the cleared state must hold across
        // the async rescan gap.
        view.update(cx, |view, cx| view.prepare_workspace(other.path(), cx));
        window.render_frame(cx);
        assert!(window.try_find("picker-file-notes.md").is_none(), "switch clears picker rows");
        assert!(window.try_find("picker-files-empty").is_some(), "cleared picker names its state");
    })
    .unwrap();
    cx.update(|cx| {
        let state = view.read(cx);
        assert!(state.attachment_panel.attachment_picker.is_some(), "the picker survives the switch");
        assert!(state.workspace_files.file_search_hit_count.is_none());
        assert!(state.attachment_panel.picker_search_hit_count.is_none());
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn picker_source_tabs_move_with_arrow_and_home_end_keys(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        view.read(cx).attachment_panel.picker_tab_focus.clone().focus(window, cx);
        window.press("right", cx);
        window.render_frame(cx);
        assert!(window.try_find("picker-choose-files").is_some(), "Right selects This computer");
        window.press("left", cx);
        window.render_frame(cx);
        assert!(window.try_find("picker-file-list").is_some(), "Left returns to the workspace tree");
        window.press("end", cx);
        window.render_frame(cx);
        assert!(window.try_find("picker-choose-files").is_some(), "End selects the last source");
        window.press("home", cx);
        window.render_frame(cx);
        assert!(window.try_find("picker-file-list").is_some(), "Home selects the first source");
    })
    .unwrap();
}

#[gpui_kit::test]
fn picker_source_tabs_remain_usable_at_large_font_size(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let (window, view) = open_desktop_sized(cx, 600., 700.);
    seed_workspace_files(&view, cx, workspace.path());
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        gpui_kit::component::theme::Theme::update(cx, |theme| theme.font_size = px(24.));
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
        window.render_frame(cx);
        view.read(cx).attachment_panel.picker_tab_focus.clone().focus(window, cx);
        for (key, selected, expected) in [("end", 1usize, "picker-choose-files"), ("home", 0, "picker-file-list")] {
            window.press(key, cx);
            window.render_frame(cx);
            assert!(window.try_find(expected).is_some(), "{key} must select the corresponding source");
            let wrapper = window.find("attachment-picker-tabs").bounds();
            let tab = window.within("attachment-picker-tabs").find(selected).bounds();
            let content = window
                .within("attachment-picker-tabs")
                .within(selected)
                .find("tab-content")
                .bounds();
            assert!(
                tab.left() >= wrapper.left() && tab.right() <= wrapper.right(),
                "selected source must fit in the picker: tab={tab:?}, wrapper={wrapper:?}"
            );
            assert!(content.size.height >= px(26.25), "zoomed source label must fit: {content:?}");
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn clicking_a_picker_tab_arms_arrow_navigation(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.within("attachment-picker-tabs").click(1usize, cx);
        window.render_frame(cx);
        assert!(
            view.read(cx).attachment_panel.picker_tab_focus.is_focused(window),
            "clicking a tab must focus the choice wrapper so arrow keys work"
        );
        window.press("left", cx);
        window.render_frame(cx);
        assert!(window.try_find("picker-file-list").is_some(), "Left returns to the workspace tree after a click");
    })
    .unwrap();
}

#[gpui_kit::test]
fn attachment_picker_contains_tab_focus_on_both_tabs(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Kit-owned tab ids are not stable endpoints, so pin containment
        // like the palette test: Tab and Shift-Tab never leave the picker.
        // Clicking each tab first plants focus inside the trapped scope.
        for tab in [0usize, 1usize] {
            window.within("attachment-picker-tabs").click(tab, cx);
            window.render_frame(cx);
            for key in ["tab", "tab", "shift-tab", "shift-tab"] {
                window.press(key, cx);
                window.render_frame(cx);
                assert!(
                    view.read(cx)
                        .attachment_panel
                        .attachment_picker_focus
                        .contains_focused(window, cx),
                    "{key} stays inside the picker on tab {tab}"
                );
            }
        }
        assert!(window.try_find("picker-choose-files").is_some(), "the computer tab renders");
    })
    .unwrap();
}

#[gpui_kit::test]
fn attachment_picker_home_end_move_selection_without_toggling(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temporary workspace");
    std::fs::write(workspace.path().join("notes.md"), "hello").expect("write notes");
    let (window, view) = open_desktop(cx);
    seed_workspace_files(&view, cx, workspace.path());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_attachment_picker(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        // Clicking a row focuses the picker tree (and attaches that file).
        window.click("picker-file-notes.md", cx);
        window.render_frame(cx);
        let tree = view.read(cx).attachment_panel.picker_tree.clone();
        let selected = |app: &gpui_kit::App| tree.read(app).selected_item().map(|item| item.id.to_string());
        assert_eq!(selected(cx).as_deref(), Some("notes.md"), "click selects the row");

        window.press("end", cx);
        assert_eq!(selected(cx).as_deref(), Some("src"), "End reaches the last row");
        window.press("home", cx);
        assert_eq!(selected(cx).as_deref(), Some("notes.md"), "Home returns to the first row");
    })
    .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(view.read(cx).attachment_panel.attachments.len(), 1, "edge jumps never toggle attachments");
    });
}
