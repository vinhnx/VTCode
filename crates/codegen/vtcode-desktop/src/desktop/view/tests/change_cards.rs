//! Which change cards the transcript draws, and what they open. A turn shows
//! one summary card; an edit keeps its own card only while nothing else
//! reaches it.

use super::change_navigation::arm_review_backend;
use super::*;
use crate::desktop::transcript::{DiffFile, DiffFileKind, RecordedScope, ToolCategory, TurnFile};
use vtcode_desktop_protocol::ThreadEventNotification;
use vtcode_exec_events::{
    FileChangeItem, FileUpdateChange, ItemCompletedEvent, ItemContext, PatchApplyStatus, PatchChangeKind, ThreadEvent,
    ThreadItem, ThreadItemDetails, VersionedThreadEvent,
};

const FIRST: &str = "src/first.rs";
const SECOND: &str = "src/second.rs";

fn patch(path: &str) -> String {
    format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1,2 @@\n-old\n+new\n+more\n")
}

fn change(paths: &[&str]) -> FileChangeItem {
    FileChangeItem {
        changes: paths
            .iter()
            .map(|path| FileUpdateChange {
                path: (*path).to_owned(),
                kind: PatchChangeKind::Update,
                terminators_normalized: None,
            })
            .collect(),
        status: PatchApplyStatus::Completed,
        unified_diff: Some(paths.iter().map(|path| patch(path)).collect()),
        additions: Some(2 * paths.len() as u64),
        deletions: Some(paths.len() as u64),
        diff_incomplete: None,
    }
}

/// The tool row of an edit call, as the runtime titles it.
fn push_edit_call(view: &mut DesktopView, id: &str, title: &str) {
    let mut row = TranscriptItem::new(id.into(), "tool".into(), title.to_owned().into(), "completed".into());
    row.activity_category = Some(ToolCategory::Edit);
    row.turn_id = Some("turn".into());
    view.transcript.push(row);
}

fn report_change(view: &mut DesktopView, id: &str, change: FileChangeItem) {
    report_change_in(view, id, change, None);
}

/// Where a recorded item belongs in the thread.
#[expect(clippy::unnecessary_wraps, reason = "matches the event field it fills")]
fn item_context(turn: &str) -> Option<Box<ItemContext>> {
    Some(Box::new(ItemContext {
        task_id: "task".into(),
        turn_id: turn.into(),
        actor_id: "main".into(),
        parent_actor_id: None,
        timestamp: "2026-11-05T08:00:00Z".into(),
        activity: None,
    }))
}

fn report_change_in(view: &mut DesktopView, id: &str, change: FileChangeItem, context: Option<Box<ItemContext>>) {
    report_change_of("turn", view, id, change, context);
}

fn report_change_of(
    turn: &str,
    view: &mut DesktopView,
    id: &str,
    change: FileChangeItem,
    context: Option<Box<ItemContext>>,
) {
    view.handle_thread_event(ThreadEventNotification {
        session_id: "session".into(),
        turn_id: Some(turn.into()),
        event: VersionedThreadEvent::new(ThreadEvent::ItemCompleted(ItemCompletedEvent {
            item: ThreadItem {
                id: id.into(),
                context,
                details: ThreadItemDetails::FileChange(Box::new(change)),
            },
        })),
    });
}

fn finish_turn(view: &mut DesktopView) {
    let mut row = TranscriptItem::new("final".into(), "assistant".into(), "Agent".into(), "Done.".into());
    row.turn_id = Some("turn".into());
    view.transcript.push(row);
    view.transcript.complete_turn_group("turn", "final");
    view.transcript.set_turn_group_expanded("turn", true);
}

fn shows_card(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App, id: &str) -> bool {
    window.render_frame(cx);
    window.try_find(format!("turn-files-card-{id}")).is_some()
}

