use super::*;
use crate::tui::core_tui::app::session::AppSession;
use crate::tui::core_tui::types::{GoalTrackerTone, TaskTrackerTone};
use crate::tui::queue::{QueueEntryKind, QueueEntrySnapshot};

fn row(status: &str, progress: &str, detail: &str) -> StackRow {
    StackRow {
        label: "Goal",
        tone: StackTone::Active,
        live: false,
        status: status.into(),
        progress: vec![progress.into()],
        detail: detail.into(),
        command: CtaCommand::ToggleGoalPanel,
        actions: Vec::new(),
    }
}

fn text(row: &StackRow, width: u16) -> String {
    stack_line(row, width, &StackStyles::default(), None)
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn wide_row_shows_every_segment() {
    assert_eq!(text(&row("Pursuing", "17m 11s", "Ship it"), 120), "Goal Pursuing · 17m 11s · Ship it");
}

#[test]
fn only_a_done_row_has_a_checkmark_and_it_outlives_the_detail() {
    let mut done = row("4/4 done", "17m", "Ship it");
    done.tone = StackTone::Done;
    assert_eq!(text(&done, 120), "Goal ✓ 4/4 done · 17m · Ship it");
    assert_eq!(text(&done, 15), "Goal ✓ 4/4 done");
    for tone in [
        StackTone::Active,
        StackTone::Warning,
        StackTone::Error,
        StackTone::Muted,
    ] {
        done.tone = tone;
        assert!(!text(&done, 120).contains('✓'), "{tone:?}");
    }
}

#[test]
fn the_detail_shrinks_first_and_collapses_whitespace() {
    let row = row("Pursuing", "17m 11s", "Fix the approval\n  dialog code block overlap");
    assert_eq!(text(&row, 40), "Goal Pursuing · 17m 11s · Fix the appro…");
}

#[test]
fn a_narrow_row_drops_the_detail_then_the_progress() {
    let row = row("Pursuing", "17m 11s", "Ship it");
    assert_eq!(text(&row, 26), "Goal Pursuing · 17m 11s");
    assert_eq!(text(&row, 14), "Goal Pursuing");
}

/// Below the label's own width the terminal clips it.
#[test]
fn a_row_never_exceeds_its_width() {
    let row = row("Pursuing", "17m 11s", "目標を達成する");
    assert_eq!(text(&row, 5), "Goal ", "no room for a status renders no ellipsis");
    for width in 5..50 {
        let rendered = text(&row, width);
        assert!(rendered.width() <= usize::from(width), "width {width}: {rendered:?}");
    }
}

fn full_stack() -> AppSession {
    let mut session = AppSession::new(InlineTheme::default(), None, 24);
    session.set_goal_tracker(Some(GoalTrackerRow {
        tone: GoalTrackerTone::Active,
        status: "Pursuing".into(),
        progress: Vec::new(),
        detail: String::new(),
        panel: Vec::new(),
    }));
    session.set_task_tracker(Some(TaskTrackerRow {
        tone: TaskTrackerTone::Active,
        status: "2/5 done".into(),
        progress: Vec::new(),
        detail: String::new(),
    }));
    session.set_agents_stack_row(Some(StackRow {
        label: "Agents",
        live: true,
        command: CtaCommand::ToggleLocalAgents,
        ..row("1 running", "", "")
    }));
    session.set_queued_inputs_entries(vec![QueueEntrySnapshot {
        kind: QueueEntryKind::Queued,
        id: "qe-1".into(),
        label: "next prompt".into(),
    }]);
    session
}

fn screen(session: &mut AppSession, width: u16, height: u16) -> Vec<String> {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| session.render(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect::<String>())
        .collect()
}

/// Labels of the stack rows, top to bottom.
fn labels(rows: &[String]) -> Vec<&'static str> {
    rows.iter()
        .filter_map(|line| {
            ["Goal", "Tasks", "Agents", "Queue"]
                .into_iter()
                .find(|label| line.starts_with(label))
        })
        .collect()
}

#[test]
fn the_rows_share_one_stack_with_one_blank_row_above() {
    let rows = screen(&mut full_stack(), 100, 24);
    assert_eq!(labels(&rows), ["Goal", "Tasks", "Agents", "Queue"]);
    let top = rows.iter().position(|line| line.starts_with("Goal")).unwrap();
    assert!(rows[top - 1].trim().is_empty(), "{rows:#?}");
    assert!(rows[top + 3].starts_with("Queue 1 queued · next: next prompt"), "{rows:#?}");
}

#[test]
fn a_short_terminal_gives_up_agents_then_tasks() {
    for (height, expected) in [
        (11, vec![]),
        (12, vec!["Goal", "Queue"]),
        (17, vec!["Goal", "Queue"]),
        (18, vec!["Goal", "Tasks", "Queue"]),
        (23, vec!["Goal", "Tasks", "Queue"]),
        (24, vec!["Goal", "Tasks", "Agents", "Queue"]),
    ] {
        let mut session = full_stack();
        let rows = screen(&mut session, 100, height);
        assert_eq!(labels(&rows), expected, "height {height}: {rows:#?}");
        assert!(session.input_area().is_some(), "height {height}: the input must survive");
    }
}

/// Without mouse capture a click never arrives, so a label that names no key
/// would promise nothing.
#[test]
fn mouse_only_actions_need_mouse_capture() {
    let mut session = full_stack();
    session.fullscreen.interaction.mouse_capture = false;
    let rows = screen(&mut session, 100, 24).join("\n");
    assert!(!rows.contains("pause") && !rows.contains("clear"), "{rows}");
    assert!(rows.contains("Alt+Q") || rows.contains("⌥"), "keys stay: {rows}");

    session.fullscreen.interaction.mouse_capture = true;
    let rows = screen(&mut session, 100, 24).join("\n");
    assert!(rows.contains("pause") && rows.contains("clear"), "{rows}");
}
