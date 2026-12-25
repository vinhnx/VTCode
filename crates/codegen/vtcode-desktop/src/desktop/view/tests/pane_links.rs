//! Conversation controls open their part of the side pane and show as
//! selected exactly while it is what the pane shows.

use super::change_navigation::arm_review_backend;
use super::*;
use crate::desktop::transcript::{DiffCard, DiffFile, DiffFileKind, RecordedScope, ToolCategory, TurnFile};
use crate::desktop::view::PaneTarget;

const PATCH: &str = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n";

fn push_edit(view: &mut DesktopView, id: &str) {
    let mut row = TranscriptItem::new(id.into(), "diff".into(), "Edit".into(), String::new());
    row.turn_id = Some(format!("turn-{id}").into());
    row.diff = Some(DiffCard {
        files: vec![DiffFile {
            path: "src/lib.rs".into(),
            kind: DiffFileKind::Update,
        }],
        additions: None,
        deletions: None,
        incomplete: false,
        failed: false,
        patch: PATCH.into(),
    });
    view.transcript.push(row);
}

/// An edit's tool row with captured output and counts, or a shell command.
fn push_call(view: &mut DesktopView, id: &str, title: &str, command: Option<&str>) {
    let mut row = TranscriptItem::new(id.into(), "tool".into(), title.to_owned().into(), "completed".into());
    row.turn_id = Some("turn".into());
    row.output = Some("done".into());
    row.command = command.map(|command| command.to_owned().into());
    row.activity_category = Some(if command.is_some() {
        ToolCategory::Run
    } else {
        ToolCategory::Edit
    });
    view.transcript.push(row);
}

/// Record that `call` changed `path`, one line for one.
fn record(view: &mut DesktopView, call: &str, path: &str, failed: bool) {
    let mut row = TranscriptItem::new(format!("{call}:changes"), "diff".into(), "Edit".into(), String::new());
    row.turn_id = Some("turn".into());
    row.diff = Some(DiffCard {
        files: vec![DiffFile { path: path.into(), kind: DiffFileKind::Update }],
        additions: Some(1),
        deletions: Some(1),
        incomplete: false,
        failed,
        patch: format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+new\n"),
    });
    row.change_covered = true;
    view.transcript.push(row);
    if !failed {
        view.transcript.stamp_edit_totals(call, 1, 1);
    }
}

fn call(id: &str, file: Option<&str>) -> PaneTarget {
    PaneTarget::Changes {
        scope: RecordedScope::Call(id.into()),
        file: file.map(str::to_owned),
    }
}