#[gpui_kit::test]
fn an_edit_linked_from_its_tool_row_draws_no_card(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            push_edit_call(view, "a", "Edited first.rs");
            report_change(view, "a:changes", change(&[FIRST]));
        });
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(window.try_find("tool-file-a").is_some(), "the tool row links to the edit");

        view.update(cx, |view, _| {
            assert_eq!(view.transcript.recorded_edits(&RecordedScope::Conversation).files.len(), 1);
            finish_turn(view);
        });
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(shows_card(window, cx, "final"), "the turn summarizes the edit");
        assert!(window.try_find(format!("turn-file-final-{FIRST}")).is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_edit_nothing_links_to_keeps_its_card_until_the_turn_summary(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            push_edit_call(view, "a", "Apply patch");
            report_change(view, "a:changes", change(&[FIRST, SECOND]));
        });
        assert!(shows_card(window, cx, "a:changes"));

        view.update(cx, |view, _| finish_turn(view));
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(shows_card(window, cx, "final"));

        // A repeated projection has no link either; the summary still covers it.
        view.update(cx, |view, _| report_change(view, "a:changes", change(&[FIRST, SECOND])));
        assert!(!shows_card(window, cx, "a:changes"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_failed_edit_keeps_its_card_and_an_incomplete_one_joins_the_summary(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            push_edit_call(view, "a", "Edited first.rs");
            report_change(view, "a:changes", change(&[FIRST]));
        });
        assert!(!shows_card(window, cx, "a:changes"));

        let failed = FileChangeItem {
            status: PatchApplyStatus::Failed,
            ..change(&[FIRST])
        };
        view.update(cx, |view, _| report_change(view, "a:changes", failed));
        assert!(shows_card(window, cx, "a:changes"), "a hidden edit that fails comes back");
        assert_eq!(window.find("turn-files-status-a:changes").label(), Some("patch failed"));
        assert!(
            window.try_find("turn-changes-a:changes").is_none(),
            "nothing was applied, so there is nothing to view"
        );
        assert!(window.try_find(format!("turn-file-a:changes-{FIRST}")).is_none(), "its rows open nothing");

        let incomplete = FileChangeItem { diff_incomplete: Some(true), ..change(&[FIRST]) };
        view.update(cx, |view, _| {
            report_change(view, "a:changes", incomplete);
            finish_turn(view);
        });
        assert!(!shows_card(window, cx, "a:changes"));
        assert_eq!(window.find("turn-files-status-final").label(), Some("Partial diff"));
        assert!(window.try_find("turn-changes-final").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_hidden_edit_heading_its_turn_still_draws_the_turn_header(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            report_change(view, "a:changes", change(&[FIRST]));
            report_change(view, "b:changes", change(&[SECOND]));
            finish_turn(view);
        });
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(window.try_find("turn-work-turn").is_some());

        // Up from the answer passes the hidden second edit.
        view.update(cx, |view, cx| {
            view.move_transcript_focus_edge(false, cx);
            assert_eq!(view.transcript_view.keyboard_focused_message.as_deref(), Some("final"));
            view.move_transcript_focus(false, cx);
            assert_eq!(view.transcript_view.keyboard_focused_message.as_deref(), Some("a:changes"));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_edit_card_opens_that_edit_in_the_changes_tab(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, _| {
            report_change_of("earlier", view, "other:changes", change(&["src/other.rs"]), None);
            // Not every emitter ids the change after its call.
            report_change(view, "a", change(&[FIRST, SECOND]));
        });
        window.render_frame(cx);

        window.click(format!("turn-file-a-{SECOND}"), cx);
        window.render_frame(cx);
        assert!(view.read(cx).side_pane_shows(&SidePaneTab::Changes));
        assert_eq!(window.find("workspace-review-current-file").label(), Some("File 2 of 2 · src/second.rs"));

        window.click("turn-changes-a", cx);
        window.render_frame(cx);
        assert_eq!(window.find("workspace-review-current-file").label(), Some("File 1 of 2 · src/first.rs"));
        assert!(requests.try_recv().is_err(), "recorded edits need no Git capture");
    })
    .unwrap();
}

type SummaryFile<'a> = (&'a str, DiffFileKind, Option<(u64, u64)>);

