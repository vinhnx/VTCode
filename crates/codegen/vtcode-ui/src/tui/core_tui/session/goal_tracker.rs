//! Goal tracker row: one line between the transcript and the input, with a
//! blank padding row above it so the container never touches the transcript
//! content (including the pinned progress row) directly above.
//!
//! [`Session::measure_frame`] reserves both rows inside the input region and
//! both render paths carve them off the top before painting the input, so the
//! input block, status line, and bottom panels keep their own geometry.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;
use vtcode_commons::preview;

use super::cta::CtaCommand;
use super::*;
use crate::tui::core_tui::types::{GoalTrackerRow, GoalTrackerTone};

/// Rows the tracker occupies when shown.
const GOAL_TRACKER_HEIGHT: u16 = 1;
/// Blank rows above the tracker text, separating the goal container from the
/// transcript content pinned directly above it.
const GOAL_TRACKER_TOP_PADDING: u16 = 1;
/// Smallest viewport that still shows the row; tiny terminals keep the input.
const GOAL_TRACKER_MIN_VIEWPORT_ROWS: u16 = 12;
/// Narrower rows keep their columns for the status and the objective.
const GOAL_ACTION_MIN_COLUMNS: u16 = 40;
/// Blank columns between the objective and the action.
const GOAL_ACTION_GAP: u16 = 2;
const SEPARATOR: &str = " · ";
const ELLIPSIS: &str = "…";
/// Checkmark marking an achieved goal, mirroring the desktop circle-check
/// icon; single-width, so the row geometry below stays exact.
const COMPLETE_CHECKMARK: &str = "✓ ";

impl Session {
    /// Replace the tracked goal row; redraws only when it changed.
    pub(crate) fn set_goal_tracker(&mut self, row: Option<GoalTrackerRow>) {
        if self.goal_tracker != row {
            self.goal_tracker = row;
            self.mark_visual_dirty();
        }
    }

    pub(crate) fn goal_tracker(&self) -> Option<&GoalTrackerRow> {
        self.goal_tracker.as_ref()
    }

    /// Rows reserved for the tracker in a viewport of `viewport_rows`:
    /// the top padding row plus the tracker text row.
    pub(crate) fn goal_tracker_height(&self, viewport_rows: u16) -> u16 {
        if self.goal_tracker.is_some() && viewport_rows >= GOAL_TRACKER_MIN_VIEWPORT_ROWS {
            GOAL_TRACKER_HEIGHT + GOAL_TRACKER_TOP_PADDING
        } else {
            0
        }
    }

    /// Paint the tracker below its top padding row at the top of
    /// `input_area` and return the rest for the input. A region without room
    /// for both leaves the input whole.
    pub(crate) fn render_goal_tracker(&mut self, frame: &mut Frame<'_>, input_area: Rect) -> Rect {
        let height = self.goal_tracker_height(frame.area().height);
        let Some(row) = self.goal_tracker.as_ref().filter(|_| height > 0 && input_area.height > height) else {
            return input_area;
        };
        let padding_area = Rect::new(input_area.x, input_area.y, input_area.width, GOAL_TRACKER_TOP_PADDING);
        let row_area =
            Rect::new(input_area.x, input_area.y + GOAL_TRACKER_TOP_PADDING, input_area.width, GOAL_TRACKER_HEIGHT);
        let action = goal_action(row.tone);
        let offers_action = self.cta.is_enabled() && row_area.width >= GOAL_ACTION_MIN_COLUMNS;
        let action_columns = if offers_action { action.width() as u16 } else { 0 };
        let action_x = row_area.right() - action_columns;
        let text_width = (action_x - row_area.x).saturating_sub(if offers_action { GOAL_ACTION_GAP } else { 0 });
        let line = goal_tracker_line(row, text_width, &GoalTrackerStyles::from_session(self));
        let buf = frame.buffer_mut();
        Clear.render(padding_area, buf);
        buf.set_style(padding_area, self.styles.default_style());
        buf.set_style(row_area, self.styles.default_style());
        buf.set_line(row_area.x, row_area.y, &line, text_width);
        if offers_action {
            buf.set_string(action_x, row_area.y, action, self.styles.muted_text_style());
            self.cta.register(
                Rect::new(action_x, row_area.y, action_columns, GOAL_TRACKER_HEIGHT),
                CtaCommand::Goal(action),
            );
        }
        self.cta
            .register(Rect::new(row_area.x, row_area.y, text_width, GOAL_TRACKER_HEIGHT), CtaCommand::ToggleGoalPanel);
        Rect::new(input_area.x, input_area.y + height, input_area.width, input_area.height - height)
    }
}

