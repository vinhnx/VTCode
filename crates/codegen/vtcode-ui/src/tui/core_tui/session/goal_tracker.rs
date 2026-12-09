//! Goal tracker row: one line between the transcript and the input.
//!
//! [`Session::measure_frame`] reserves the row inside the input region and
//! both render paths carve it off the top before painting the input, so the
//! input block, status line, and bottom panels keep their own geometry.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::*;
use crate::tui::core_tui::types::{GoalTrackerRow, GoalTrackerTone};

/// Rows the tracker occupies when shown.
const GOAL_TRACKER_HEIGHT: u16 = 1;
/// Smallest viewport that still shows the row; tiny terminals keep the input.
const GOAL_TRACKER_MIN_VIEWPORT_ROWS: u16 = 12;
const SEPARATOR: &str = " · ";
const ELLIPSIS: &str = "…";

impl Session {
    /// Replace the tracked goal row; redraws only when it changed.
    pub(crate) fn set_goal_tracker(&mut self, row: Option<GoalTrackerRow>) {
        if self.goal_tracker != row {
            self.goal_tracker = row;
            self.mark_visual_dirty();
        }
    }

    /// Rows reserved for the tracker in a viewport of `viewport_rows`.
    pub(crate) fn goal_tracker_height(&self, viewport_rows: u16) -> u16 {
        if self.goal_tracker.is_some() && viewport_rows >= GOAL_TRACKER_MIN_VIEWPORT_ROWS {
            GOAL_TRACKER_HEIGHT
        } else {
            0
        }
    }

    /// Paint the tracker in the top row of `input_area` and return the rest
    /// for the input. A region without room for both leaves the input whole.
    pub(crate) fn render_goal_tracker(&self, frame: &mut Frame<'_>, input_area: Rect) -> Rect {
        let height = self.goal_tracker_height(frame.area().height);
        let Some(row) = self.goal_tracker.as_ref().filter(|_| height > 0 && input_area.height > height) else {
            return input_area;
        };
        let row_area = Rect::new(input_area.x, input_area.y, input_area.width, height);
        let line = goal_tracker_line(row, row_area.width, &GoalTrackerStyles::from_session(self));
        let buf = frame.buffer_mut();
        buf.set_style(row_area, self.styles.default_style());
        buf.set_line(row_area.x, row_area.y, &line, row_area.width);
        Rect::new(input_area.x, input_area.y + height, input_area.width, input_area.height - height)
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

/// Fit the row into `width` columns: `Goal <status> · <progress…> · <detail>`.
/// The detail shrinks first, then trailing progress segments drop.
fn goal_tracker_line(row: &GoalTrackerRow, width: u16, styles: &GoalTrackerStyles) -> Line<'static> {
    let width = usize::from(width);
    let head = format!("Goal {}", row.status);
    let mut progress: Vec<&str> = row.progress.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    let progress_width = |segments: &[&str]| segments.iter().map(|s| SEPARATOR.width() + s.width()).sum::<usize>();
    while !progress.is_empty() && head.width() + progress_width(&progress) > width {
        progress.pop();
    }
    let used = head.width() + progress_width(&progress);
    let mut spans = vec![
        Span::styled("Goal ", styles.label),
        Span::styled(truncate_to_width(&row.status, width.saturating_sub("Goal ".len())), styles.status),
    ];
    for segment in progress {
        spans.push(Span::styled(SEPARATOR, styles.progress));
        spans.push(Span::styled(segment.to_string(), styles.progress));
    }
    let room = width.saturating_sub(used + SEPARATOR.width());
    let detail = row.detail.split_whitespace().collect::<Vec<_>>().join(" ");
    if !detail.is_empty() && room > ELLIPSIS.width() {
        spans.push(Span::styled(SEPARATOR, styles.progress));
        spans.push(Span::styled(truncate_to_width(&detail, room), styles.detail));
    }
    Line::from(spans)
}

/// `text` cut to at most `max` display columns, ending in `…` when cut.
fn truncate_to_width(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    let budget = max.saturating_sub(ELLIPSIS.width());
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > budget {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.truncate(out.trim_end().len());
    out.push_str(ELLIPSIS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(detail: &str) -> GoalTrackerRow {
        GoalTrackerRow {
            tone: GoalTrackerTone::Active,
            status: "Pursuing".into(),
            progress: vec!["turn 3/12".into(), "1.2M tok".into(), "17m 11s".into()],
            detail: detail.into(),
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
        assert_eq!(text(&line), "Goal Pursuing · turn 3/12 · 1.2M tok · 17m 11s · Ship the release");
    }

    #[test]
    fn objective_shrinks_first_and_collapses_whitespace() {
        let line = goal_tracker_line(&row("Fix the approval\n  dialog code block overlap"), 60, &plain_styles());
        let rendered = text(&line);
        assert!(rendered.starts_with("Goal Pursuing · turn 3/12 · 1.2M tok · 17m 11s · Fix"), "{rendered}");
        assert!(rendered.ends_with('…'), "{rendered}");
        assert!(rendered.width() <= 60, "{rendered}");
        assert!(!rendered.contains('\n'));
    }

    #[test]
    fn narrow_row_drops_trailing_progress_then_the_objective() {
        let rendered = text(&goal_tracker_line(&row("Ship it"), 30, &plain_styles()));
        assert!(rendered.width() <= 30, "{rendered}");
        assert!(rendered.starts_with("Goal Pursuing · turn 3/12"), "turn count has priority: {rendered}");
        let tiny = text(&goal_tracker_line(&row("Ship it"), 14, &plain_styles()));
        assert_eq!(tiny, "Goal Pursuing");
    }

    #[test]
    fn truncation_respects_wide_characters() {
        assert_eq!(truncate_to_width("目標を達成する", 7), "目標を…");
        assert_eq!(truncate_to_width("short", 10), "short");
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
            .position(|line| line.starts_with("Goal Pursuing · turn 3/12"))
            .unwrap_or_else(|| panic!("tracker row missing: {rows:#?}"));
        let input = session.input_area().expect("input still renders");
        assert!(input.y > u16::try_from(tracker_y).unwrap(), "tracker sits above the input");
        assert_eq!(Some(input.height), input_height_without, "the input keeps its own rows");

        session.handle_command(InlineCommand::SetGoalTracker(None));
        let rows = rendered_rows(&mut session, 100, 20);
        assert!(!rows.iter().any(|line| line.contains("Goal Pursuing")), "{rows:#?}");
    }

    #[test]
    fn tiny_viewports_keep_the_input_instead_of_the_row() {
        let mut session = Session::new(InlineTheme::default(), None, 8);
        session.handle_command(InlineCommand::SetGoalTracker(Some(row("Ship it"))));
        let rows = rendered_rows(&mut session, 80, 8);
        assert!(!rows.iter().any(|line| line.contains("Goal Pursuing")), "{rows:#?}");
        assert!(session.input_area().is_some());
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