#[gpui_kit::test]
fn every_target_is_selected_only_while_the_pane_shows_it(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.workspace = Some("/workspace".into());
            push_edit(view, "a");
            push_call(view, "edit", "Apply patch", None);
            record(view, "edit", "src/lib.rs", false);
            push_call(view, "next", "Apply patch", None);
            let mut tool = TranscriptItem::new("run".into(), "tool".into(), "Run".into(), "completed".into());
            tool.output = Some("all good".into());
            view.transcript.push(tool);
            let plan = TranscriptItem::new("plan".into(), "assistant".into(), "Plan".into(), "Do it.".into());
            view.transcript.push(plan);
            view.note_plan_row("plan");
            agent_view::publish_agent(view, vtcode_desktop_protocol::SubagentRunState::Running, 1, cx);
            let targets = [
                PaneTarget::Plan { row_id: None },
                PaneTarget::Plan { row_id: Some("plan".into()) },
                PaneTarget::Tab(SidePaneTab::Overview),
                call("a", None),
                call("a", Some("src/lib.rs")),
                PaneTarget::Changes {
                    scope: RecordedScope::Group("edit".into()),
                    file: None,
                },
                PaneTarget::File { path: "src/lib.rs".into() },
                PaneTarget::Output { row_id: "run".into() },
                PaneTarget::Subagent { id: "agent-1".into() },
            ];
            for target in targets {
                assert!(!view.pane_target_selected(&target), "{target:?} before it opens");
                view.open_pane_target(target.clone(), window, cx);
                assert!(view.pane_target_selected(&target), "{target:?} once open");
                view.toggle_side_pane(window, cx);
                assert!(!view.pane_target_selected(&target), "{target:?} while the pane is hidden");
                view.toggle_side_pane(window, cx);
                assert!(view.pane_target_selected(&target), "{target:?} when the pane returns");
                view.open_side_pane_tab(SidePaneTab::Files, window, cx);
                assert!(!view.pane_target_selected(&target), "{target:?} behind another tab");
                view.close_side_pane_tab(&SidePaneTab::Changes, window, cx);
            }
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn only_the_card_that_was_asked_for_is_selected(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            push_edit(view, "a");
            push_edit(view, "b");
            let (first, second) = (call("a", Some("src/lib.rs")), call("b", Some("src/lib.rs")));
            view.open_pane_target(first.clone(), window, cx);
            assert!(view.pane_target_selected(&first));
            assert!(!view.pane_target_selected(&second), "the same path in another edit");

            // The working tree at the same path is neither card's edit.
            view.open_workspace_review_for_file("src/lib.rs".into(), window, cx);
            assert!(view.review_screen.shows_file("src/lib.rs"));
            assert!(!view.pane_target_selected(&first) && !view.pane_target_selected(&second));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_card_without_recorded_edits_is_selected_while_git_answers_for_it(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            let mut row = TranscriptItem::new("old".into(), "assistant".into(), "Agent".into(), "Done.".into());
            row.turn_files = ["src/first.rs", "src/second.rs"]
                .map(|path| TurnFile {
                    file: DiffFile { path: path.into(), kind: DiffFileKind::Update },
                    counts: None,
                })
                .into();
            view.transcript.push(row);
            let target = |file: Option<&str>| PaneTarget::Changes {
                scope: RecordedScope::Turn("old".into()),
                file: file.map(str::to_owned),
            };
            view.open_pane_target(target(None), window, cx);
            assert!(view.pane_target_selected(&target(None)));
            assert!(view.pane_target_selected(&target(Some("src/first.rs"))));
            assert!(!view.pane_target_selected(&target(Some("src/second.rs"))));

            view.select_changes_source(false, cx);
            assert!(!view.pane_target_selected(&target(None)), "the user chose the whole working tree");
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn counts_and_view_changes_open_what_they_count(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1400., 1000.);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, _| {
            push_call(view, "a", "Apply patch", None);
            record(view, "a", "src/first.rs", false);
            push_call(view, "b", "Edited second.rs", None);
            record(view, "b", "src/second.rs", false);
            view.transcript.set_edit_path("b", Some("src/second.rs"));
            view.transcript.toggle_activity_group("a");
            view.transcript.toggle_tool("a");
        });
        window.render_frame(cx);
        assert!(window.try_find("tool-open-output-a").is_none(), "the diff replaces the captured output");
        let title = window.find("tool-title-a").bounds();
        let counts = window.find("tool-change-counts-a").bounds();
        assert!(title.size.width > px(40.), "the title keeps its width: {title:?}");
        assert!(title.right() <= counts.left(), "{title:?} {counts:?}");
        assert_eq!(window.find("tool-change-counts-a").label(), Some("View changes: +1 −1"));

        let first = ["src/first.rs"].as_slice();
        for (control, files) in [
            ("tool-view-changes-a", first),
            ("tool-change-counts-b", &["src/second.rs"]),
            ("tool-change-counts-a", first),
            ("activity-group-view-changes-a", &["src/first.rs", "src/second.rs"]),
        ] {
            window.click(control, cx);
            window.render_frame(cx);
            view.update(cx, |view, _| {
                assert!(view.side_pane_shows(&SidePaneTab::Changes), "{control}");
                let scope = view.review_screen.recorded.as_ref().unwrap().scope.clone();
                let shown = view.transcript.recorded_edits(&scope).files;
                let shown: Vec<_> = shown.iter().map(|file| file.path().to_string()).collect();
                assert_eq!(shown, files, "{control}");
                let row = |id| view.transcript.items().find(|row| row.id == id).unwrap();
                assert!(row("a").expanded && !row("b").expanded, "{control} toggles no row");
                assert!(row("a").activity_expanded, "{control} toggles no group");
            });
        }

        // Both sides of the counts still toggle.
        window.click("tool-chevron-a", cx);
        window.click("activity-group-toggle-a", cx);
        view.update(cx, |view, _| {
            let row = view.transcript.items().find(|row| row.id == "a").unwrap();
            assert!(!row.expanded && !row.activity_expanded);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_turn_header_counts_open_the_turn(cx: &mut TestAppContext) {
    let (window, view) = open_desktop_sized(cx, 1400., 1000.);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, _| {
            push_edit(view, "earlier");
            push_call(view, "a", "Apply patch", None);
            record(view, "a", "src/first.rs", false);
            let mut row = TranscriptItem::new("final".into(), "assistant".into(), "Agent".into(), "Done.".into());
            row.turn_id = Some("turn".into());
            view.transcript.push(row);
            view.transcript.complete_turn_group("turn", "final");
        });
        window.render_frame(cx);
        let expanded = |view: &DesktopView| {
            let head = view.transcript.items().find(|row| row.turn_group_head);
            head.unwrap().turn_group_expanded
        };
        let before = expanded(view.read(cx));
        window.click("turn-work-view-changes-turn", cx);
        window.render_frame(cx);
        assert!(view.read(cx).pane_target_selected(&PaneTarget::Changes {
            scope: RecordedScope::Turn("final".into()),
            file: None,
        }));
        assert_eq!(window.find("workspace-review-current-file").label(), Some("File 1 of 1 · src/first.rs"));
        assert_eq!(expanded(view.read(cx)), before);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_failed_patch_and_a_command_keep_their_output(cx: &mut TestAppContext) {
    for command in [None, Some("cargo test")] {
        let (window, view) = open_desktop(cx);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, _| {
                push_call(view, "a", "Run it", command);
                record(view, "a", "src/first.rs", command.is_none());
                view.transcript.toggle_tool("a");
            });
            window.render_frame(cx);
            assert!(window.try_find("tool-open-output-a").is_some(), "{command:?}");
            assert!(window.try_find("tool-view-changes-a").is_none(), "{command:?}");
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn links_to_an_edit_without_a_readable_patch_open_its_file_from_git(cx: &mut TestAppContext) {
    for control in [
        "tool-view-changes-a",
        "tool-change-counts-a",
        "activity-group-view-changes-a",
    ] {
        let (window, view) = open_desktop_sized(cx, 1400., 1000.);
        cx.update_window(window, |_, window, cx| {
            let mut requests = arm_review_backend(&view, cx);
            view.update(cx, |view, _| {
                push_call(view, "a", "Apply patch", None);
                record(view, "a", "src/first.rs", false);
                push_call(view, "b", "Apply patch", None);
                record(view, "b", "src/second.rs", false);
                for id in ["a:changes", "b:changes"] {
                    let mut row = view.transcript.items().find(|row| row.id == id).unwrap().clone();
                    row.diff.as_mut().unwrap().patch.clear();
                    view.transcript.upsert(row);
                }
                view.transcript.toggle_activity_group("a");
                view.transcript.toggle_tool("a");
            });
            window.render_frame(cx);
            window.click(control, cx);
            assert!(view.read(cx).review_screen.shows_file("src/first.rs"), "{control}");
            assert!(requests.try_recv().is_ok(), "{control} asks Git");
        })
        .unwrap();
    }
}
