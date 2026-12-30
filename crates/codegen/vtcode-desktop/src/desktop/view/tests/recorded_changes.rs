//! The Changes tab shows the patches recorded with the agent's edits, so a
//! commit, or an edit that is later undone, never empties it.

use super::change_navigation::arm_review_backend;
use super::*;
use crate::desktop::transcript::{DiffCard, DiffFile, DiffFileKind, RecordedScope};

pub(super) const FIRST_EDIT: &str = "--- a/src/first.rs\n+++ b/src/first.rs\n@@ -1 +1 @@\n-old\n+new\n";
const FIRST_REVERT: &str = "--- a/src/first.rs\n+++ b/src/first.rs\n@@ -1 +1 @@\n-new\n+old\n";
pub(super) const SECOND_EDIT: &str =
    "--- a/src/second.rs\n+++ b/src/second.rs\n@@ -3 +3,2 @@\n-before\n+after\n+more\n";

pub(super) fn push_edit(view: &mut DesktopView, id: &str, turn: &str, path: &str, patch: &str) {
    let mut row = TranscriptItem::new(id.into(), "diff".into(), "Edit".into(), String::new());
    row.turn_id = Some(turn.to_owned().into());
    row.diff = Some(DiffCard {
        files: vec![DiffFile { path: path.into(), kind: DiffFileKind::Update }],
        additions: None,
        deletions: None,
        incomplete: false,
        failed: false,
        patch: patch.into(),
    });
    view.transcript.push(row);
}

fn finish_turn(view: &mut DesktopView, turn: &str) {
    let id = format!("final-{turn}");
    let mut row = TranscriptItem::new(id.clone(), "assistant".into(), "Agent".into(), "Done.".into());
    row.turn_id = Some(turn.to_owned().into());
    view.transcript.push(row);
    view.transcript.complete_turn_group(turn, &id);
}

fn copied(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> String {
    window.click("copy-workspace-review", cx);
    cx.read_from_clipboard().unwrap().text().unwrap()
}

#[gpui_kit::test]
fn view_changes_shows_the_turns_recorded_edits_without_asking_git(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, _| {
            push_edit(view, "a:changes", "one", "src/first.rs", FIRST_EDIT);
            push_edit(view, "b:changes", "one", "src/second.rs", SECOND_EDIT);
            finish_turn(view, "one");
            push_edit(view, "c:changes", "two", "src/first.rs", FIRST_REVERT);
            finish_turn(view, "two");
        });
        window.render_frame(cx);

        window.click("turn-changes-final-one", cx);
        window.render_frame(cx);
        assert_eq!(window.find("workspace-review-current-file").label(), Some("File 1 of 2 · src/first.rs"));
        assert_eq!(window.find("workspace-review-summary").label(), Some("2 files changed · +3 · −2"));

        window.click("turn-file-final-one-src/second.rs", cx);
        window.render_frame(cx);
        assert_eq!(window.find("workspace-review-current-file").label(), Some("File 2 of 2 · src/second.rs"));
        assert!(requests.try_recv().is_err(), "recorded edits need no Git capture");

        // One turn's totals would pass for the conversation's elsewhere.
        view.update(cx, |view, cx| {
            assert_eq!(view.current_review_totals(cx), None);
            view.select_changes_source(true, cx);
            let totals = view.current_review_totals(cx).unwrap();
            assert_eq!((totals.files, totals.additions, totals.deletions), (2, 4, 3));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_edit_and_its_revert_both_stay_listed_under_one_file(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            push_edit(view, "a:changes", "one", "src/first.rs", FIRST_EDIT);
            push_edit(view, "b:changes", "one", "src/second.rs", SECOND_EDIT);
            push_edit(view, "c:changes", "two", "src/first.rs", FIRST_REVERT);
            view.open_side_pane_tab(SidePaneTab::Changes, window, cx);
        });
        window.render_frame(cx);

        // No capture and no choice were needed to get here.
        assert_eq!(window.find("workspace-review-summary").label(), Some("2 files changed · +4 · −3"));
        assert_eq!(copied(window, cx), format!("{FIRST_EDIT}{SECOND_EDIT}{FIRST_REVERT}"));

        // The repeated file is one entry in the viewer, with all its changes.
        let files = view.read(cx).review_screen.shown_viewer().unwrap().read(cx).files().to_vec();
        assert_eq!(files.len(), 2, "sections of one file combine into one entry");
        assert_eq!((files[0].path().as_str(), files[0].additions(), files[0].deletions()), ("src/first.rs", 2, 2));
        assert_eq!(window.find_all("file-header").len(), 2);

        // The repeated file is one stop, so navigation reaches the other file
        // and wraps instead of stalling on the second section.
        for expected in ["File 2 of 2 · src/second.rs", "File 1 of 2 · src/first.rs"] {
            window.click("workspace-review-next-file", cx);
            window.render_frame(cx);
            assert_eq!(window.find("workspace-review-current-file").label(), Some(expected));
        }
    })
    .unwrap();
}

