use super::*;
use crate::desktop::transcript::{DiffFile, DiffFileKind, TurnFile};

const REVIEW_PATCH: &str = "diff --git a/src/first.rs b/src/first.rs\n--- a/src/first.rs\n+++ b/src/first.rs\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/src/second.rs b/src/second.rs\n--- a/src/second.rs\n+++ b/src/second.rs\n@@ -1 +1 @@\n-before\n+after\n";

pub(super) fn arm_review_backend(
    view: &Entity<DesktopView>,
    cx: &mut gpui_kit::App,
) -> tokio::sync::mpsc::Receiver<BackendCommand> {
    let (commands, requests) = tokio::sync::mpsc::channel(8);
    view.update(cx, |view, _| {
        view.backend = Some(BackendHandle { commands });
        view.service_info = Some(vtcode_desktop_protocol::InitializeResult {
            protocol: vtcode_desktop_protocol::PROTOCOL_VERSION,
            workspace: "/workspace".into(),
            server_version: "test".into(),
            slash_commands: Vec::new(),
        });
    });
    requests
}

fn turn_files_fixture() -> TranscriptItem {
    let mut row = TranscriptItem::new("turn-nav".into(), "assistant".into(), "Agent".into(), "Done.".into());
    row.turn_files = vec![
        TurnFile {
            file: DiffFile {
                path: "src/first.rs".into(),
                kind: DiffFileKind::Update,
            },
            counts: Some((1, 1)),
        },
        TurnFile {
            file: DiffFile {
                path: "src/second.rs".into(),
                kind: DiffFileKind::Update,
            },
            counts: Some((2, 1)),
        },
    ];
    row.turn_file_totals = Some((3, 2));
    row
}

#[gpui_kit::test]
fn turn_file_row_opens_review_and_selects_the_clicked_file(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, _| view.transcript.push(turn_files_fixture()));
        window.render_frame(cx);

        window.click("turn-file-turn-nav-src/second.rs", cx);
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Changes));
        assert_eq!(
            view.read(cx)
                .review_screen
                .workspace_review
                .as_ref()
                .unwrap()
                .selected_file
                .as_deref(),
            Some("src/second.rs")
        );
        let BackendCommand::Request { method, params, .. } = requests.try_recv().unwrap() else {
            panic!("expected workspace review request");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::WORKSPACE_REVIEW);

        let patch = REVIEW_PATCH;
        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::WorkspaceReviewResponse {
                    request_id: params["requestId"].as_str().unwrap().into(),
                    error: None,
                    result: Some(json!({
                        "requestId": params["requestId"],
                        "workspace": "/workspace",
                        "capturedAt": "2026-12-20T00:00:00Z",
                        "patch": patch,
                        "truncated": false,
                        "note": "Tracked changes against HEAD",
                    })),
                },
                cx,
            );
            let review = view.review_screen.workspace_review.as_ref().unwrap();
            assert_eq!(review.selected_file.as_deref(), Some("src/second.rs"));
            assert_eq!(review.viewer.as_ref().unwrap().read(cx).files().len(), 2);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn turn_changes_button_opens_review_on_the_first_file(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, _| view.transcript.push(turn_files_fixture()));
        window.render_frame(cx);

        window.click("turn-changes-turn-nav", cx);
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Changes));
        assert_eq!(
            view.read(cx)
                .review_screen
                .workspace_review
                .as_ref()
                .unwrap()
                .selected_file
                .as_deref(),
            Some("src/first.rs")
        );
        let BackendCommand::Request { method, .. } = requests.try_recv().unwrap() else {
            panic!("expected workspace review request");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::WORKSPACE_REVIEW);
    })
    .unwrap();
}

#[gpui_kit::test]
fn edited_tool_file_opens_review_for_that_path(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        let mut row = TranscriptItem::new("tool-nav".into(), "tool".into(), "Edit".into(), "completed".into());
        row.edit_path = Some("src/tool.rs".into());
        view.update(cx, |view, _| view.transcript.push(row));
        window.render_frame(cx);

        assert_eq!(window.find("tool-file-tool-nav").label(), Some("View changes: src/tool.rs"));
        window.click("tool-file-tool-nav", cx);
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Changes));
        assert_eq!(
            view.read(cx)
                .review_screen
                .workspace_review
                .as_ref()
                .unwrap()
                .selected_file
                .as_deref(),
            Some("src/tool.rs")
        );
        let BackendCommand::Request { method, .. } = requests.try_recv().unwrap() else {
            panic!("expected workspace review request");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::WORKSPACE_REVIEW);
    })
    .unwrap();
}

