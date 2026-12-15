#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
use super::super::*;
use super::helpers::*;
use crate::tui::core_tui::types::TaskTrackerTone;

#[test]
fn task_tracker_row_renders_above_input() {
    let mut session = AppSession::new(InlineTheme::default(), None, VIEW_ROWS);
    session.handle_command(app_types::InlineCommand::SetTaskTracker(Some(TaskTrackerRow {
        tone: TaskTrackerTone::Active,
        status: "2/5 done".into(),
        progress: vec!["3 in progress".into()],
        detail: "Write the tests".into(),
    })));

    let lines = rendered_app_session_lines(&mut session, VIEW_ROWS);
    let tracker_index = lines
        .iter()
        .position(|line| line.starts_with("Tasks 2/5 done"))
        .expect("task tracker row should render above the input");
    assert!(tracker_index < lines.len(), "tracker row sits above the input: {lines:#?}");
    // Layout oracle: the exact frame text, not just row presence.
    assert_frame_snapshot!("task_tracker_frame", lines.join("\n"));
}