/// Collapse state belongs to a path, so two entries with one path would fold
/// together. Each header folds its own file only.
#[gpui_kit::test]
fn collapsing_a_file_edited_twice_leaves_the_others_open(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            push_edit(view, "a:changes", "one", "src/first.rs", FIRST_EDIT);
            push_edit(view, "b:changes", "one", "src/second.rs", SECOND_EDIT);
            push_edit(view, "c:changes", "two", "src/first.rs", FIRST_REVERT);
            view.open_side_pane_tab(SidePaneTab::Changes, window, cx);
        });
        window.render_frame(cx);
        let folded = |view: &Entity<DesktopView>, cx: &gpui_kit::App| {
            let state = view.read(cx).review_screen.shown_viewer().unwrap().read(cx);
            ["src/first.rs", "src/second.rs"].map(|path| state.is_file_collapsed(path))
        };
        // The header pinned over the list repeats the top file's button, so a
        // file is found by the path in its label.
        let toggle = |window: &mut gpui_kit::Window, path: &str, cx: &mut gpui_kit::App| {
            // The list measures its rows on one frame and places them on the next.
            window.render_frame(cx);
            let at = window
                .find_all("collapse-file")
                .iter()
                .find(|button| button.label().is_some_and(|label| label.contains(path)))
                .unwrap_or_else(|| panic!("no collapse button for {path}"))
                .bounds()
                .center();
            let pane = window.find("side-pane").bounds().origin;
            window.click_at("side-pane", at - pane, cx);
            window.render_frame(cx);
        };
        toggle(window, "src/second.rs", cx);
        assert_eq!(folded(&view, cx), [false, true]);
        toggle(window, "src/first.rs", cx);
        assert_eq!(folded(&view, cx), [true, true]);
        toggle(window, "src/second.rs", cx);
        assert_eq!(folded(&view, cx), [true, false]);
    })
    .unwrap();
}