/// The `/goal` step that the row offers next to the objective.
fn goal_action(tone: GoalTrackerTone) -> &'static str {
    match tone {
        GoalTrackerTone::Active => "pause",
        GoalTrackerTone::Paused | GoalTrackerTone::Blocked => "resume",
        GoalTrackerTone::Finished | GoalTrackerTone::Complete => "clear",
    }
}

struct GoalTrackerStyles {
    label: Style,
    status: Style,
    progress: Style,
    detail: Style,
}

impl GoalTrackerStyles {
    fn from_session(session: &Session) -> Self {
        let styles = &session.styles;
        let status = |tone| match tone {
            GoalTrackerTone::Active => styles.accent_style(),
            GoalTrackerTone::Paused => styles.warning_style(),
            GoalTrackerTone::Blocked => {
                let color = session.text_fallback(InlineMessageKind::Error);
                ratatui_style_from_inline(
                    &InlineTextStyle { color, ..InlineTextStyle::default() },
                    session.theme.foreground,
                )
            }
            GoalTrackerTone::Finished => styles.muted_text_style(),
            // Success tone, matching the modal renderer's InlineTone::Success.
            GoalTrackerTone::Complete => styles.accent_style().add_modifier(Modifier::BOLD),
        };
        let tone = session.goal_tracker.as_ref().map_or(GoalTrackerTone::Active, |row| row.tone);
        Self {
            label: styles.accent_style().add_modifier(Modifier::BOLD),
            status: status(tone).add_modifier(Modifier::BOLD),
            progress: styles.muted_text_style(),
            detail: styles.default_style(),
        }
    }
}

