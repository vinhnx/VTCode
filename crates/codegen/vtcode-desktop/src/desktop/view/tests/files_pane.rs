//! Files tab: listing, filtering, previews, rename, trash, and the freshness
//! of the listing and branch after an agent turn.

use super::super::SidePaneTab;
use super::super::files_pane_state::OpenFileContent;
use super::*;

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::TempDir::new().unwrap();
    let root = dir.path().join("workspace");
    std::fs::create_dir_all(root.join("src/deep")).unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/topic\n").unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(root.join("src/deep/util.rs"), "// util\n").unwrap();
    std::fs::write(root.join("notes.md"), "notes\n").unwrap();
    std::fs::write(root.join("data.bin"), b"a\0b").unwrap();
    (dir, root)
}

fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
}

fn open_files(cx: &mut TestAppContext, root: &Path) -> (AnyWindowHandle, Entity<DesktopView>) {
    cx.executor().allow_parking();
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(root.to_path_buf());
            view.workspace_disk_changed(cx);
            view.open_side_pane_tab(SidePaneTab::Files, window, cx);
        });
    })
    .unwrap();
    frame(cx, window);
    (window, view)
}

#[gpui_kit::test]
fn the_tree_filters_and_opens_a_file_in_place(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| {
        assert!(window.find("file-row-src").visible());
        assert!(window.try_find("file-row-src/main.rs").is_none(), "folders start closed");
        let filter = view.read(cx).files_pane.filter.clone();
        filter.update(cx, |filter, cx| filter.set_value("util", window, cx));
    })
    .unwrap();
    // `set_value` is silent, so replay what typing emits.
    view.update(cx, |view, cx| view.files_pane.rebuild_tree(None, cx));
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("file-row-notes.md").is_none());
        window.click("file-row-src/deep/util.rs", cx);
    })
    .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert_eq!(window.find("open-file-path").label().unwrap(), "src/deep/util.rs");
        assert!(window.find("open-file-text").visible());
        assert!(window.find("conversation-column").visible(), "the conversation stays beside it");
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.try_find("open-file").is_none());
        assert!(window.find("file-row-src/deep/util.rs").visible(), "back to the same filtered list");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_binary_file_says_it_cannot_be_previewed(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, _) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| window.click("file-row-data.bin", cx))
        .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.find("open-file-unavailable").label().unwrap().contains("data.bin"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn escape_in_the_composer_leaves_an_open_file_alone(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| window.click("file-row-notes.md", cx))
        .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.focus_composer(window, cx));
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(window.find("open-file").visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn renaming_a_folder_carries_expansion_attachments_and_the_open_file(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let _new = view.files_pane.expanded.insert("src".into());
            view.files_pane.rebuild_tree(Some("src".into()), cx);
            view.attachment_panel.attachments.push(vtcode_desktop_protocol::TurnAttachment {
                path: "src/main.rs".into(),
                text: "fn main() {}".into(),
            });
        });
        window.render_frame(cx);
        view.update(cx, |view, cx| view.files_pane.tree.update(cx, |tree, cx| tree.focus(window, cx)));
        window.render_frame(cx);
        window.press("f2", cx);
        window.render_frame(cx);
        assert!(window.find("file-rename").visible());
        let input = view.read(cx).files_pane.rename.as_ref().unwrap().input.clone();
        input.update(cx, |input, cx| input.set_value("lib", window, cx));
        window.press("enter", cx);
    })
    .unwrap();
    frame(cx, window);
    assert!(root.join("lib/main.rs").is_file());
    view.read_with(cx, |view, cx| {
        assert!(view.files_pane.rename.is_none());
        assert_eq!(view.attachment_panel.attachments[0].path, "lib/main.rs");
        assert_eq!(view.files_pane.selected_path(cx).as_deref(), Some("lib"));
    });
    cx.update_window(window, |_, window, _| {
        assert!(window.find("file-row-lib/main.rs").visible(), "the folder is still open");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_rejected_rename_keeps_the_form_and_the_file(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    for (name, reason) in [("a/b", "invalid"), ("data.bin", "taken")] {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.files_pane.rebuild_tree(Some("notes.md".into()), cx);
                view.files_pane.tree.update(cx, |tree, cx| tree.focus(window, cx));
            });
            window.render_frame(cx);
            window.press("f2", cx);
            window.render_frame(cx);
            let input = view.read(cx).files_pane.rename.as_ref().unwrap().input.clone();
            input.update(cx, |input, cx| input.set_value(name, window, cx));
            window.click("file-rename-commit", cx);
        })
        .unwrap();
        frame(cx, window);
        cx.update_window(window, |_, window, cx| {
            assert!(window.find("file-rename-error").visible(), "{reason}");
            window.press("escape", cx);
            window.render_frame(cx);
            assert!(window.try_find("file-rename").is_none(), "Escape cancels the rename first");
        })
        .unwrap();
    }
    assert_eq!(std::fs::read_to_string(root.join("notes.md")).unwrap(), "notes\n");
}

