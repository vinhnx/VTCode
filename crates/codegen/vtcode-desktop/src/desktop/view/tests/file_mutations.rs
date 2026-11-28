//! File rename and confirm-gated delete from the workspace tree.

use super::*;

#[gpui_kit::test]
fn file_rename_round_trip_refreshes_tree_repoints_preview_and_remaps_attachments(cx: &mut TestAppContext) {
    use super::super::files_panel::RenameFilePath;

    let workspace = tempfile::TempDir::new().expect("temp workspace");
    std::fs::write(workspace.path().join("shot.png"), TINY_PNG).expect("write file");
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(workspace.path().to_path_buf());
            view.attachment_panel
                .attachments
                .push(vtcode_desktop_protocol::TurnAttachment { path: "shot.png".into(), text: String::new() });
            view.refresh_files(cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    // Preview the file first: a rename must repoint the open preview instead
    // of leaving it on a path that no longer exists.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.set_inspector_tab(super::super::InspectorTab::Files, cx);
            view.open_image_viewer("shot.png".to_string(), window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(RenameFilePath { path: "shot.png".into() }), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let dialog = window.find("file-rename-dialog");
        assert_eq!(dialog.role(), Some(gpui_kit::Role::Dialog));
        assert_eq!(dialog.label(), Some("Rename “shot.png”"));
        // Typing replaces the prefill outright: the dialog focuses the input
        // with the whole base name selected. The renamed file below is the
        // oracle — without select-all the name would append to the prefill.
        window.input("renamed.png", cx);
        window.render_frame(cx);
        window.click("file-rename-commit", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!workspace.path().join("shot.png").exists());
    assert!(workspace.path().join("renamed.png").exists());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let state = view.read(cx);
        assert!(state.workspace_files.file_rename.is_none(), "success closes the dialog");
        assert!(file_tree_paths(&view, cx).contains(&"renamed.png".to_string()));
        assert!(!file_tree_paths(&view, cx).contains(&"shot.png".to_string()));
        assert_eq!(
            state
                .workspace_files
                .file_tree
                .read(cx)
                .selected_item()
                .map(|item| item.id.to_string())
                .as_deref(),
            Some("renamed.png"),
            "the tree selection follows the rename"
        );
        assert_eq!(
            state
                .workspace_files
                .file_preview
                .as_ref()
                .map(|preview| preview.rel_path.as_str()),
            Some("renamed.png"),
            "the open preview follows the rename"
        );
        assert_eq!(
            state
                .attachment_panel
                .attachments
                .iter()
                .map(|attachment| attachment.path.as_str())
                .collect::<Vec<_>>(),
            ["renamed.png"],
            "composer attachments follow the rename"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn file_rename_of_a_directory_rebases_descendants_and_keeps_expansion(cx: &mut TestAppContext) {
    use super::super::files_panel::RenameFilePath;

    let workspace = tempfile::TempDir::new().expect("temp workspace");
    std::fs::create_dir_all(workspace.path().join("src/nested")).expect("create nested");
    std::fs::write(workspace.path().join("src/nested/deep.png"), TINY_PNG).expect("write nested");
    std::fs::write(workspace.path().join("src/top.rs"), "top").expect("write top");
    std::fs::create_dir_all(workspace.path().join("src2")).expect("create sibling");
    std::fs::write(workspace.path().join("src2/other.rs"), "other").expect("write sibling");
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(workspace.path().to_path_buf());
            view.attachment_panel.attachments.push(vtcode_desktop_protocol::TurnAttachment {
                path: "src/nested/deep.png".into(),
                text: String::new(),
            });
            view.attachment_panel
                .attachments
                .push(vtcode_desktop_protocol::TurnAttachment { path: "src2/other.rs".into(), text: "other".into() });
            view.refresh_files(cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.within("inspector-tabs").click(1usize, cx);
        window.render_frame(cx);
        window.click("workspace-file-src", cx);
        window.render_frame(cx);
        window.click("workspace-file-src/nested", cx);
        window.render_frame(cx);
        view.update(cx, |view, cx| view.open_image_viewer("src/nested/deep.png".to_string(), window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(RenameFilePath { path: "src".into() }), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("file-rename-dialog").label(), Some("Rename “src”"));
        window.input("lib", cx);
        window.render_frame(cx);
        window.click("file-rename-commit", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!workspace.path().join("src").exists());
    assert!(workspace.path().join("lib/nested/deep.png").exists());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let paths = file_tree_paths(&view, cx);
        assert!(paths.contains(&"lib/nested/deep.png".to_string()));
        assert!(paths.contains(&"lib/top.rs".to_string()), "descendants move with the directory");
        assert!(!paths.iter().any(|path| path == "src" || path.starts_with("src/")));
        assert!(paths.contains(&"src2".to_string()));
        assert!(workspace.path().join("src2/other.rs").exists(), "prefix lookalikes stay put");
        let state = view.read(cx);
        assert_eq!(
            state
                .workspace_files
                .file_tree
                .read(cx)
                .selected_item()
                .map(|item| item.id.to_string())
                .as_deref(),
            Some("lib"),
            "the tree selection follows the rename"
        );
        assert_eq!(
            state
                .attachment_panel
                .attachments
                .iter()
                .map(|attachment| attachment.path.as_str())
                .collect::<Vec<_>>(),
            ["lib/nested/deep.png", "src2/other.rs"],
            "attachments under the renamed directory are rebased, lookalikes untouched"
        );
        assert_eq!(
            state
                .workspace_files
                .file_preview
                .as_ref()
                .map(|preview| preview.rel_path.as_str()),
            Some("lib/nested/deep.png"),
            "a preview under the renamed directory is repointed"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn file_rename_rejects_bad_names_and_same_name_is_a_no_op(cx: &mut TestAppContext) {
    use super::super::files_panel::RenameFilePath;

    let workspace = tempfile::TempDir::new().expect("temp workspace");
    std::fs::write(workspace.path().join("keep.md"), "keep").expect("write file");
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(workspace.path().to_path_buf());
            view.refresh_files(cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(RenameFilePath { path: "keep.md".into() }), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("sub/evil.md", cx);
        window.render_frame(cx);
        window.click("file-rename-commit", cx);
        window.render_frame(cx);
        assert_eq!(window.find("file-rename-error").role(), Some(gpui_kit::Role::Alert));
        assert!(view.read(cx).workspace_files.file_rename.is_some(), "failure keeps the dialog open");
        // Escape cancels the dialog and returns to the tree.
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(view.read(cx).workspace_files.file_rename.is_none(), "escape cancels the dialog");
    })
    .unwrap();
    assert!(!workspace.path().join("sub").exists(), "rejected names never touch the fs");
    assert_eq!(std::fs::read_to_string(workspace.path().join("keep.md")).unwrap(), "keep");
    // The same name commits without a write and closes the dialog.
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(RenameFilePath { path: "keep.md".into() }), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("file-rename-commit", cx);
        window.render_frame(cx);
        assert!(view.read(cx).workspace_files.file_rename.is_none());
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(workspace.path().join("keep.md")).unwrap(), "keep");
}

#[gpui_kit::test]
fn file_delete_stays_confirm_gated_and_trashes_after_confirm(cx: &mut TestAppContext) {
    use super::super::files_panel::DeleteFilePath;

    let workspace = tempfile::TempDir::new().expect("temp workspace");
    let sink = tempfile::TempDir::new().expect("trash sink");
    std::fs::write(workspace.path().join("doomed.png"), TINY_PNG).expect("write file");
    std::fs::write(workspace.path().join("spared.md"), "spared").expect("write file");
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(workspace.path().to_path_buf());
            // Stand in for `~/.Trash`: this test must not litter the real one.
            view.workspace_files.test_trash_sink = Some(sink.path().to_path_buf());
            view.refresh_files(cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.open_image_viewer("doomed.png".to_string(), window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    // Dispatching alone changes nothing: the native warning prompt is the
    // gate, and headless it never answers — mirroring the thread-delete test.
    cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(DeleteFilePath { path: "doomed.png".into() }), cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(workspace.path().join("doomed.png").exists(), "delete waits for the warning prompt answer");
    // The post-confirm path is driven directly: the file leaves the tree,
    // the open preview closes, and the sibling is untouched.
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            let root = view.workspace.clone().expect("workspace");
            view.delete_file_after_confirm(root, "doomed.png".to_string(), window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert!(!workspace.path().join("doomed.png").exists());
    assert_eq!(std::fs::read(sink.path().join("doomed.png")).unwrap(), TINY_PNG);
    assert_eq!(std::fs::read_to_string(workspace.path().join("spared.md")).unwrap(), "spared");
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.set_inspector_tab(super::super::InspectorTab::Files, cx));
        window.render_frame(cx);
        assert!(!file_tree_paths(&view, cx).contains(&"doomed.png".to_string()));
        assert!(file_tree_paths(&view, cx).contains(&"spared.md".to_string()));
        assert!(
            view.read(cx).workspace_files.file_preview.is_none(),
            "deleting the previewed file closes its preview"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn file_tree_keyboard_offers_rename_and_gated_delete(cx: &mut TestAppContext) {
    let workspace = tempfile::TempDir::new().expect("temp workspace");
    std::fs::write(workspace.path().join("keys.md"), "keys").expect("write file");
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(workspace.path().to_path_buf());
            view.refresh_files(cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.within("inspector-tabs").click(1usize, cx);
        window.render_frame(cx);
        window.click("focus-files", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.press("f2", cx);
        window.render_frame(cx);
        assert_eq!(window.find("file-rename-dialog").label(), Some("Rename “keys.md”"));
        window.press("escape", cx);
        window.render_frame(cx);
        assert!(view.read(cx).workspace_files.file_rename.is_none());
        // Both delete chords route to the confirm-gated prompt, which never
        // answers headless — the file survives either key.
        window.press("delete", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(workspace.path().join("keys.md").exists());
    cx.update_window(window, |_, window, cx| {
        window.press("backspace", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(workspace.path().join("keys.md").exists());
}
