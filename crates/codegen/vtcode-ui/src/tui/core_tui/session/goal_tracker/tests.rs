use super::*;
use crate::tui::core_tui::app::session::AppSession;

fn row(detail: &str) -> GoalTrackerRow {
    GoalTrackerRow {
        tone: GoalTrackerTone::Active,
        status: "Pursuing".into(),
        progress: vec!["17m 11s".into()],
        detail: detail.into(),
        panel: Vec::new(),
    }
}

fn rendered_rows(session: &mut AppSession, width: u16, height: u16) -> Vec<String> {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| session.render(frame)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

#[test]
fn row_renders_directly_above_the_input_and_hides_when_cleared() {
    let mut session = AppSession::new(InlineTheme::default(), None, 20);
    let input_height_without = {
        let _ = rendered_rows(&mut session, 100, 20);
        session.input_area().map(|area| area.height)
    };
    session.handle_command(InlineCommand::SetGoalTracker(Some(row("Ship the release"))));
    let rows = rendered_rows(&mut session, 100, 20);
    let tracker_y = rows
        .iter()
        .position(|line| line.starts_with("Goal Pursuing · 17m 11s"))
        .unwrap_or_else(|| panic!("tracker row missing: {rows:#?}"));
    let input = session.input_area().expect("input still renders");
    assert!(input.y > u16::try_from(tracker_y).unwrap(), "tracker sits above the input");
    assert_eq!(Some(input.height), input_height_without, "the input keeps its own rows");

    session.handle_command(InlineCommand::SetGoalTracker(None));
    let rows = rendered_rows(&mut session, 100, 20);
    assert!(!rows.iter().any(|line| line.contains("Goal Pursuing")), "{rows:#?}");
}

#[test]
fn blank_row_separates_goal_tracker_from_transcript_content() {
    let mut session = AppSession::new(InlineTheme::default(), None, 20);
    for index in 1..=30 {
        session.push_line(
            InlineMessageKind::Agent,
            vec![crate::tui::core_tui::types::InlineSegment {
                text: format!("tail-{index:02}"),
                style: Arc::new(InlineTextStyle::default()),
            }],
        );
    }
    let input_height_without = {
        let _ = rendered_rows(&mut session, 100, 20);
        session.input_area().map(|area| area.height)
    };

    session.handle_command(InlineCommand::SetGoalTracker(Some(row("Ship the release"))));
    let rows = rendered_rows(&mut session, 100, 20);
    let tracker_y = rows
        .iter()
        .position(|line| line.starts_with("Goal Pursuing · 17m 11s"))
        .unwrap_or_else(|| panic!("tracker row missing: {rows:#?}"));
    assert!(tracker_y > 0, "tracker needs a row above it for its top padding: {rows:#?}");
    assert!(
        rows[tracker_y - 1].trim().is_empty(),
        "goal container top padding must separate it from transcript content, got {:?} above {:?}",
        rows[tracker_y - 1],
        rows[tracker_y]
    );
    assert!(
        rows[..tracker_y - 1].iter().any(|line| line.contains("tail-")),
        "transcript content still renders above the padding row: {rows:#?}"
    );
    let input = session.input_area().expect("input still renders");
    assert_eq!(Some(input.height), input_height_without, "the input keeps its own rows");

    // The pinned progress row is the transcript's last row; the goal
    // container's top padding must still separate it from the goal text.
    use vtcode_commons::ui_protocol::{ProgressOperation, ProgressPhase, ProgressUpdate};
    session.handle_command(InlineCommand::UpdateProgress(ProgressUpdate::Begin {
        operation: ProgressOperation::start(),
        phase: ProgressPhase::RunningTools,
    }));
    let rows = rendered_rows(&mut session, 100, 20);
    let tracker_y = rows
        .iter()
        .position(|line| line.starts_with("Goal Pursuing · 17m 11s"))
        .unwrap_or_else(|| panic!("tracker row missing with progress: {rows:#?}"));
    assert!(tracker_y > 1, "tracker needs room for padding plus the progress row: {rows:#?}");
    assert!(
        rows[tracker_y - 1].trim().is_empty(),
        "goal top padding must separate it from the pinned progress row, got {:?} above {:?}",
        rows[tracker_y - 1],
        rows[tracker_y]
    );
    assert!(
        rows[tracker_y - 2].contains("Running tools"),
        "progress row renders directly above the padding row, got {:?}",
        rows[tracker_y - 2]
    );
}

#[test]
fn tiny_viewports_keep_the_input_instead_of_the_row() {
    // Both sides of the minimum-viewport boundary, including the top
    // padding row in the tightest showing case.
    for (rows_count, shown) in [(8, false), (11, false), (12, true)] {
        let mut session = AppSession::new(InlineTheme::default(), None, rows_count);
        session.handle_command(InlineCommand::SetGoalTracker(Some(row("Ship it"))));
        let rows = rendered_rows(&mut session, 80, rows_count);
        assert_eq!(rows.iter().any(|line| line.contains("Goal Pursuing")), shown, "height {rows_count}: {rows:#?}");
        assert!(session.input_area().is_some(), "height {rows_count}: input must survive");
    }
}

#[test]
fn identical_rows_do_not_request_a_redraw() {
    let mut session = AppSession::new(InlineTheme::default(), None, 20);
    session.set_goal_tracker(Some(row("Ship it")));
    let _ = rendered_rows(&mut session, 80, 20);
    session.render_state.take_redraw();
    session.set_goal_tracker(Some(row("Ship it")));
    assert!(!session.render_state.take_redraw(), "unchanged rows must not redraw");
    session.set_goal_tracker(Some(row("Ship it now")));
    assert!(session.render_state.take_redraw());
}