#[gpui_kit::test]
fn existing_review_selects_files_without_duplicate_requests(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_workspace_review(window, cx);
            view.refresh_workspace_review(cx);
            view.open_workspace_review_for_file("src/second.rs".into(), window, cx);
        });
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Changes));
        assert_eq!(
            view.read(cx)
                .review_screen
                .workspace_review
                .as_ref()
                .unwrap()
                .selected_file
                .as_deref(),
            Some("src/second.rs")
        );
        let BackendCommand::Request { params, .. } = requests.try_recv().unwrap() else {
            panic!("expected workspace review request");
        };
        assert!(requests.try_recv().is_err(), "a pending review must not be resubmitted");

        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::WorkspaceReviewResponse {
                    request_id: params["requestId"].as_str().unwrap().into(),
                    error: None,
                    result: Some(json!({
                        "requestId": params["requestId"],
                        "workspace": "/workspace",
                        "capturedAt": "2026-12-20T00:00:00Z",
                        "patch": REVIEW_PATCH,
                        "truncated": false,
                        "note": "Tracked changes against HEAD",
                    })),
                },
                cx,
            );
            assert_eq!(
                view.review_screen.workspace_review.as_ref().unwrap().selected_file.as_deref(),
                Some("src/second.rs")
            );
            view.open_workspace_review_for_file("src/first.rs".into(), window, cx);
            assert_eq!(
                view.review_screen.workspace_review.as_ref().unwrap().selected_file.as_deref(),
                Some("src/first.rs")
            );
        });
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Changes));
        assert!(requests.try_recv().is_err(), "an existing snapshot must not be refreshed");
        view.update(cx, |view, cx| view.open_workspace_review_for_file("src/unchanged.rs".into(), window, cx));
        let BackendCommand::Request { method, .. } = requests.try_recv().unwrap() else {
            panic!("a file missing from the snapshot must refresh it");
        };
        assert_eq!(method, vtcode_desktop_protocol::method::WORKSPACE_REVIEW);
    })
    .unwrap();
}

/// The list inside the diff needs a second frame once it knows its width.
/// Nothing here forces one, so a lost repaint would leave the pane blank.
#[gpui_kit::test]
fn a_captured_diff_appears_without_another_interaction(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| view.open_workspace_review_for_file("src/first.rs".into(), window, cx));
        let BackendCommand::Request { params, .. } = requests.try_recv().unwrap() else {
            panic!("expected workspace review request");
        };
        view.update(cx, |view, cx| {
            view.handle_backend_event(
                BackendEvent::WorkspaceReviewResponse {
                    request_id: params["requestId"].as_str().unwrap().into(),
                    error: None,
                    result: Some(json!({
                        "requestId": params["requestId"],
                        "workspace": "/workspace",
                        "capturedAt": "2026-12-20T00:00:00Z",
                        "patch": REVIEW_PATCH,
                        "truncated": false,
                        "note": "Tracked changes against HEAD",
                    })),
                },
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, _| {
        let row = window.within(("diff-file", 0usize)).within(("new", 0usize)).find("source");
        assert!(row.bounds().size.height > px(0.));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_capture_overtaken_by_the_end_of_a_turn_stays_stale(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_workspace_review(window, cx);
            for overtaken in [true, false] {
                view.refresh_workspace_review(cx);
                if overtaken {
                    view.workspace_disk_changed(cx);
                }
                let request_id = view.review_screen.workspace_review.as_ref().unwrap().request_id.clone();
                view.accept_workspace_review(
                    vtcode_desktop_protocol::WorkspaceReviewResult {
                        include_untracked: false,
                        scope: String::new(),
                        request_id,
                        workspace: "/workspace".into(),
                        captured_at: "now".into(),
                        patch: Some(REVIEW_PATCH.into()),
                        truncated: false,
                        note: "Tracked changes".into(),
                    },
                    cx,
                );
                assert_eq!(view.review_screen.workspace_review.as_ref().unwrap().stale, overtaken);
                assert_eq!(view.current_review_totals(cx).is_none(), overtaken);
            }
        });
    })
    .unwrap();
}