fn push_summary(view: &mut DesktopView, files: &[SummaryFile<'_>]) {
    let mut row = TranscriptItem::new("final".into(), "assistant".into(), "Agent".into(), "Done.".into());
    row.turn_files = files
        .iter()
        .map(|(path, kind, counts)| TurnFile {
            file: DiffFile { path: (*path).to_owned(), kind: *kind },
            counts: *counts,
        })
        .collect();
    view.transcript.push(row);
}

#[gpui_kit::test]
fn a_row_says_in_words_what_its_bar_and_color_show(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            push_summary(
                view,
                &[
                    ("src/new.rs", DiffFileKind::Add, Some((169, 0))),
                    ("src/gone.rs", DiffFileKind::Delete, Some((0, 7))),
                    ("src/twice.rs", DiffFileKind::Update, None),
                ],
            );
        });
        window.render_frame(cx);
        assert_eq!(window.find("turn-files-title-final").label(), Some("Changed 3 files"));
        assert_eq!(window.find("turn-file-final-src/new.rs").label(), Some("src/new.rs, A, +169 −0"));
        assert_eq!(window.find("turn-file-final-src/gone.rs").label(), Some("src/gone.rs, D, +0 −7"));
        assert_eq!(window.find("turn-file-final-src/twice.rs").label(), Some("src/twice.rs"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn hovering_a_row_swaps_its_bar_for_counts_in_place(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            push_summary(
                view,
                &[
                    (FIRST, DiffFileKind::Update, Some((12_345, 6_789))),
                    (SECOND, DiffFileKind::Update, Some((1, 0))),
                ],
            );
        });
        window.render_frame(cx);
        let ids = [
            format!("turn-file-card-final-{FIRST}"),
            format!("turn-file-path-final-{FIRST}"),
            format!("turn-file-card-final-{SECOND}"),
            "turn-files-card-final".to_owned(),
        ];
        let resting: Vec<_> = ids.iter().map(|id| window.find(id.clone()).bounds()).collect();
        window.hover(format!("turn-file-card-final-{FIRST}"), cx);
        window.render_frame(cx);
        let hovered: Vec<_> = ids.iter().map(|id| window.find(id.clone()).bounds()).collect();
        assert_eq!(resting, hovered);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_long_summary_pages_from_its_first_three_files(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let paths: Vec<_> = (0..17).map(|index| format!("src/file_{index}.rs")).collect();
        view.update(cx, |view, _| {
            let files: Vec<_> = paths
                .iter()
                .map(|path| (path.as_str(), DiffFileKind::Update, Some((1, 1))))
                .collect();
            push_summary(view, &files);
        });
        window.render_frame(cx);
        assert_eq!(window.find("turn-files-toggle-final").label(), Some("Show 14 more"));
        assert!(window.try_find("turn-file-final-src/file_2.rs").is_some());
        assert!(window.try_find("turn-file-final-src/file_3.rs").is_none());
    })
    .unwrap();
}

/// Recorded changes as (turn, id, change), restored without their answers.
fn restore_changes(view: &mut DesktopView, changes: Vec<(&str, &str, FileChangeItem)>) {
    view.load_history(Vec::new());
    let items: Vec<_> = changes
        .into_iter()
        .map(|(turn, id, change)| ThreadItem {
            id: id.into(),
            context: item_context(turn),
            details: ThreadItemDetails::FileChange(Box::new(change)),
        })
        .collect();
    view.project_restored_review(&items);
    view.restore_review_summaries(&[]);
}

#[gpui_kit::test]
fn a_restored_turn_without_an_answer_shares_one_card(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let failed = FileChangeItem {
                status: PatchApplyStatus::Failed,
                ..change(&[FIRST])
            };
            restore_changes(
                view,
                vec![
                    ("blocked", "a:changes", change(&[FIRST])),
                    ("blocked", "b:changes", change(&[SECOND])),
                    ("blocked", "c:changes", failed),
                ],
            );
        });
        // The last applied edit carries the card; a failed one still says so.
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(shows_card(window, cx, "b:changes"));
        assert!(shows_card(window, cx, "c:changes"));
        assert_eq!(window.find("turn-files-title-b:changes").label(), Some("Changed 2 files"));
        assert!(window.try_find(format!("turn-file-b:changes-{FIRST}")).is_some());
        // Only a finished turn's own card offers Undo.
        assert!(window.try_find("turn-undo-blocked").is_none());

        let _requests = arm_review_backend(&view, cx);
        window.click("turn-changes-b:changes", cx);
        window.render_frame(cx);
        assert_eq!(window.find("workspace-review-current-file").label(), Some("File 1 of 2 · src/first.rs"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn restored_turns_without_answers_keep_separate_cards(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            restore_changes(
                view,
                vec![
                    ("one", "a:changes", change(&[FIRST])),
                    ("two", "b:changes", change(&[FIRST])),
                    ("two", "c:changes", change(&[SECOND])),
                ],
            );
        });
        assert!(shows_card(window, cx, "a:changes"));
        assert!(!shows_card(window, cx, "b:changes"));
        assert_eq!(window.find("turn-files-title-a:changes").label(), Some("Changed 1 file"));
        assert_eq!(window.find("turn-files-title-c:changes").label(), Some("Changed 2 files"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_answer_loaded_later_takes_over_the_shared_card(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            restore_changes(
                view,
                vec![
                    ("turn", "a:changes", change(&[FIRST])),
                    ("turn", "b:changes", change(&[SECOND])),
                ],
            );
        });
        assert!(shows_card(window, cx, "b:changes"));
        view.update(cx, |view, _| {
            let mut answer = TranscriptItem::new("answer".into(), "assistant".into(), "Agent".into(), "Done.".into());
            answer.archived_phase = Some("final_answer".into());
            answer.canonical_item_id = Some("canonical".into());
            assert_eq!(view.transcript.prepend_prepared(vec![answer]), 1);
            view.transcript
                .restore_archived_turn_files("answer", "canonical", "turn", false);
            view.restore_review_summaries(&[]);
        });
        assert!(shows_card(window, cx, "answer"));
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(!shows_card(window, cx, "b:changes"));
    })
    .unwrap();
}