#[gpui_kit::test]
fn a_confirmed_delete_moves_to_the_trash_and_closes_the_file(cx: &mut TestAppContext) {
    let (dir, root) = fixture();
    let trash = dir.path().join("trash");
    std::fs::create_dir(&trash).unwrap();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| window.click("file-row-notes.md", cx))
        .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.files_pane.test_trash = Some(trash.clone());
            view.delete_file_after_confirm(dir.path().join("other"), "notes.md".into(), window, cx);
        });
    })
    .unwrap();
    frame(cx, window);
    assert!(root.join("notes.md").is_file(), "a prompt from another workspace does nothing");
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.delete_file_after_confirm(root.clone(), "notes.md".into(), window, cx));
    })
    .unwrap();
    frame(cx, window);
    assert!(trash.join("notes.md").is_file());
    cx.update_window(window, |_, window, _| {
        assert!(window.try_find("open-file").is_none());
        assert!(window.try_find("file-row-notes.md").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_listing_and_branch_follow_the_disk_after_a_turn(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    assert_eq!(view.read_with(cx, |view, _| view.git_branch.clone()).as_deref(), Some("topic"));
    std::fs::write(root.join("created.rs"), "").unwrap();
    std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/next\n").unwrap();
    view.update(cx, |view, cx| view.workspace_disk_changed(cx));
    frame(cx, window);
    assert_eq!(view.read_with(cx, |view, _| view.git_branch.clone()).as_deref(), Some("next"));
    cx.update_window(window, |_, window, _| assert!(window.find("file-row-created.rs").visible()))
        .unwrap();
}

#[gpui_kit::test]
fn mentioning_a_file_keeps_the_draft(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.replace_composer_text("Explain", window, cx);
            view.mention_file("src/main.rs", window, cx);
            assert_eq!(view.composer_panel.composer.read(cx).value().as_ref(), "Explain @src/main.rs ");
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_workspace_change_drops_the_previous_listing(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| window.click("file-row-notes.md", cx))
        .unwrap();
    frame(cx, window);
    view.update(cx, |view, cx| {
        assert!(matches!(
            view.files_pane.open_files.get("notes.md").map(|open| &open.content),
            Some(OpenFileContent::Text { truncated: false, .. })
        ));
        view.files_pane.clear_workspace(cx);
        assert!(view.files_pane.open_files.is_empty());
        assert!(view.files_pane.entries.is_empty());
        assert!(view.files_pane.stale && !view.files_pane.scanned);
    });
}

#[gpui_kit::test]
fn enter_opens_and_closes_a_folder(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, _) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| {
        // Opening the tab puts focus on the first row, `src`.
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.find("file-row-src/main.rs").visible());
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(window.try_find("file-row-src/main.rs").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_open_file_follows_the_disk_after_a_turn(cx: &mut TestAppContext) {
    fn shown(view: &DesktopView, cx: &gpui_kit::App) -> Option<String> {
        match view.files_pane.open_files.get("notes.md").map(|open| &open.content) {
            Some(OpenFileContent::Text { viewer, .. }) => {
                let lines = viewer.read(cx).files()[0].source_lines().map(|(_, text)| text.to_string());
                Some(lines.collect::<Vec<_>>().join("\n"))
            }
            _ => None,
        }
    }
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| window.click("file-row-notes.md", cx))
        .unwrap();
    frame(cx, window);
    assert_eq!(view.read_with(cx, shown).as_deref(), Some("notes"));
    std::fs::write(root.join("notes.md"), "edited by the agent\nmore\n").unwrap();
    view.update(cx, |view, cx| {
        view.workspace_disk_changed(cx);
        cx.notify();
    });
    frame(cx, window);
    assert_eq!(view.read_with(cx, shown).as_deref(), Some("edited by the agent\nmore"));
    std::fs::remove_file(root.join("notes.md")).unwrap();
    view.update(cx, |view, cx| {
        view.workspace_disk_changed(cx);
        cx.notify();
    });
    frame(cx, window);
    cx.update_window(window, |_, window, _| {
        assert!(window.find("open-file-unavailable").visible(), "a deleted file must not keep its old text");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_finished_rename_or_delete_leaves_focus_where_the_user_went(cx: &mut TestAppContext) {
    let (dir, root) = fixture();
    let trash = dir.path().join("trash");
    std::fs::create_dir(&trash).unwrap();
    let (window, view) = open_files(cx, &root);
    let composer_focused = |view: &Entity<DesktopView>, window: &gpui_kit::Window, cx: &gpui_kit::App| {
        view.read(cx)
            .composer_panel
            .composer
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    };
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.files_pane.rebuild_tree(Some("notes.md".into()), cx));
        window.render_frame(cx);
        window.press("f2", cx);
        window.render_frame(cx);
        let input = view.read(cx).files_pane.rename.as_ref().unwrap().input.clone();
        input.update(cx, |input, cx| input.set_value("renamed.md", window, cx));
        window.press("enter", cx);
        view.update(cx, |view, cx| view.focus_composer(window, cx));
    })
    .unwrap();
    frame(cx, window);
    assert!(root.join("renamed.md").is_file());
    cx.update_window(window, |_, window, cx| {
        assert!(composer_focused(&view, window, cx), "the rename took focus back");
        window.click("file-row-renamed.md", cx);
    })
    .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.files_pane.test_trash = Some(trash.clone());
            view.delete_file_after_confirm(root.clone(), "renamed.md".into(), window, cx);
            view.focus_composer(window, cx);
        });
    })
    .unwrap();
    frame(cx, window);
    assert!(trash.join("renamed.md").is_file());
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("open-file").is_none());
        assert!(composer_focused(&view, window, cx), "the delete took focus back");
    })
    .unwrap();
}

