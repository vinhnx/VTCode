//! What a Git review compares, files past the size limit, and the menus that
//! lead from a diff to its files.

use super::super::PaletteAction;
use super::change_navigation::arm_review_backend;
use super::*;
use gpui_kit::Context;
use tokio::sync::mpsc::Receiver;
use vtcode_desktop_protocol::{
    WorkspaceReviewBranch, WorkspaceReviewCommit, WorkspaceReviewComparison, WorkspaceReviewFile,
    WorkspaceReviewRefsResult, WorkspaceReviewResult, method,
};

const FIRST: &str =
    "diff --git a/app/first.rs b/app/first.rs\n--- a/app/first.rs\n+++ b/app/first.rs\n@@ -1 +1 @@\n-old\n+new\n";
/// Cut off after one of its three added lines.
const SECOND_CUT: &str =
    "diff --git a/app/second.rs b/app/second.rs\n--- a/app/second.rs\n+++ b/app/second.rs\n@@ -1 +1,4 @@\n one\n+two\n";
const SECOND: &str = "diff --git a/app/second.rs b/app/second.rs\n--- a/app/second.rs\n+++ b/app/second.rs\n@@ -1 +1,4 @@\n one\n+two\n+three\n+four\n";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn next_request(requests: &mut Receiver<BackendCommand>) -> (String, serde_json::Value) {
    let BackendCommand::Request { method, params, .. } = requests.try_recv().unwrap() else {
        panic!("expected a request");
    };
    (method, params)
}

fn respond(
    view: &mut DesktopView,
    params: &serde_json::Value,
    result: WorkspaceReviewResult,
    cx: &mut Context<DesktopView>,
) {
    let request_id = params["requestId"].as_str().unwrap().to_owned();
    let result = WorkspaceReviewResult {
        request_id: request_id.clone(),
        workspace: "/workspace".into(),
        captured_at: "now".into(),
        ..result
    };
    view.handle_backend_event(
        BackendEvent::WorkspaceReviewResponse {
            request_id,
            error: None,
            result: Some(json!(result)),
        },
        cx,
    );
}

/// `app` of the repository is the workspace, and the second file is cut off.
fn large_review() -> WorkspaceReviewResult {
    let file = |path: &str, additions, deletions| WorkspaceReviewFile {
        path: path.into(),
        additions: Some(additions),
        deletions: Some(deletions),
    };
    WorkspaceReviewResult {
        patch: Some(format!("{FIRST}{SECOND_CUT}")),
        truncated: true,
        note: "Large".into(),
        path_prefix: "app/".into(),
        files: vec![
            file("app/first.rs", 1, 1),
            file("app/second.rs", 3, 0),
            file("app/third.rs", 7, 2),
        ],
        ..Default::default()
    }
}

