//! `@` file mentions against real workspaces: which files are offered, how
//! they rank, and when the listing is read again.

use super::super::{PaletteAction, PaletteKind};
use super::*;

fn write(root: &Path, rel_path: &str) {
    let path = root.join(rel_path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "").unwrap();
}

/// A checkout whose build output is excluded only by `.git/info/exclude`, with
/// more output files than any earlier listing bound.
fn checkout_with_build_output() -> tempfile::TempDir {
    let dir = tempfile::TempDir::new().unwrap();
    let root = dir.path();
    write(root, ".git/HEAD");
    write(root, ".git/info/exclude");
    std::fs::write(root.join(".git/info/exclude"), "/target-wt/\n").unwrap();
    for index in 0..2_100 {
        write(root, &format!("target-wt/debug/{index:04}.d"));
    }
    write(root, "README.md");
    write(root, "docs/readme-style.md");
    write(root, "crates/app/README.md");
    write(root, "src/main.rs");
    dir
}

fn desktop_at(cx: &mut TestAppContext, root: &Path) -> (AnyWindowHandle, Entity<DesktopView>) {
    cx.executor().allow_parking();
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| view.workspace = Some(root.to_path_buf()));
    (window, view)
}

fn type_draft(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<DesktopView>, draft: &str) {
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.composer_panel.composer.update(cx, |input, cx| {
                input.set_value(draft, window, cx);
                let column = u32::try_from(draft.len()).unwrap();
                input.set_cursor_position(gpui_kit::component::input::Position::new(0, column), window, cx);
            });
            view.update_composer_suggestions(window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
}

fn mentioned(cx: &mut TestAppContext, view: &Entity<DesktopView>) -> Vec<String> {
    offered(cx, view, |action| match action {
        PaletteAction::InsertFileMention(path) => Some(path.clone()),
        _ => None,
    })
}

fn offered(
    cx: &mut TestAppContext,
    view: &Entity<DesktopView>,
    path: impl Fn(&PaletteAction) -> Option<String>,
) -> Vec<String> {
    view.read_with(cx, |view, _| {
        view.palette_panel
            .palette_groups
            .iter()
            .flat_map(|(_, entries)| entries.iter())
            .filter_map(|entry| path(&entry.action))
            .collect()
    })
}

#[gpui_kit::test]
fn mentions_skip_excluded_build_output_and_find_a_file_in_any_case(cx: &mut TestAppContext) {
    let dir = checkout_with_build_output();
    let (window, view) = desktop_at(cx, dir.path());

    type_draft(cx, window, &view, "refine @");
    assert_eq!(
        mentioned(cx, &view),
        [
            "README.md",
            "docs/readme-style.md",
            "src/main.rs",
            "crates/app/README.md"
        ],
        "ignored output is not offered, and files near the root come first"
    );

    type_draft(cx, window, &view, "refine @readme.md");
    assert_eq!(
        mentioned(cx, &view),
        ["README.md", "crates/app/README.md", "docs/readme-style.md"],
        "exact names outrank a file that only resembles the query"
    );
}

#[gpui_kit::test]
fn mentions_follow_the_disk_after_a_turn(cx: &mut TestAppContext) {
    let dir = tempfile::TempDir::new().unwrap();
    write(dir.path(), "old.rs");
    let (window, view) = desktop_at(cx, dir.path());
    type_draft(cx, window, &view, "@");
    assert_eq!(mentioned(cx, &view), ["old.rs"]);

    std::fs::remove_file(dir.path().join("old.rs")).unwrap();
    write(dir.path(), "created.rs");
    view.update(cx, |view, cx| view.workspace_disk_changed(cx));
    type_draft(cx, window, &view, "see @");
    assert_eq!(mentioned(cx, &view), ["created.rs"]);
}

#[gpui_kit::test]
fn a_disk_change_during_the_scan_restarts_it(cx: &mut TestAppContext) {
    let dir = tempfile::TempDir::new().unwrap();
    write(dir.path(), "old.rs");
    let (_window, view) = desktop_at(cx, dir.path());
    view.update(cx, |view, cx| {
        view.ensure_mention_scan(cx);
        let first = view.mention_scan_token;
        view.workspace_disk_changed(cx);
        assert!(view.mention_scan_task.is_some(), "an open list still gets its files");
        assert_ne!(view.mention_scan_token, first, "the outdated result cannot land");
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(view.mention_files_scanned);
        assert_eq!(view.mention_files, ["old.rs"]);
    });
}

#[gpui_kit::test]
fn the_command_palette_and_add_menu_list_files_without_a_prior_mention(cx: &mut TestAppContext) {
    let attached = |action: &PaletteAction| match action {
        PaletteAction::AttachFile(path) => Some(path.clone()),
        _ => None,
    };
    let dir = tempfile::TempDir::new().unwrap();
    write(dir.path(), "src/main.rs");

    let (window, view) = desktop_at(cx, dir.path());
    cx.update_window(window, |_, window, cx| view.update(cx, |view, cx| view.open_command_palette(window, cx)))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(offered(cx, &view, attached), ["src/main.rs"]);

    let (window, view) = desktop_at(cx, dir.path());
    cx.update_window(window, |_, window, cx| view.update(cx, |view, cx| view.open_add_context(window, cx)))
        .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(matches!(view.palette_panel.palette_kind, PaletteKind::AddContext));
        assert_eq!(view.mention_files, ["src/main.rs"]);
    });
}

/// The draft after Enter in the open list, or `None` when nothing was chosen.
fn accept(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<DesktopView>) -> Option<String> {
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.accept_composer_suggestion(window, cx)
                .then(|| view.composer_panel.composer.read(cx).value().to_string())
        })
    })
    .unwrap()
}

#[gpui_kit::test]
fn a_finished_scan_leaves_other_palettes_and_a_dismissed_list_alone(cx: &mut TestAppContext) {
    let dir = tempfile::TempDir::new().unwrap();
    write(dir.path(), "src/main.rs");
    let (window, view) = desktop_at(cx, dir.path());
    type_draft(cx, window, &view, "see @main");

    for reopen in [true, false] {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| {
                view.workspace_disk_changed(cx);
                view.close_palette(window, cx);
                if reopen {
                    view.open_command_palette(window, cx);
                } else {
                    view.ensure_mention_scan(cx);
                }
            });
        })
        .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert!(view.mention_files_scanned);
            assert_eq!(view.palette_panel.palette.is_some(), reopen);
            assert!(!reopen || matches!(view.palette_panel.palette_kind, PaletteKind::Commands));
        });
    }
}

#[gpui_kit::test]
fn a_finished_scan_highlights_the_first_file_or_keeps_the_chosen_one(cx: &mut TestAppContext) {
    let dir = tempfile::TempDir::new().unwrap();
    write(dir.path(), "b.rs");
    write(dir.path(), "c.rs");
    let (window, view) = desktop_at(cx, dir.path());
    type_draft(cx, window, &view, "@");
    assert_eq!(accept(cx, window, &view).as_deref(), Some("@b.rs "), "Enter picks a file, not sends the draft");

    type_draft(cx, window, &view, "see @");
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            assert!(view.move_composer_suggestion(true, window, cx));
        });
    })
    .unwrap();

    write(dir.path(), "a.rs");
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.workspace_disk_changed(cx);
            view.update_composer_suggestions(window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(mentioned(cx, &view), ["a.rs", "b.rs", "c.rs"]);
    assert_eq!(accept(cx, window, &view).as_deref(), Some("see @c.rs "));
}