#[gpui_kit::test]
fn back_from_a_file_opened_by_its_menu_returns_to_the_tree(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| window.right_click("file-row-notes.md", cx))
        .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.find("popup-menu").visible());
        window.press("down", cx);
        window.press("enter", cx);
    })
    .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert_eq!(window.find("open-file-path").label().unwrap(), "notes.md");
        window.press("escape", cx);
    })
    .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.try_find("open-file").is_none());
        assert!(view.read(cx).files_pane.tree.focus_handle(cx).is_focused(window));
    })
    .unwrap();
}

fn file_tabs(view: &DesktopView) -> Vec<String> {
    view.side_pane.file_paths().map(ToString::to_string).collect()
}

fn open_path(view: &Entity<DesktopView>, path: &str, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    view.update(cx, |view, cx| view.open_file(path.into(), window, cx));
    window.render_frame(cx);
}

#[gpui_kit::test]
fn opening_files_reuses_one_tab_until_it_is_kept(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| {
        open_path(&view, "notes.md", window, cx);
        open_path(&view, "src/main.rs", window, cx);
        assert_eq!(file_tabs(view.read(cx)), ["src/main.rs"], "the preview tab is reused");
        view.update(cx, |view, cx| view.keep_file_open("src/main.rs", cx));
        open_path(&view, "notes.md", window, cx);
        assert_eq!(file_tabs(view.read(cx)), ["src/main.rs", "notes.md"]);
        open_path(&view, "src/main.rs", window, cx);
        assert_eq!(file_tabs(view.read(cx)), ["src/main.rs", "notes.md"], "an open file keeps its tab");
        assert_eq!(view.read(cx).files_pane.open_files.len(), 2);
        window.click("side-pane-close-file:src/main.rs", cx);
        window.render_frame(cx);
        assert_eq!(view.read(cx).files_pane.open_files.len(), 1, "closing drops the contents");
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::File("notes.md".into())));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_file_link_opens_the_file_at_its_line(cx: &mut TestAppContext) {
    use crate::desktop::markdown::OpenFileLink;
    let (_dir, root) = fixture();
    let text = (1..=40).map(|line| format!("line {line}\n")).collect::<String>();
    std::fs::write(root.join("long.md"), text).unwrap();
    let (window, view) = open_files(cx, &root);
    let link = |path: String, line| OpenFileLink { path, line };
    cx.update_window(window, |_, window, cx| {
        // Absolute, as an agent often writes it. A line means the source.
        let path = root.join("long.md").display().to_string();
        window.dispatch_action(Box::new(link(path, Some(31))), cx);
    })
    .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.find("open-file-text").visible());
        let state = view.read(cx);
        assert!(state.side_pane_shows(&SidePaneTab::File("long.md".into())));
        let Some(OpenFileContent::Text { viewer, .. }) =
            state.files_pane.open_files.get("long.md").map(|open| &open.content)
        else {
            panic!("the file is text");
        };
        let selected = viewer.read(cx).selected_lines().expect("the line is marked");
        assert_eq!(selected.start(), 31);

        view.update(cx, |view, cx| view.open_file_link(&link("/etc/hosts".into(), None), window, cx));
        assert_eq!(file_tabs(view.read(cx)), ["long.md"], "a file outside the workspace opens nothing");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_link_that_leaves_through_a_symlink_shows_nothing(cx: &mut TestAppContext) {
    let (dir, root) = fixture();
    std::fs::write(dir.path().join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("alias.txt")).unwrap();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| open_path(&view, "alias.txt", window, cx))
        .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, _| assert!(window.find("open-file-unavailable").visible()))
        .unwrap();
}