#[gpui_kit::test]
fn the_picker_lists_refs_and_choosing_one_captures_it(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| view.open_workspace_review(window, cx));
        window.render_frame(cx);
        assert_eq!(window.find("changes-comparison").label(), Some("Compare: Uncommitted changes"));
        assert!(requests.try_recv().is_err(), "opening the tab captures nothing");

        window.click("changes-comparison", cx);
        let (name, params) = next_request(&mut requests);
        assert_eq!(name, method::WORKSPACE_REVIEW_REFS);
        view.update(cx, |view, cx| {
            assert_eq!(view.palette_panel.palette_groups.len(), 1, "only the working tree until the list arrives");
            let refs = WorkspaceReviewRefsResult {
                request_id: params["requestId"].as_str().unwrap().into(),
                workspace: "/workspace".into(),
                branches: vec![
                    WorkspaceReviewBranch { name: "topic".into(), current: true },
                    WorkspaceReviewBranch { name: "main".into(), current: false },
                ],
                branches_truncated: false,
                commits: vec![WorkspaceReviewCommit {
                    id: COMMIT.into(),
                    subject: "Add a thing".into(),
                    committed_at: 0,
                }],
                commits_truncated: true,
            };
            view.handle_backend_event(
                BackendEvent::WorkspaceReviewResponse {
                    request_id: refs.request_id.clone(),
                    error: None,
                    result: Some(json!(refs)),
                },
                cx,
            );
            let groups: Vec<(String, Vec<String>)> = view
                .palette_panel
                .palette_groups
                .iter()
                .map(|(name, rows)| (name.to_string(), rows.iter().map(|row| row.label.to_string()).collect()))
                .collect();
            assert_eq!(
                groups,
                [
                    ("Working tree".to_owned(), vec!["Uncommitted changes".to_owned()]),
                    ("Changes since a branch".to_owned(), vec!["main".to_owned()]),
                    ("Changes in a commit (newest 1)".to_owned(), vec!["Add a thing".to_owned()]),
                ]
            );
            let main = PaletteAction::SelectReviewComparison(WorkspaceReviewComparison::Branch { name: "main".into() });
            assert!(view.palette_action_available(&main, cx));
            assert!(!view.is_current_palette_action(&main));
            view.run_palette_action(main.clone(), window, cx);
            assert!(view.is_current_palette_action(&main));
            assert!(!view.palette_action_available(&main, cx), "one capture at a time");
        });
        let (name, params) = next_request(&mut requests);
        assert_eq!(name, method::WORKSPACE_REVIEW);
        assert_eq!(params["compare"], json!({ "kind": "branch", "name": "main" }));
        window.render_frame(cx);
        assert_eq!(window.find("changes-comparison").label(), Some("Compare: Since main"));

        let compare = WorkspaceReviewComparison::Branch { name: "main".into() };
        view.update(cx, |view, cx| {
            respond(
                view,
                &params,
                WorkspaceReviewResult {
                    patch: Some(String::new()),
                    compare,
                    ..Default::default()
                },
                cx,
            );
        });
        window.render_frame(cx);
        assert_eq!(window.find("workspace-review-clean").label(), Some("No changes to show"));
        assert_eq!(view.read(cx).current_review_totals(cx), None, "elsewhere, totals mean uncommitted work");
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_failed_ref_list_still_offers_the_working_tree(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_workspace_review(window, cx);
            view.open_review_comparison_palette(window, cx);
            let (_, params) = next_request(&mut requests);
            view.handle_backend_event(
                BackendEvent::WorkspaceReviewResponse {
                    request_id: params["requestId"].as_str().unwrap().into(),
                    error: Some("no repository".into()),
                    result: None,
                },
                cx,
            );
            let groups = &view.palette_panel.palette_groups;
            assert_eq!(groups.len(), 1);
            let row = &groups[0].1[0];
            assert_eq!(
                row.description.as_ref().map(|text| text.as_ref()),
                Some("Branches and commits could not be read")
            );
            assert!(view.palette_action_available(&row.action, cx));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn only_live_comparisons_go_stale_and_an_edit_card_returns_to_uncommitted(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_workspace_review(window, cx);
            for (compare, stale) in [
                (WorkspaceReviewComparison::Commit { id: COMMIT.into() }, false),
                (WorkspaceReviewComparison::Branch { name: "main".into() }, true),
            ] {
                view.select_review_comparison(compare.clone(), cx);
                let (_, params) = next_request(&mut requests);
                respond(
                    view,
                    &params,
                    WorkspaceReviewResult {
                        patch: Some(FIRST.into()),
                        compare,
                        ..Default::default()
                    },
                    cx,
                );
                view.workspace_disk_changed(cx);
                assert_eq!(view.review_screen.workspace_review.as_ref().unwrap().stale, stale);
            }
            view.open_workspace_review_for_file("app/first.rs".into(), window, cx);
        });
        let (_, params) = next_request(&mut requests);
        assert_eq!(params["compare"], json!({ "kind": "uncommitted" }));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_file_past_the_size_limit_stays_listed_and_loads_when_selected(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_workspace_review(window, cx);
            view.refresh_workspace_review(cx);
            let (_, params) = next_request(&mut requests);
            assert!(params["path"].is_null());
            respond(view, &params, large_review(), cx);
        });
        window.render_frame(cx);
        assert_eq!(window.find("workspace-review-summary").label(), Some("3 files changed · +11 · −3"));
        assert_eq!(window.find("workspace-review-current-file").label(), Some("File 1 of 3 · app/first.rs"));
        assert!(
            window
                .find("changes-large-diff")
                .label()
                .unwrap()
                .contains("2 files are not fully shown")
        );
        assert!(requests.try_recv().is_err(), "nothing loads until it is asked for");

        window.click("workspace-review-next-file", cx);
        let (name, params) = next_request(&mut requests);
        assert_eq!((name.as_str(), &params["path"]), (method::WORKSPACE_REVIEW, &json!("app/second.rs")));
        window.render_frame(cx);
        assert_eq!(window.find("workspace-review-file-loading").label(), Some("Loading app/second.rs…"));

        view.update(cx, |view, cx| {
            // An answer to an older request changes nothing.
            let stale = json!({ "requestId": "older" });
            respond(view, &stale, WorkspaceReviewResult { patch: Some(SECOND.into()), ..Default::default() }, cx);
            assert!(view.review_screen.workspace_review.as_ref().unwrap().file_load.is_some());

            respond(view, &params, WorkspaceReviewResult { patch: Some(SECOND.into()), ..Default::default() }, cx);
            let files: Vec<_> = view
                .review_screen
                .shown_files(cx)
                .iter()
                .map(|file| (file.path.to_owned(), file.additions, file.complete))
                .collect();
            assert_eq!(
                files,
                [
                    ("app/first.rs".to_owned(), 1, true),
                    ("app/second.rs".to_owned(), 3, true),
                    ("app/third.rs".to_owned(), 7, false),
                ]
            );
            assert_eq!(view.review_screen.shown_viewer().unwrap().read(cx).files().len(), 2);
            view.select_workspace_review_file("app/first.rs".into(), cx);
        });
        assert!(requests.try_recv().is_err(), "a complete file needs no request");

        view.update(cx, |view, cx| {
            view.select_workspace_review_file("app/third.rs".into(), cx);
            let (_, params) = next_request(&mut requests);
            let request_id = params["requestId"].as_str().unwrap().to_owned();
            view.handle_backend_event(
                BackendEvent::WorkspaceReviewResponse {
                    request_id,
                    error: Some("Timed out".into()),
                    result: None,
                },
                cx,
            );
        });
        window.render_frame(cx);
        assert_eq!(
            window.find("workspace-review-file-warning").label(),
            Some("app/third.rs could not be loaded. Timed out")
        );
        assert_eq!(
            window.find("workspace-review-summary").label(),
            Some("3 files changed · +11 · −3"),
            "the rest of the review stays"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_workspace_below_the_repository_top_maps_its_files(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            // The card names the file as the workspace does.
            view.open_workspace_review_for_file("first.rs".into(), window, cx);
            let (_, params) = next_request(&mut requests);
            respond(view, &params, large_review(), cx);
            assert_eq!(view.review_screen.shown_file(), Some("app/first.rs"));
            assert!(view.review_screen.shows_file("first.rs"));
            assert!(!view.review_screen.shows_file("second.rs"));
            assert_eq!(view.review_screen.workspace_path("other/first.rs"), None);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_file_list_works_for_recorded_edits(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            recorded_changes::push_edit(view, "a:changes", "one", "src/first.rs", recorded_changes::FIRST_EDIT);
            recorded_changes::push_edit(view, "b:changes", "one", "src/second.rs", recorded_changes::SECOND_EDIT);
            view.open_side_pane_tab(SidePaneTab::Changes, window, cx);
            view.select_changes_source(true, cx);
            view.open_workspace_review_file_palette(window, cx);
            let row = |path: &str| PaletteAction::SelectWorkspaceReviewFile(path.into());
            assert!(view.is_current_palette_action(&row("src/first.rs")));
            assert!(view.palette_action_available(&row("src/second.rs"), cx));
            view.run_palette_action(row("src/second.rs"), window, cx);
            assert_eq!(view.review_screen.shown_file(), Some("src/second.rs"));
        });
        window.render_frame(cx);
        assert!(window.try_find("changes-comparison").is_none(), "Git compares nothing here");
    })
    .unwrap();
}

