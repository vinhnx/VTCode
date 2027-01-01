//! Goal and Tasks side-pane destinations: launcher metadata, empty states,
//! and the live snapshot views.

use super::goal_bar::snapshot;
use super::*;
use vtcode_exec_events::goal::GoalState;
use vtcode_exec_events::tracker::{TrackerItemState, TrackerItemStatus, TrackerSnapshot};

#[gpui_kit::test]
fn goal_pane_opens_empty_then_tracks_the_live_goal_snapshot(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        if window.try_find("side-pane").is_none() {
            window.click("side-pane-toggle", cx);
            window.render_frame(cx);
        }
        window.click("side-pane-launch-goal", cx);
        window.render_frame(cx);
        assert!(window.find("side-pane-goal").visible());
        assert!(window.try_find("goal-pane-header").is_none(), "empty goal shows the empty state");

        view.update(cx, |view, cx| {
            view.set_goal_snapshot(Some(snapshot("Ship the release", GoalState::Active)));
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("goal-pane-state").label(), Some("Pursuing goal"));
        assert_eq!(window.find("goal-pane-elapsed").label(), Some("11s"));
        assert_eq!(window.find("goal-pane-objective").label(), Some("Ship the release"));
        assert_eq!(window.find("goal-pane-tokens").label(), Some("Tokens: 250 tokens"));
        assert_eq!(window.find("goal-pane-header").label(), Some("Pursuing goal: Ship the release, 11s"));
        assert!(window.find("goal-pane-clear").visible());
        assert!(window.find("goal-pane-pause").visible());
        assert!(window.try_find("goal-pane-resume").is_none());
        assert!(window.try_find("goal-pane-continuation").is_none());

        view.update(cx, |view, cx| {
            let mut paused = snapshot("Ship the release", GoalState::Paused);
            paused.pause_message = Some("Waiting for approval".into());
            paused.continuation_turns = Some(3);
            paused.continuation_limit = Some(12);
            paused.token_budget = Some(2_000);
            view.set_goal_snapshot(Some(paused));
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("goal-pane-state").label(), Some("Paused goal"));
        assert_eq!(window.find("goal-pane-tokens").label(), Some("Tokens: 250/2000 tokens"));
        assert_eq!(window.find("goal-pane-continuation").label(), Some("Continuation: turn 3/12"));
        assert_eq!(window.find("goal-pane-pause-message").label(), Some("Waiting for approval"));
        assert!(window.find("goal-pane-resume").visible());
        assert!(window.try_find("goal-pane-pause").is_none());

        view.update(cx, |view, cx| {
            view.set_goal_snapshot(None);
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("goal-pane-header").is_none());
    })
    .unwrap();
}

fn tracker_snapshot() -> TrackerSnapshot {
    TrackerSnapshot {
        title: "Release plan".into(),
        completed: 1,
        total: 4,
        items: vec![
            TrackerItemState {
                index_path: "1".into(),
                description: "Prepare".into(),
                status: TrackerItemStatus::InProgress,
            },
            TrackerItemState {
                index_path: "1.1".into(),
                description: "Write code".into(),
                status: TrackerItemStatus::InProgress,
            },
            TrackerItemState {
                index_path: "1.2".into(),
                description: "Verify".into(),
                status: TrackerItemStatus::Completed,
            },
            TrackerItemState {
                index_path: "2".into(),
                description: "Ship".into(),
                status: TrackerItemStatus::Blocked,
            },
        ],
    }
}

#[gpui_kit::test]
fn launcher_rows_show_live_goal_and_task_metadata(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        view.set_goal_snapshot(Some(snapshot("Ship the release", GoalState::Active)));
        view.tracker_snapshot = Some(tracker_snapshot());
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        if window.try_find("side-pane").is_none() {
            window.click("side-pane-toggle", cx);
            window.render_frame(cx);
        }
        assert_eq!(window.find("side-pane-launch-goal").label(), Some("Goal, Pursuing goal · 11s"));
        assert_eq!(window.find("side-pane-launch-tasks").label(), Some("Tasks, 1/4"));
    })
    .unwrap();
}

#[gpui_kit::test]
fn tasks_pane_renders_resolved_title_progress_and_indented_statuses(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        if window.try_find("side-pane").is_none() {
            window.click("side-pane-toggle", cx);
            window.render_frame(cx);
        }
        window.click("side-pane-launch-tasks", cx);
        window.render_frame(cx);
        assert!(window.find("side-pane-tasks").visible());
        assert!(window.try_find("tasks-pane-header").is_none(), "empty tasks show the empty state");

        view.update(cx, |view, cx| {
            view.tracker_snapshot = Some(tracker_snapshot());
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.find("tasks-title").label(), Some("Release plan"));
        assert_eq!(window.find("tasks-progress").label(), Some("1/4 complete"));
        assert_eq!(window.find("task-row-1").label(), Some("Prepare, in progress"));
        assert_eq!(window.find("task-row-1.1").label(), Some("Write code, in progress"));
        assert_eq!(window.find("task-row-1.2").label(), Some("Verify, completed"));
        assert_eq!(window.find("task-row-2").label(), Some("Ship, blocked"));
        let parent = window.find("task-row-1").bounds();
        let child = window.find("task-row-1.1").bounds();
        assert!(child.left() > parent.left(), "nested task indents under its parent");
        let sibling = window.find("task-row-2").bounds();
        assert_eq!(sibling.left(), parent.left(), "top-level tasks share one indent");

        view.update(cx, |view, cx| {
            view.tracker_snapshot = None;
            cx.notify();
        });
        window.render_frame(cx);
        assert!(window.try_find("tasks-pane-header").is_none());
    })
    .unwrap();
}

/// A pane has room for the whole text, so nothing it shows may end up out of
/// reach: tasks wrap, and a long goal scrolls down to its actions.
#[gpui_kit::test]
fn long_goals_scroll_and_long_tasks_wrap(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, cx| {
        let objective = "Ship the release\n\n".repeat(80);
        view.set_goal_snapshot(Some(snapshot(&objective, GoalState::Active)));
        let mut tasks = tracker_snapshot();
        tasks.items[0].description = "Prepare every package for the release ".repeat(12);
        view.tracker_snapshot = Some(tasks);
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        if window.try_find("side-pane").is_none() {
            window.click("side-pane-toggle", cx);
            window.render_frame(cx);
        }
        window.click("side-pane-launch-goal", cx);
        window.render_frame(cx);
        window.render_frame(cx);
        let pane = window.find("side-pane-goal").bounds();
        let column = window.find("goal-scroll").bounds();
        assert!(column.bottom() <= pane.bottom(), "the column stays in the pane: {column:?} {pane:?}");
        let reach = view.read(cx).side_pane.goal_scroll.max_offset();
        assert!(reach.y > px(0.), "a long goal must scroll, reach {reach:?}");

        view.update(cx, |view, cx| {
            view.side_pane.select(SidePaneTab::Tasks);
            cx.notify();
        });
        window.render_frame(cx);
        let long = window.find("task-row-1").bounds();
        let short = window.find("task-row-2").bounds();
        assert!(long.size.height >= short.size.height * 2., "{long:?} {short:?}");
    })
    .unwrap();
}