/// An older history page loads after a live turn stopped without an answer.
#[gpui_kit::test]
fn the_shared_card_shows_on_an_edit_its_tool_row_links_to(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.turn_lifecycle.active_turn_id = Some("turn".into());
            push_edit_call(view, "a", "Apply patch");
            report_change_in(view, "a:changes", change(&[FIRST, SECOND]), item_context("canonical"));
            push_edit_call(view, "b", "Edited first.rs");
            report_change_in(view, "b:changes", change(&[FIRST]), item_context("canonical"));
            view.finish_unverified_turn("stopped", Some("turn"));
        });
        for page_loaded in [false, true] {
            if page_loaded {
                view.update(cx, |view, _| view.restore_review_summaries(&[]));
            }
            assert!(!shows_card(window, cx, "a:changes"), "{page_loaded}");
            assert!(shows_card(window, cx, "b:changes"), "{page_loaded}");
            assert_eq!(window.find("turn-files-title-b:changes").label(), Some("Changed 2 files"), "{page_loaded}");
        }

        // A repeated tool update links the row again. The link opens one edit only.
        view.update(cx, |view, _| view.transcript.set_change_linked("b:changes", true, false));
        assert!(shows_card(window, cx, "b:changes"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_running_turn_shares_no_card_yet(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.turn_lifecycle.active_turn_id = Some("turn".into());
            report_change_in(view, "a:changes", change(&[FIRST]), item_context("canonical"));
            report_change_in(view, "b:changes", change(&[SECOND]), item_context("canonical"));
            view.restore_review_summaries(&[]);
        });
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(!shows_card(window, cx, "b:changes"));

        // Once it stopped without an answer, its edits share one card.
        view.update(cx, |view, _| {
            view.turn_lifecycle.active_turn_id = None;
            view.restore_review_summaries(&[]);
        });
        assert!(!shows_card(window, cx, "a:changes"));
        assert_eq!(window.find("turn-files-title-b:changes").label(), Some("Changed 2 files"));
    })
    .unwrap();
}

/// Two edits that no tool row links to, in a turn that still runs.
fn run_two_patches(view: &mut DesktopView) {
    view.turn_lifecycle.active_turn_id = Some("turn".into());
    push_edit_call(view, "a", "Apply patch");
    report_change(view, "a:changes", change(&[FIRST, SECOND]));
    push_edit_call(view, "b", "Apply patch");
    report_change(view, "b:changes", change(&[FIRST]));
}