#[gpui_kit::test]
fn hiding_whitespace_captures_again_without_it(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_workspace_review(window, cx);
            view.set_review_hide_whitespace(true, cx);
            assert!(requests.try_recv().is_err(), "nothing to redo before the first capture");
            view.refresh_workspace_review(cx);
            let (_, params) = next_request(&mut requests);
            assert_eq!(params["ignoreWhitespace"], true);
            respond(view, &params, WorkspaceReviewResult { patch: Some(FIRST.into()), ..Default::default() }, cx);
            view.set_review_hide_whitespace(false, cx);
            let (_, params) = next_request(&mut requests);
            assert_eq!(params["ignoreWhitespace"], false);
        });
    })
    .unwrap();
}

fn menu_labels(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .within("popup-menu")
            .elements()
            .into_iter()
            .filter(|element| element.role() == Some(gpui_kit::Role::MenuItem))
            .filter_map(|element| element.label().map(str::to_owned))
            .collect()
    })
    .unwrap()
}

#[gpui_kit::test]
fn the_options_and_file_menus_open_from_the_diff(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_workspace_review(window, cx);
            view.refresh_workspace_review(cx);
            let (_, params) = next_request(&mut requests);
            respond(view, &params, large_review(), cx);
        });
        window.render_frame(cx);
        window.click("changes-view-options", cx);
    })
    .unwrap();
    let options = menu_labels(cx, window);
    for label in [
        "Word wrap",
        "Hide whitespace changes",
        "Folder and untracked files",
        "Collapse all files",
        "Reload",
    ] {
        assert!(options.iter().any(|option| option == label), "{label} in {options:?}");
    }
    cx.update_window(window, |_, window, cx| {
        window.press("escape", cx);
        window.render_frame(cx);
        window.click("diff-file-actions-app/first.rs", cx);
    })
    .unwrap();
    let actions = menu_labels(cx, window);
    assert!(actions.iter().any(|label| label == "Copy relative path"), "{actions:?}");
    cx.update_window(window, |_, window, cx| {
        assert!(view.read(cx).review_screen.shown_viewer().is_some());
        window.press("escape", cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_older_failure_leaves_the_newer_branch_list_alone(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_workspace_review(window, cx);
            // Open, close, and open again before the service answers.
            for _ in 0..3 {
                view.open_review_comparison_palette(window, cx);
            }
            let ids: Vec<String> = std::iter::from_fn(|| requests.try_recv().ok())
                .map(|command| {
                    let BackendCommand::Request { params, .. } = command else {
                        panic!("expected a request");
                    };
                    params["requestId"].as_str().unwrap().to_owned()
                })
                .collect();
            let [older, newer] = ids.as_slice() else {
                panic!("expected two requests: {ids:?}");
            };
            let answer = |request_id: &str, error: Option<&str>| BackendEvent::WorkspaceReviewResponse {
                request_id: request_id.into(),
                error: error.map(str::to_owned),
                result: error.is_none().then(|| {
                    json!(WorkspaceReviewRefsResult {
                        request_id: request_id.into(),
                        workspace: "/workspace".into(),
                        branches: vec![WorkspaceReviewBranch { name: "main".into(), current: false }],
                        ..Default::default()
                    })
                }),
            };
            view.handle_backend_event(answer(older, Some("timed out")), cx);
            view.handle_backend_event(answer(newer, None), cx);
            let groups = &view.palette_panel.palette_groups;
            assert_eq!(groups[1].1[0].label.as_ref(), "main");
            assert_eq!(groups[0].1[0].description.as_deref(), Some("The working tree against the last commit"));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_lost_service_ends_every_load_in_changes(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_workspace_review(window, cx);
            view.refresh_workspace_review(cx);
            let (_, params) = next_request(&mut requests);
            respond(view, &params, large_review(), cx);
            view.select_workspace_review_file("app/third.rs".into(), cx);
            view.open_review_comparison_palette(window, cx);
            view.handle_backend_event(BackendEvent::Exited { status: Some(1), authentication_required: false }, cx);
            let review = view.review_screen.workspace_review.as_ref().unwrap();
            assert!(review.file_load.is_none(), "the same file can be asked for again");
            assert!(
                review
                    .file_error
                    .as_ref()
                    .unwrap()
                    .starts_with("app/third.rs could not be loaded")
            );
            assert_eq!(
                view.palette_panel.palette_groups[0].1[0].description.as_deref(),
                Some("Branches and commits could not be read")
            );
        });
    })
    .unwrap();
}

