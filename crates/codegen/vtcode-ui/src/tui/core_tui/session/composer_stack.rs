//! The composer stack: one-line rows between the transcript and the input for
//! the goal, the task list, the running agents, and the queued prompts.
//!
//! Every row reads `<Label> <status> · <progress…> · <detail>` with its actions
//! at the right edge, and a click on the text opens the row's docked panel.
//! [`Session::measure_frame`] reserves the stack inside the input region and
//! both render paths carve it off the top before they paint the input, so the
//! input block, status line, and bottom panels keep their own geometry.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use tui_shimmer::shimmer_spans_with_style_at_phase;
use unicode_width::UnicodeWidthStr;
use vtcode_commons::preview;

use super::cta::CtaCommand;
use super::*;

/// Blank row above the stack, separating it from the transcript content
/// (including the pinned progress row) directly above.
const TOP_PADDING: u16 = 1;
/// Smallest viewport that still shows a row; tiny terminals keep the input.
const MIN_VIEWPORT_ROWS: u16 = 12;
/// One stack row per this many viewport rows, so a full stack never squeezes
/// the transcript out of a short terminal.
const VIEWPORT_ROWS_PER_STACK_ROW: u16 = 6;
/// Narrower rows keep their columns for the status and the detail.
const ACTIONS_MIN_COLUMNS: u16 = 40;
/// Blank columns before each action.
const ACTION_GAP: u16 = 2;
const SEPARATOR: &str = " · ";
const ELLIPSIS: &str = "…";
/// Checkmark of a finished row, single-width so the row geometry stays exact.
const DONE_CHECKMARK: &str = "✓ ";

/// How the status of a row is colored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StackTone {
    Active,
    Warning,
    Error,
    Muted,
    /// Finished well; also puts a checkmark before the status.
    Done,
}

/// A hint at the right edge of a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StackAction {
    pub(crate) text: String,
    pub(crate) command: CtaCommand,
    /// The text names no key, so it is useless without a mouse.
    pub(crate) mouse_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StackRow {
    pub(crate) label: &'static str,
    pub(crate) tone: StackTone,
    /// Whether the status names live work that the loading shimmer animates.
    pub(crate) live: bool,
    pub(crate) status: String,
    pub(crate) progress: Vec<String>,
    pub(crate) detail: String,
    /// Runs on a click on the row's text.
    pub(crate) command: CtaCommand,
    /// Left to right. A row without room drops them from the left.
    pub(crate) actions: Vec<StackAction>,
}

/// Which rows the current frame painted. The status line leaves out what the
/// stack already says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PaintedStack {
    pub(crate) agents: bool,
    pub(crate) queue: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StackSlot {
    Goal,
    Tasks,
    Agents,
    Queue,
}

impl StackSlot {
    /// Slots in the order in which a short terminal gives them up. The status
    /// line still covers the agents; nothing else shows the rest.
    const DROP_ORDER: [Self; 3] = [Self::Agents, Self::Tasks, Self::Goal];
}

impl Session {
    fn stack_rows(&self, viewport_rows: u16) -> Vec<(StackSlot, StackRow)> {
        if viewport_rows < MIN_VIEWPORT_ROWS {
            return Vec::new();
        }
        let mut rows: Vec<_> = [
            (StackSlot::Goal, self.goal_stack_row()),
            (StackSlot::Tasks, self.task_stack_row()),
            (StackSlot::Agents, self.agents_stack_row.clone()),
            (StackSlot::Queue, self.queue_stack_row()),
        ]
        .into_iter()
        .filter_map(|(slot, row)| row.map(|row| (slot, row)))
        .collect();
        let limit = usize::from(viewport_rows / VIEWPORT_ROWS_PER_STACK_ROW);
        for slot in StackSlot::DROP_ORDER {
            if rows.len() <= limit {
                break;
            }
            rows.retain(|(shown, _)| *shown != slot);
        }
        rows
    }

    /// Rows reserved for the stack in a viewport of `viewport_rows`.
    pub(crate) fn composer_stack_height(&self, viewport_rows: u16) -> u16 {
        match self.stack_rows(viewport_rows).len() as u16 {
            0 => 0,
            rows => rows + TOP_PADDING,
        }
    }

    /// Replace the row for subagents and background commands.
    pub(crate) fn set_agents_stack_row(&mut self, row: Option<StackRow>) {
        if self.agents_stack_row != row {
            self.agents_stack_row = row;
            self.mark_visual_dirty();
        }
    }

