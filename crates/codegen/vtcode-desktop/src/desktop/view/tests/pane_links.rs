//! Conversation controls open their part of the side pane and show as
//! selected exactly while it is what the pane shows.

use super::change_navigation::arm_review_backend;
use super::*;
use crate::desktop::transcript::{DiffCard, DiffFile, DiffFileKind, RecordedScope, TurnFile};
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