/// In the workspace `foo`, its file `foo/x` is `foo/foo/x` in the diff, which
/// also has a `foo/x`.
#[gpui_kit::test]
fn a_card_never_selects_another_file_of_the_same_name(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    let section =
        |path: &str| format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+new\n");
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_workspace_review_for_file("foo/x".into(), window, cx);
            assert!(view.review_screen.shows_file("foo/x"), "the card is linked while the capture runs");
            let review = || WorkspaceReviewResult {
                patch: Some(section("foo/x") + &section("foo/foo/x")),
                path_prefix: "foo/".into(),
                ..Default::default()
            };
            let (_, params) = next_request(&mut requests);
            respond(view, &params, review(), cx);
            assert_eq!(view.review_screen.shown_file(), Some("foo/foo/x"));
            assert!(view.review_screen.shows_file("foo/x"));
            assert!(!view.review_screen.shows_file("x"));

            // A choice made in the diff keeps its diff path.
            view.select_workspace_review_file("foo/x".into(), cx);
            assert!(view.review_screen.shows_file("x"));
            assert!(!view.review_screen.shows_file("foo/x"));
            view.refresh_workspace_review(cx);
            let (_, params) = next_request(&mut requests);
            respond(view, &params, review(), cx);
            assert_eq!(view.review_screen.shown_file(), Some("foo/x"));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_diff_and_its_raw_fallback_follow_the_code_theme(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut requests = cx.update(|cx| arm_review_backend(&view, cx));
    cx.update_window(window, |_, window, cx| view.update(cx, |view, cx| view.open_workspace_review(window, cx)))
        .unwrap();
    // A patch the viewer cannot parse shows as raw text.
    for (patch, shown) in [
        (FIRST, "workspace-review-diff"),
        ("partial patch\n", "workspace-review-raw"),
    ] {
        view.update(cx, |view, cx| view.refresh_workspace_review(cx));
        let (_, params) = next_request(&mut requests);
        let result = WorkspaceReviewResult { patch: Some(patch.into()), ..Default::default() };
        view.update(cx, |view, cx| respond(view, &params, result, cx));
        code_theme::assert_follows_code_theme(window, &view, shown, cx);
    }
}