#[gpui_kit::test]
fn markdown_shows_a_preview_with_its_source_one_press_away(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| open_path(&view, "notes.md", window, cx))
        .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.find("open-file-preview").visible());
        window.click("open-file-source", cx);
        window.render_frame(cx);
        assert!(window.find("open-file-text").visible());
        window.click("open-file-copy", cx);
        assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()).as_deref(), Some("notes\n"));
        open_path(&view, "src/main.rs", window, cx);
        assert!(window.try_find("open-file-source").is_none(), "code has no preview");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_tree_docks_beside_a_file_only_when_it_fits(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| {
        open_path(&view, "src/main.rs", window, cx);
        assert!(window.try_find("open-file-tree").is_none(), "the default pane is too narrow");
        window.click("open-file-tree-toggle", cx);
        window.render_frame(cx);
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Files));
        assert_eq!(view.read(cx).files_pane.selected_path(cx).as_deref(), Some("src/main.rs"));

        open_path(&view, "src/main.rs", window, cx);
        view.update(cx, |view, _| view.side_pane.maximized = true);
        window.render_frame(cx);
        assert!(window.find("open-file-tree").visible());
        window.click("open-file-tree-toggle", cx);
        window.render_frame(cx);
        assert!(window.try_find("open-file-tree").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn renaming_a_folder_moves_its_open_files(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| {
        open_path(&view, "src/main.rs", window, cx);
        std::fs::rename(root.join("src"), root.join("lib")).unwrap();
        view.update(cx, |view, cx| view.finish_file_rename("src", Ok("lib".into()), window, cx));
    })
    .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert_eq!(window.find("open-file-path").label(), Some("lib/main.rs"));
        assert!(window.find("open-file-text").visible());
        assert_eq!(view.read(cx).files_pane.preview.as_deref(), Some("lib/main.rs"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn file_tabs_return_after_a_restart_and_go_with_the_workspace(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| {
        open_path(&view, "src/main.rs", window, cx);
        view.update(cx, |view, _| {
            let mut saved = crate::desktop::preferences::Preferences::default();
            view.side_pane.save_to(&mut saved);
            saved.side_pane_tabs.as_mut().unwrap().extend([
                "file:../up".into(),
                "file:/etc/hosts".into(),
                "file:".into(),
            ]);
            view.files_pane.open_files.clear();
            view.side_pane.restore(&saved);
            assert_eq!(file_tabs(view), ["src/main.rs"], "damaged ids are dropped");
        });
    })
    .unwrap();
    frame(cx, window);
    cx.update_window(window, |_, window, cx| {
        assert!(window.find("open-file-text").visible(), "a restored tab reads its file when shown");
        view.update(cx, |view, cx| view.prepare_workspace(&root.join("src"), cx));
        assert!(file_tabs(view.read(cx)).is_empty(), "the paths belong to the old workspace");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_file_opens_in_the_app_that_was_chosen(cx: &mut TestAppContext) {
    use crate::desktop::files::launch_test_support::take_launches;
    use crate::desktop::preferences::{ExternalEditor, FileOpenDestination};
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    view.update(cx, |view, cx| {
        view.files_pane.installed_apps = vec![ExternalEditor::Xcode];
        let offered = view.file_destinations();
        assert!(offered.contains(&FileOpenDestination::Xcode) && !offered.contains(&FileOpenDestination::VsCode));
        view.open_file_in("src/main.rs".into(), ExternalEditor::Xcode, cx);
    });
    frame(cx, window);
    let target = vtcode_commons::canonicalize(root.join("src/main.rs"))
        .unwrap()
        .display()
        .to_string();
    assert_eq!(take_launches(), [["-b".to_owned(), "com.apple.dt.Xcode".into(), target]]);
}

/// The tree marks the file on screen, whichever way its tab came forward.
#[gpui_kit::test]
fn the_tree_selection_follows_the_active_file_tab(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    std::fs::create_dir(root.join("docs")).unwrap();
    std::fs::write(root.join("docs/guide.md"), "# Guide\n").unwrap();
    let (window, view) = open_desktop(cx);
    let saved: crate::desktop::preferences::Preferences = serde_json::from_value(json!({
        "sidePaneOpen": true,
        "sidePaneTabs": ["file:docs/guide.md", "file:src/main.rs"],
        "sidePaneActive": "file:src/main.rs",
    }))
    .unwrap();
    view.update(cx, |view, cx| {
        view.workspace = Some(root.clone());
        view.side_pane.restore(&saved);
        cx.notify();
    });
    frame(cx, window);
    frame(cx, window);
    let selected = |cx: &mut TestAppContext| view.read_with(cx, |view, cx| view.files_pane.selected_path(cx));
    assert_eq!(selected(cx).as_deref(), Some("src/main.rs"), "a restored tab, once the first scan lands");

    let guide = SidePaneTab::File("docs/guide.md".into());
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_side_pane_tab(guide.clone(), window, cx));
    })
    .unwrap();
    assert_eq!(selected(cx).as_deref(), Some("docs/guide.md"), "a tab picked in the strip");

    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.close_side_pane_tab(&guide, window, cx));
    })
    .unwrap();
    assert_eq!(selected(cx).as_deref(), Some("src/main.rs"), "the tab a close uncovers");
}

#[gpui_kit::test]
fn another_workspace_never_saves_the_file_tabs_of_the_last_one(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.open_file("src/main.rs".into(), window, cx);
            view.save_preferences();
            let saved = |view: &DesktopView| view.preferences.side_pane_tabs.clone().unwrap_or_default();
            assert!(saved(view).contains(&"file:src/main.rs".to_owned()));
            view.prepare_workspace(Path::new("/work/other"), cx);
            assert!(saved(view).iter().all(|tab| !tab.starts_with("file:")), "{:?}", saved(view));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_file_viewer_follows_the_code_theme(cx: &mut TestAppContext) {
    let (_dir, root) = fixture();
    let (window, view) = open_files(cx, &root);
    cx.update_window(window, |_, window, cx| {
        window.click("file-row-src", cx);
        window.render_frame(cx);
        window.click("file-row-src/main.rs", cx);
    })
    .unwrap();
    frame(cx, window);
    code_theme::assert_follows_code_theme(window, &view, "open-file-text", cx);
}
