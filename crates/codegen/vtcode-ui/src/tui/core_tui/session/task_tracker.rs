//! Task tracker row: one line between the goal row (when shown) and the
//! input, with a blank padding row above it so the container never touches
//! the content directly above.
//!
//! Mirrors the goal tracker: [`Session::measure_frame`] reserves both rows
//! inside the input region and both render paths carve them off the top
//! before painting the input, so the input block, status line, and bottom
//! panels keep their own geometry.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;
use vtcode_commons::preview;

use super::action::Action;
use super::cta::CtaCommand;
use super::*;
use crate::tui::core_tui::types::{TaskTrackerRow, TaskTrackerTone};

/// Rows the tracker occupies when shown.
const TASK_TRACKER_HEIGHT: u16 = 1;
/// Blank rows above the tracker text, separating the task container from the
/// content pinned directly above it.
const TASK_TRACKER_TOP_PADDING: u16 = 1;
/// Smallest viewport that still shows the row; tiny terminals keep the input.
const TASK_TRACKER_MIN_VIEWPORT_ROWS: u16 = 12;
const SEPARATOR: &str = " · ";
const ELLIPSIS: &str = "…";
/// Checkmark marking a finished checklist, single-width so the row geometry
/// below stays exact.
const COMPLETE_CHECKMARK: &str = "✓ ";

impl Session {
    /// Replace the tracked task row; redraws only when it changed.
    pub(crate) fn set_task_tracker(&mut self, row: Option<TaskTrackerRow>) {
        if self.task_tracker != row {
            let progress = row
                .as_ref()
                .map(|row| row.status.split_whitespace().next().unwrap_or(&row.status).to_string());
            self.set_task_panel_progress_label(progress);
            self.task_tracker = row;
            self.mark_visual_dirty();
        }
    }

    /// Rows reserved for the tracker in a viewport of `viewport_rows`:
    /// the top padding row plus the tracker text row.
    pub(crate) fn task_tracker_height(&self, viewport_rows: u16) -> u16 {
        if self.task_tracker.is_some() && viewport_rows >= TASK_TRACKER_MIN_VIEWPORT_ROWS {
            TASK_TRACKER_HEIGHT + TASK_TRACKER_TOP_PADDING
        } else {
            0
        }
    }

    /// Paint the tracker below its top padding row at the top of
    /// `input_area`, returning the remainder for the input.
    pub(crate) fn render_task_tracker(&mut self, frame: &mut Frame<'_>, input_area: Rect) -> Rect {
        let height = self.task_tracker_height(frame.area().height);
        let Some(row) = self.task_tracker.as_ref().filter(|_| height > 0 && input_area.height > height) else {
            return input_area;
        };
        let padding_area = Rect::new(input_area.x, input_area.y, input_area.width, TASK_TRACKER_TOP_PADDING);
        let row_area =
            Rect::new(input_area.x, input_area.y + TASK_TRACKER_TOP_PADDING, input_area.width, TASK_TRACKER_HEIGHT);
        let mut line = task_tracker_line(row, row_area.width, &TaskTrackerStyles::from_session(self));
        if let Some(key) = self.primary_binding_label(Action::ToggleTaskPanel) {
            push_right_aligned(&mut line, key, row_area.width, self.styles.muted_text_style());
        }
        let buf = frame.buffer_mut();
        Clear.render(padding_area, buf);
        buf.set_style(padding_area, self.styles.default_style());
        buf.set_style(row_area, self.styles.default_style());
        buf.set_line(row_area.x, row_area.y, &line, row_area.width);
        self.cta.register(row_area, CtaCommand::Action(Action::ToggleTaskPanel));
        Rect::new(input_area.x, input_area.y + height, input_area.width, input_area.height - height)
    }
}

/// Append `text` at the right edge when it fits with a clear gap.
fn push_right_aligned(line: &mut Line<'static>, text: &str, width: u16, style: Style) {
    const MIN_GAP: usize = 2;
    let used = line.width() + text.width();
    if let Some(gap) = usize::from(width).checked_sub(used).filter(|gap| *gap >= MIN_GAP) {
        line.push_span(Span::raw(" ".repeat(gap)));
        line.push_span(Span::styled(text.to_owned(), style));
    }
}

struct TaskTrackerStyles {
    label: Style,
    status: Style,
    progress: Style,
    detail: Style,
}

