use super::*;
use crate::tui::core_tui::app::session::AppSession;

fn row(detail: &str) -> TaskTrackerRow {
    TaskTrackerRow {
        tone: TaskTrackerTone::Active,
        status: "2/5 done".into(),
        progress: vec!["3 in progress".into()],
        detail: detail.into(),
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
    session.handle_command(InlineCommand::SetTaskTracker(Some(row("Write the tests"))));
    let rows = rendered_rows(&mut session, 100, 20);
    let tracker_y = rows
        .iter()
        .position(|line| line.starts_with("Tasks 2/5 done"))
        .unwrap_or_else(|| panic!("tracker row missing: {rows:#?}"));
    let input = session.input_area().expect("input still renders");
    assert!(input.y > u16::try_from(tracker_y).unwrap(), "tracker sits above the input");
    assert_eq!(Some(input.height), input_height_without, "the input keeps its own rows");

    session.handle_command(InlineCommand::SetTaskTracker(None));
    let rows = rendered_rows(&mut session, 100, 20);
    assert!(!rows.iter().any(|line| line.starts_with("Tasks ")), "cleared tracker leaves no row: {rows:#?}");
    assert_eq!(session.input_area().map(|area| area.height), input_height_without);
}
