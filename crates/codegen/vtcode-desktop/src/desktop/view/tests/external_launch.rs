//! Settings that choose another app: which ones are offered, and that the
//! choice reaches the launch. Launches are recorded, never run.

use super::*;
use crate::desktop::files::launch_test_support::{install_app, set_app_roots, take_launches};
use crate::desktop::preferences::{CliTerminal, FileOpenDestination};

#[gpui_kit::test]
fn settings_offer_the_apps_installed_on_this_mac(cx: &mut TestAppContext) {
    let apps = tempfile::TempDir::new().unwrap();
    install_app(apps.path(), "Code.app", "com.microsoft.VSCode");
    install_app(apps.path(), "Ghostty.app", "com.mitchellh.ghostty");
    set_app_roots(vec![apps.path().to_owned()]);
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.discover_launch_destinations(window, cx));
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            // A select only accepts a value it lists.
            view.settings_selects.file_destination_select.update(cx, |select, cx| {
                for (destination, offered) in [
                    (FileOpenDestination::VsCode, true),
                    (FileOpenDestination::Ghostty, true),
                    (FileOpenDestination::Xcode, false),
                ] {
                    select.set_selected_value(&destination, window, cx);
                    assert_eq!(select.selected_value() == Some(&destination), offered, "{destination:?}");
                }
            });
            view.settings_selects.cli_terminal_select.update(cx, |select, cx| {
                for (terminal, offered) in [(CliTerminal::Ghostty, true), (CliTerminal::ITerm2, false)] {
                    select.set_selected_value(&terminal, window, cx);
                    assert_eq!(select.selected_value() == Some(&terminal), offered, "{terminal:?}");
                }
            });
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn open_in_editor_uses_the_chosen_destination(cx: &mut TestAppContext) {
    let dir = tempfile::TempDir::new().unwrap();
    let root = vtcode_commons::paths::canonicalize(dir.path()).unwrap();
    std::fs::write(root.join("main.rs"), "").unwrap();
    let file = root.join("main.rs").display().to_string();
    let (_window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.workspace = Some(root.clone());
        view.open_file_externally("main.rs".into(), cx);
    });
    cx.run_until_parked();
    assert_eq!(take_launches(), [["-t", file.as_str()]]);

    view.update(cx, |view, cx| {
        view.set_file_open_destination(FileOpenDestination::VsCode, cx);
        view.open_file_externally("main.rs".into(), cx);
    });
    cx.run_until_parked();
    assert_eq!(take_launches(), [["-b", "com.microsoft.VSCode", file.as_str()]]);

    view.update(cx, |view, cx| view.open_file_externally("gone.rs".into(), cx));
    cx.run_until_parked();
    assert!(take_launches().is_empty());
    view.update(cx, |view, cx| {
        assert!(view.error.take().is_some(), "with no file list on screen, the conversation reports it");
        assert!(view.files_pane.error.is_none());
        view.side_pane.select(SidePaneTab::Files);
        view.side_pane.reveal();
        view.open_file_externally("gone.rs".into(), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(view.files_pane.error.is_some());
        assert!(view.error.is_none());
    });
}

#[gpui_kit::test]
fn the_handoff_copies_its_command_and_opens_the_chosen_terminal(cx: &mut TestAppContext) {
    let dir = tempfile::TempDir::new().unwrap();
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(dir.path().to_owned());
            view.selected_session_id = Some("thread-7".into());
            view.set_cli_terminal(CliTerminal::Ghostty, cx);
            view.open_cli_handoff_terminal(window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("vtcode --fork-session thread-7"));
    let workspace = dir.path().display().to_string();
    assert_eq!(take_launches(), [["-b", "com.mitchellh.ghostty", workspace.as_str()]]);
}

#[gpui_kit::test]
fn a_failed_handoff_launch_reports_and_keeps_the_copied_command(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.workspace = Some(PathBuf::from("/nonexistent/workspace"));
            view.selected_session_id = Some("thread-7".into());
            view.open_cli_handoff_terminal(window, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert!(take_launches().is_empty());
    assert!(cx.read_from_clipboard().is_some());
    view.read_with(cx, |view, _| assert!(view.error.is_some()));
}