#[gpui_kit::test]
fn edits_of_a_running_turn_stay_in_one_group_until_its_answer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| run_two_patches(view));
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(!shows_card(window, cx, "b:changes"));
        assert!(window.try_find("activity-group-a").is_some());
        assert!(window.try_find("activity-group-b").is_none(), "no card splits the group");

        view.update(cx, |view, _| finish_turn(view));
        assert!(!shows_card(window, cx, "b:changes"));
        assert_eq!(window.find("turn-files-title-final").label(), Some("Changed 2 files"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_stopped_turn_shows_one_card_for_its_edits(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            run_two_patches(view);
            let failed = FileChangeItem {
                status: PatchApplyStatus::Failed,
                ..change(&[SECOND])
            };
            push_edit_call(view, "c", "Apply patch");
            report_change(view, "c:changes", failed);
        });
        assert!(shows_card(window, cx, "c:changes"), "a failure shows at once");
        assert!(!shows_card(window, cx, "b:changes"));

        view.update(cx, |view, _| view.finish_unverified_turn("stopped", Some("turn")));
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(shows_card(window, cx, "b:changes"));
        assert_eq!(window.find("turn-files-title-b:changes").label(), Some("Changed 2 files"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_stopped_turn_with_one_edit_shows_it_unless_its_row_links_there(cx: &mut TestAppContext) {
    for (title, shown) in [("Apply patch", true), ("Edited first.rs", false)] {
        let (window, view) = open_desktop(cx);
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, _| {
                view.turn_lifecycle.active_turn_id = Some("turn".into());
                push_edit_call(view, "a", title);
                report_change(view, "a:changes", change(&[FIRST]));
            });
            assert!(!shows_card(window, cx, "a:changes"), "{title}");
            view.update(cx, |view, _| view.finish_unverified_turn("stopped", Some("turn")));
            assert_eq!(shows_card(window, cx, "a:changes"), shown, "{title}");
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn a_late_update_after_a_stop_brings_no_second_card(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            run_two_patches(view);
            view.finish_unverified_turn("stopped", Some("turn"));
            // The first patch reports again, as its call's closing update does.
            report_change(view, "a:changes", change(&[FIRST, SECOND]));
            report_change(view, "b:changes", change(&[FIRST]));
        });
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(shows_card(window, cx, "b:changes"));
        assert_eq!(window.find("turn-files-title-b:changes").label(), Some("Changed 2 files"));

        // An edit that was still being applied lands after the stop.
        view.update(cx, |view, _| {
            push_edit_call(view, "c", "Apply patch");
            report_change(view, "c:changes", change(&["src/third.rs"]));
        });
        assert!(!shows_card(window, cx, "a:changes"));
        assert!(!shows_card(window, cx, "b:changes"));
        assert!(shows_card(window, cx, "c:changes"));
        assert_eq!(window.find("turn-files-title-c:changes").label(), Some("Changed 3 files"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_late_edit_joins_the_card_of_its_answer(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            push_edit_call(view, "a", "Apply patch");
            report_change(view, "a:changes", change(&[FIRST]));
            finish_turn(view);
        });
        assert!(shows_card(window, cx, "final"));
        assert_eq!(window.find("turn-files-title-final").label(), Some("Changed 1 file"));

        view.update(cx, |view, _| {
            push_edit_call(view, "c", "Apply patch");
            report_change(view, "c:changes", change(&["src/third.rs"]));
        });
        assert!(!shows_card(window, cx, "c:changes"));
        assert_eq!(window.find("turn-files-title-final").label(), Some("Changed 2 files"));
        assert!(window.try_find("turn-file-final-src/third.rs").is_some());

        // The turn's header counts every edit: two files, two lines for one.
        let header = view.read(cx).transcript.items().find(|row| row.turn_group_head);
        let work = header.and_then(|row| row.turn_work.as_ref()).expect("the turn has a header");
        assert_eq!(work.change_totals, Some((4, 2)));
    })
    .unwrap();
}

/// The service ends a turn with a status alone when it had to abort the
/// runtime, or when the runtime exited.
#[gpui_kit::test]
fn a_status_that_ends_the_turn_shows_its_card(cx: &mut TestAppContext) {
    for restarted in [Some(true), None] {
        let (window, view) = open_desktop(cx);
        cx.update_window(window, |_, window, cx| {
            let status = |turn: &str| {
                let mut status = json!({ "sessionId": "session", "turnId": turn, "status": "failed" });
                if let Some(restarted) = restarted {
                    status["restarted"] = restarted.into();
                }
                BackendEvent::TurnStatus(status)
            };
            view.update(cx, |view, cx| {
                view.selected_session_id = Some("session".into());
                view.running = true;
                run_two_patches(view);
                view.handle_backend_event(status("earlier"), cx);
                assert!(view.running, "another turn's end leaves this one running");
            });
            assert!(!shows_card(window, cx, "b:changes"));

            view.update(cx, |view, cx| {
                view.handle_backend_event(status("turn"), cx);
                assert!(!view.running, "{restarted:?}");
                assert_eq!(view.turn_lifecycle.active_turn_id, None);
            });
            assert!(!shows_card(window, cx, "a:changes"));
            assert!(shows_card(window, cx, "b:changes"));
            assert_eq!(window.find("turn-files-title-b:changes").label(), Some("Changed 2 files"));
        })
        .unwrap();
    }
}