/// Fit the row into `width` columns: `Goal <status> · <progress…> · <detail>`,
/// with a `✓` before the status of an achieved goal.
/// The detail shrinks first, then trailing progress segments drop.
fn goal_tracker_line(row: &GoalTrackerRow, width: u16, styles: &GoalTrackerStyles) -> Line<'static> {
    let width = usize::from(width);
    let checkmark = if row.tone == GoalTrackerTone::Complete {
        COMPLETE_CHECKMARK
    } else {
        ""
    };
    let head = format!("Goal {checkmark}{}", row.status);
    let mut progress: Vec<&str> = row.progress.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    let progress_width = |segments: &[&str]| segments.iter().map(|s| SEPARATOR.width() + s.width()).sum::<usize>();
    while !progress.is_empty() && head.width() + progress_width(&progress) > width {
        progress.pop();
    }
    let used = head.width() + progress_width(&progress);
    let mut spans = vec![
        Span::styled("Goal ", styles.label),
        Span::styled(checkmark.to_string(), styles.status),
        Span::styled(
            preview::truncate_with_ellipsis(
                &row.status,
                width.saturating_sub("Goal ".len() + checkmark.width()),
                ELLIPSIS,
            ),
            styles.status,
        ),
    ];
    for segment in progress {
        spans.push(Span::styled(SEPARATOR, styles.progress));
        spans.push(Span::styled(segment.to_string(), styles.progress));
    }
    let room = width.saturating_sub(used + SEPARATOR.width());
    let detail = row.detail.split_whitespace().collect::<Vec<_>>().join(" ");
    if !detail.is_empty() && room > ELLIPSIS.width() {
        spans.push(Span::styled(SEPARATOR, styles.progress));
        spans.push(Span::styled(preview::truncate_with_ellipsis(&detail, room, ELLIPSIS), styles.detail));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(detail: &str) -> GoalTrackerRow {
        GoalTrackerRow {
            tone: GoalTrackerTone::Active,
            status: "Pursuing".into(),
            progress: vec!["17m 11s".into()],
            detail: detail.into(),
            panel: Vec::new(),
        }
    }

    fn plain_styles() -> GoalTrackerStyles {
        GoalTrackerStyles {
            label: Style::default(),
            status: Style::default(),
            progress: Style::default(),
            detail: Style::default(),
        }
    }

    fn text(line: &Line<'_>) -> String {
        line.spans.iter().map(|span| span.content.as_ref()).collect()
    }

    #[test]
    fn wide_row_shows_every_segment_and_the_objective() {
        let line = goal_tracker_line(&row("Ship the release"), 120, &plain_styles());
        assert_eq!(text(&line), "Goal Pursuing · 17m 11s · Ship the release");
    }

    #[test]
    fn achieved_row_marks_the_status_with_a_checkmark() {
        let mut achieved = row("Ship the release");
        achieved.tone = GoalTrackerTone::Complete;
        achieved.status = "Achieved".into();
        let line = goal_tracker_line(&achieved, 120, &plain_styles());
        assert_eq!(text(&line), "Goal ✓ Achieved · 17m 11s · Ship the release");

        // The checkmark costs 2 columns; a tight row drops the objective
        // before it ever drops the check.
        let tiny = text(&goal_tracker_line(&achieved, 16, &plain_styles()));
        assert_eq!(tiny, "Goal ✓ Achieved");
        assert!(tiny.width() <= 16, "{tiny}");

        // Budget-limited stays checkmark-free: the goal was not achieved.
        let mut limited = row("Ship the release");
        limited.tone = GoalTrackerTone::Finished;
        limited.status = "Budget limited".into();
        let line = goal_tracker_line(&limited, 120, &plain_styles());
        assert!(!text(&line).contains('✓'), "{}", text(&line));
    }

    #[test]
    fn objective_shrinks_first_and_collapses_whitespace() {
        let line = goal_tracker_line(&row("Fix the approval\n  dialog code block overlap"), 60, &plain_styles());
        let rendered = text(&line);
        assert!(rendered.starts_with("Goal Pursuing · 17m 11s · Fix"), "{rendered}");
        assert!(rendered.ends_with('…'), "{rendered}");
        assert!(rendered.width() <= 60, "{rendered}");
        assert!(!rendered.contains('\n'));
    }

    #[test]
    fn narrow_row_drops_trailing_progress_then_the_objective() {
        let rendered = text(&goal_tracker_line(&row("Ship it"), 30, &plain_styles()));
        assert!(rendered.width() <= 30, "{rendered}");
        assert!(rendered.starts_with("Goal Pursuing · 17m 11s"), "elapsed has priority: {rendered}");
        let tiny = text(&goal_tracker_line(&row("Ship it"), 14, &plain_styles()));
        assert_eq!(tiny, "Goal Pursuing");
    }

    #[test]
    fn truncation_respects_wide_characters() {
        assert_eq!(preview::truncate_with_ellipsis("目標を達成する", 7, ELLIPSIS), "目標を…");
        assert_eq!(preview::truncate_with_ellipsis("short", 10, ELLIPSIS), "short");
    }

    fn rendered_rows(session: &mut Session, width: u16, height: u16) -> Vec<String> {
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
        let mut session = Session::new(InlineTheme::default(), None, 20);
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
        let mut session = Session::new(InlineTheme::default(), None, 20);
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
            let mut session = Session::new(InlineTheme::default(), None, rows_count);
            session.handle_command(InlineCommand::SetGoalTracker(Some(row("Ship it"))));
            let rows = rendered_rows(&mut session, 80, rows_count);
            assert_eq!(rows.iter().any(|line| line.contains("Goal Pursuing")), shown, "height {rows_count}: {rows:#?}");
            assert!(session.input_area().is_some(), "height {rows_count}: input must survive");
        }
    }

    #[test]
    fn identical_rows_do_not_request_a_redraw() {
        let mut session = Session::new(InlineTheme::default(), None, 20);
        session.set_goal_tracker(Some(row("Ship it")));
        let _ = rendered_rows(&mut session, 80, 20);
        session.render_state.take_redraw();
        session.set_goal_tracker(Some(row("Ship it")));
        assert!(!session.render_state.take_redraw(), "unchanged rows must not redraw");
        session.set_goal_tracker(Some(row("Ship it now")));
        assert!(session.render_state.take_redraw());
    }
}