#[gpui_kit::test]
fn choosing_the_working_tree_outlasts_new_edits(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            push_edit(view, "a:changes", "one", "src/first.rs", FIRST_EDIT);
            view.open_side_pane_tab(SidePaneTab::Changes, window, cx);
        });
        window.render_frame(cx);
        assert_eq!(window.find("changes-source").label(), Some("Changes: Agent edits"));

        view.update(cx, |view, cx| view.review_screen.source_focus.clone().focus(window, cx));
        window.press("right", cx);
        window.render_frame(cx);
        assert_eq!(window.find("changes-source").label(), Some("Changes: Working tree"));
        assert!(window.try_find("workspace-review-ready").is_some());
        assert!(requests.try_recv().is_err(), "switching captures nothing by itself");

        view.update(cx, |view, cx| {
            push_edit(view, "b:changes", "one", "src/second.rs", SECOND_EDIT);
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("changes-source").label(), Some("Changes: Working tree"));

        view.update(cx, |view, cx| view.review_screen.source_focus.clone().focus(window, cx));
        window.press("left", cx);
        window.render_frame(cx);
        assert_eq!(window.find("workspace-review-summary").label(), Some("2 files changed · +3 · −2"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn new_edits_mark_the_list_old_until_refreshed(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            view.open_side_pane_tab(SidePaneTab::Changes, window, cx);
            view.select_changes_source(true, cx);
        });
        window.render_frame(cx);
        assert_eq!(window.find("recorded-changes-empty").label(), Some("No changes yet"));

        // Nothing is being read, so the first edit appears by itself.
        view.update(cx, |view, cx| {
            push_edit(view, "a:changes", "one", "src/first.rs", FIRST_EDIT);
            view.mark_recorded_changes_stale();
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("workspace-review-summary").label(), Some("1 file changed · +1 · −1"));
        assert!(window.try_find("workspace-review-stale").is_none());

        view.update(cx, |view, cx| {
            push_edit(view, "b:changes", "one", "src/second.rs", SECOND_EDIT);
            view.mark_recorded_changes_stale();
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("workspace-review-stale").is_some());
        assert_eq!(window.find("workspace-review-summary").label(), Some("1 file changed · +1 · −1"));

        window.click("refresh-recorded-changes", cx);
        window.render_frame(cx);
        assert!(window.try_find("workspace-review-stale").is_none());
        assert_eq!(window.find("workspace-review-summary").label(), Some("2 files changed · +3 · −2"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn closing_the_tab_forgets_the_source(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| {
            push_edit(view, "a:changes", "one", "src/first.rs", FIRST_EDIT);
            assert!(view.open_recorded_changes(RecordedScope::Call("a".into()), Some("src/first.rs"), window, cx));
            assert!(
                !view.open_recorded_changes(RecordedScope::Call("a".into()), Some("src/other.rs"), window, cx),
                "an edit without that file leaves the answer to Git"
            );
            assert!(!view.open_recorded_changes(RecordedScope::Call("missing".into()), None, window, cx));
            assert_eq!(view.review_screen.shown_file(), Some("src/first.rs"), "a miss changes nothing");
            view.close_side_pane_tab(&SidePaneTab::Changes, window, cx);
            assert!(view.review_screen.recorded.is_none());
            assert!(!view.review_screen.source_chosen);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn an_edited_tool_file_opens_only_that_calls_edit(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut requests = arm_review_backend(&view, cx);
        view.update(cx, |view, _| {
            push_edit(view, "earlier:changes", "one", "src/first.rs", FIRST_EDIT);
            let mut row = TranscriptItem::new("later".into(), "tool".into(), "Edit".into(), "completed".into());
            row.edit_path = Some("src/first.rs".into());
            view.transcript.push(row);
            push_edit(view, "later:changes", "two", "src/first.rs", FIRST_REVERT);
        });
        window.render_frame(cx);

        window.click("tool-file-later", cx);
        window.render_frame(cx);
        assert_eq!(window.find("workspace-review-current-file").label(), Some("File 1 of 1 · src/first.rs"));
        assert_eq!(copied(window, cx), FIRST_REVERT);
        assert!(requests.try_recv().is_err());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_new_edit_does_not_take_the_capture_form_away(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let _requests = arm_review_backend(&view, cx);
        view.update(cx, |view, cx| view.open_side_pane_tab(SidePaneTab::Changes, window, cx));
        window.render_frame(cx);
        view.update(cx, |view, cx| {
            let input = view.review_screen.workspace_review.as_ref().unwrap().scope_input.clone();
            input.update(cx, |input, cx| input.focus(window, cx));
            push_edit(view, "a:changes", "one", "src/first.rs", FIRST_EDIT);
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("changes-source").label(), Some("Changes: Working tree"));

        // Leaving the empty form lets the default apply.
        view.update(cx, |view, cx| {
            view.review_screen.review_focus.clone().focus(window, cx);
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("changes-source").label(), Some("Changes: Agent edits"));
    })
    .unwrap();
}