    /// Paint the stack at the top of `input_area` and return the rest for the
    /// input. A region without room for all of it leaves the input whole.
    pub(crate) fn render_composer_stack(&mut self, frame: &mut Frame<'_>, input_area: Rect) -> Rect {
        self.painted_stack = PaintedStack::default();
        let rows = self.stack_rows(frame.area().height);
        let height = rows.len() as u16 + TOP_PADDING;
        if rows.is_empty() || input_area.height <= height {
            return input_area;
        }
        let stack_area = Rect { height, ..input_area };
        Clear.render(stack_area, frame.buffer_mut());
        frame.buffer_mut().set_style(stack_area, self.styles.default_style());
        for ((slot, row), area) in rows.iter().zip(stack_area.rows().skip(usize::from(TOP_PADDING))) {
            self.render_stack_row(frame, area, row);
            self.painted_stack.agents |= *slot == StackSlot::Agents;
            self.painted_stack.queue |= *slot == StackSlot::Queue;
        }
        Rect::new(input_area.x, input_area.y + height, input_area.width, input_area.height - height)
    }

    fn render_stack_row(&mut self, frame: &mut Frame<'_>, area: Rect, row: &StackRow) {
        let buf = frame.buffer_mut();
        let mut text_end = area.right();
        // Right to left, so that the last action keeps its place.
        for action in row.actions.iter().rev() {
            let columns = action.text.width() as u16;
            let taken = area.right() - text_end + columns + ACTION_GAP;
            if area.width < ACTIONS_MIN_COLUMNS || taken > area.width / 2 {
                break;
            }
            if action.mouse_only && !self.cta.is_enabled() {
                continue;
            }
            // The gap belongs to neither neighbor.
            let x = text_end - columns;
            buf.set_string(x, area.y, &action.text, self.styles.muted_text_style());
            self.cta.register(Rect::new(x, area.y, columns, 1), action.command);
            text_end = x - ACTION_GAP;
        }
        let text_width = text_end - area.x;
        let phase = (row.live && self.appearance.should_animate_progress_status()).then(|| self.shimmer_state.phase());
        let line = stack_line(row, text_width, &StackStyles::new(self, row.tone), phase);
        buf.set_line(area.x, area.y, &line, text_width);
        self.cta.register(Rect::new(area.x, area.y, text_width, 1), row.command);
    }
}

#[derive(Default)]
struct StackStyles {
    label: Style,
    status: Style,
    progress: Style,
    detail: Style,
}

impl StackStyles {
    fn new(session: &Session, tone: StackTone) -> Self {
        let styles = &session.styles;
        let status = match tone {
            StackTone::Active | StackTone::Done => styles.accent_style(),
            StackTone::Warning => styles.warning_style(),
            StackTone::Error => {
                let color = session.text_fallback(InlineMessageKind::Error);
                ratatui_style_from_inline(
                    &InlineTextStyle { color, ..InlineTextStyle::default() },
                    session.theme.foreground,
                )
            }
            StackTone::Muted => styles.muted_text_style(),
        };
        Self {
            label: styles.accent_style().add_modifier(Modifier::BOLD),
            status: status.add_modifier(Modifier::BOLD),
            progress: styles.muted_text_style(),
            detail: styles.default_style(),
        }
    }
}

/// Fit the row into `width` columns. The detail shrinks first, then trailing
/// progress segments drop.
fn stack_line(row: &StackRow, width: u16, styles: &StackStyles, shimmer_phase: Option<f32>) -> Line<'static> {
    let width = usize::from(width);
    let label = format!("{} ", row.label);
    let checkmark = if row.tone == StackTone::Done {
        DONE_CHECKMARK
    } else {
        ""
    };
    let head_width = label.width() + checkmark.width() + row.status.width();
    let mut progress: Vec<&str> = row.progress.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    let progress_width = |segments: &[&str]| segments.iter().map(|s| SEPARATOR.width() + s.width()).sum::<usize>();
    while !progress.is_empty() && head_width + progress_width(&progress) > width {
        progress.pop();
    }
    let used = head_width + progress_width(&progress);
    let status_room = width.saturating_sub(label.width() + checkmark.width());
    let status = preview::truncate_with_ellipsis(&row.status, status_room, ELLIPSIS);
    let mut spans = vec![
        Span::styled(label, styles.label),
        Span::styled(checkmark, styles.status),
    ];
    match shimmer_phase {
        Some(phase) => spans.extend(shimmer_spans_with_style_at_phase(&status, styles.status, phase)),
        None => spans.push(Span::styled(status, styles.status)),
    }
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
mod tests;