impl TaskTrackerStyles {
    fn from_session(session: &Session) -> Self {
        let styles = &session.styles;
        let tone = session.task_tracker.as_ref().map_or(TaskTrackerTone::Active, |row| row.tone);
        let status = match tone {
            TaskTrackerTone::Active => styles.accent_style(),
            TaskTrackerTone::Complete => styles.accent_style().add_modifier(Modifier::BOLD),
            TaskTrackerTone::Blocked => {
                let color = session.text_fallback(InlineMessageKind::Error);
                ratatui_style_from_inline(
                    &InlineTextStyle { color, ..InlineTextStyle::default() },
                    session.theme.foreground,
                )
            }
        };
        Self {
            label: styles.accent_style().add_modifier(Modifier::BOLD),
            status: status.add_modifier(Modifier::BOLD),
            progress: styles.muted_text_style(),
            detail: styles.default_style(),
        }
    }
}

/// Fit the row into `width` columns: `Tasks <status> · <progress…> · <detail>`,
/// with a `✓` before the status of a finished checklist.
/// The detail shrinks first, then trailing progress segments drop.
fn task_tracker_line(row: &TaskTrackerRow, width: u16, styles: &TaskTrackerStyles) -> Line<'static> {
    let width = usize::from(width);
    let checkmark = if row.tone == TaskTrackerTone::Complete {
        COMPLETE_CHECKMARK
    } else {
        ""
    };
    let head = format!("Tasks {checkmark}{}", row.status);
    let mut progress: Vec<&str> = row.progress.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    let progress_width = |segments: &[&str]| segments.iter().map(|s| SEPARATOR.width() + s.width()).sum::<usize>();
    while !progress.is_empty() && head.width() + progress_width(&progress) > width {
        progress.pop();
    }
    let used = head.width() + progress_width(&progress);
    let mut spans = vec![
        Span::styled("Tasks ", styles.label),
        Span::styled(checkmark.to_string(), styles.status),
        Span::styled(
            preview::truncate_with_ellipsis(
                &row.status,
                width.saturating_sub("Tasks ".len() + checkmark.width()),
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

    fn row(detail: &str) -> TaskTrackerRow {
        TaskTrackerRow {
            tone: TaskTrackerTone::Active,
            status: "2/5 done".into(),
            progress: vec!["3 in progress".into()],
            detail: detail.into(),
        }
    }

    fn plain_styles() -> TaskTrackerStyles {
        TaskTrackerStyles {
            label: Style::default(),
            status: Style::default(),
            progress: Style::default(),
            detail: Style::default(),
        }
    }

    fn plain(line: &Line<'_>) -> String {
        line.spans.iter().map(|span| span.content.as_ref()).collect()
    }

    #[test]
    fn line_shows_counts_current_and_title() {
        let line = task_tracker_line(&row("Write the tests"), 80, &plain_styles());
        assert_eq!(plain(&line), "Tasks 2/5 done · 3 in progress · Write the tests");
    }

    #[test]
    fn line_marks_complete_with_checkmark() {
        let mut row = row("Write the tests");
        row.tone = TaskTrackerTone::Complete;
        let line = task_tracker_line(&row, 80, &plain_styles());
        assert_eq!(plain(&line), "Tasks ✓ 2/5 done · 3 in progress · Write the tests");
    }

    #[test]
    fn line_truncates_detail_before_dropping_progress() {
        let line = task_tracker_line(&row("A very long checklist title that will not fit"), 40, &plain_styles());
        let text = plain(&line);
        assert!(text.starts_with("Tasks 2/5 done · 3 in progress · "), "{text}");
        assert!(text.ends_with('…'), "{text}");
        assert!(text.width() <= 40, "{text}");
    }

    #[test]
    fn line_drops_progress_segments_when_narrow() {
        let line = task_tracker_line(&row("Write the tests"), 18, &plain_styles());
        let text = plain(&line);
        assert_eq!(text, "Tasks 2/5 done");
    }

    #[test]
    fn line_never_exceeds_width_at_tiny_widths() {
        // Regression: the old local truncate returned "…" even for a zero
        // budget, so at the label width the line rendered "Tasks …" past
        // its budget. The shared helper returns "" at width 0. (Below the
        // label width the label itself is clipped by the terminal, as with
        // the goal row, so the contract starts at the label width.)
        let at_label = plain(&task_tracker_line(&row("Write the tests"), 6, &plain_styles()));
        assert_eq!(at_label, "Tasks ", "zero status budget renders no ellipsis");
        for width in [6u16, 7, 10, 13, 18] {
            let line = task_tracker_line(&row("Write the tests"), width, &plain_styles());
            let text = plain(&line);
            assert!(text.width() <= usize::from(width), "width {width}: {text:?}");
        }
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
}
