//! Clickable shortcut hints ("CTAs").
//!
//! Every frame rebuilds one list of screen regions, each paired with the
//! command its hint names. Render code registers what it painted; the mouse
//! router looks the pointer up here, so a surface never keeps its own rects.
//! The mark on clickable text and the hover style are painted over the finished frame buffer, which keeps the cached
//! header and transcript lines valid.

use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::style::Modifier;
use ratatui::text::Line;
use vtcode_commons::ui_protocol::ToolOutputId;

use super::Session;
use super::action::Action;
use super::text_utils::display_width;

mod hints;

/// How long a new prompt ignores the mouse. Longer than the gap of a double
/// click, shorter than it takes to read the question.
const PROMPT_SETTLE_TIME: Duration = Duration::from_millis(400);

use hints::parse_key_hints;

/// What a clickable region does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CtaCommand {
    /// A rebindable action, dispatched like its key.
    Action(Action),
    /// A contextual key, replayed through the key handler.
    Key(KeyCode, KeyModifiers),
    /// Background the live foreground command, else toggle the agents drawer.
    BackgroundOrDrawer,
    ToggleLocalAgents,
    /// Select a row of the agents drawer, or open it when it is selected.
    LocalAgentRow(usize),
    /// Select a live row of the agents drawer and ask whether to stop it.
    StopLocalAgent(usize),
    /// Run `/goal` with this argument.
    Goal(&'static str),
    ToggleGoalPanel,
    /// Select a queued prompt, named by its `queue_entry_key`.
    QueuedRow(u64),
    /// Take a queued prompt back into the composer.
    EditQueued(u64),
    DeleteQueued(u64),
    ClearQueue,
    /// Open the details of one tool call.
    OpenReview(ToolOutputId),
    /// A transcript row that already toggles on click. Registered for hover
    /// only; the transcript click handler owns the toggle.
    ExpandRow(usize),
}

/// When a click on a region takes effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CtaActivation {
    Press,
    /// Only when press and release hit the same command. Used where a stray
    /// click could approve or stop work, and where dragging selects text.
    Release,
    /// Another handler owns the click.
    Unowned,
}

impl CtaCommand {
    pub(crate) fn activation(self) -> CtaActivation {
        match self {
            // `/clear` discards captured output that no key brings back.
            Self::Action(Action::ClearScreen)
            | Self::Key(..)
            | Self::StopLocalAgent(_)
            | Self::Goal(_)
            | Self::EditQueued(_)
            | Self::DeleteQueued(_)
            | Self::ClearQueue
            | Self::OpenReview(_) => CtaActivation::Release,
            Self::Action(_)
            | Self::BackgroundOrDrawer
            | Self::ToggleLocalAgents
            | Self::LocalAgentRow(_)
            | Self::QueuedRow(_)
            | Self::ToggleGoalPanel => CtaActivation::Press,
            Self::ExpandRow(_) => CtaActivation::Unowned,
        }
    }

    /// Transcript rows highlight as one block, however many rows they wrap to.
    fn is_transcript_row(self) -> bool {
        matches!(self, Self::OpenReview(_) | Self::ExpandRow(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CtaRegion {
    area: Rect,
    command: CtaCommand,
}

impl CtaRegion {
    /// Whether two regions highlight together. A wrapped row spans several
    /// regions; two separate hints for the same key do not.
    fn same_target(self, other: Self) -> bool {
        self.command == other.command && (self.command.is_transcript_row() || self.area == other.area)
    }
}

#[derive(Debug, Default)]
pub(crate) struct CtaRegistry {
    /// Off without mouse capture, and in sessions that nobody routes clicks to.
    enabled: bool,
    regions: Vec<CtaRegion>,
    pointer: Option<Position>,
    /// The command under the last press, and where that press was.
    pressed: Option<(CtaCommand, Position)>,
    /// When the visible prompt appeared.
    prompt_shown_at: Option<Instant>,
}

impl CtaRegistry {
    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// A prompt that waits for an answer took the screen.
    pub(crate) fn prompt_shown(&mut self) {
        self.prompt_shown_at = Some(Instant::now());
        self.pressed = None;
    }

    /// Whether a click may have been aimed at what the prompt now covers.
    pub(crate) fn prompt_is_settling(&self) -> bool {
        self.prompt_shown_at.is_some_and(|shown| shown.elapsed() < PROMPT_SETTLE_TIME)
    }

    #[cfg(test)]
    pub(crate) fn settle_prompt(&mut self) {
        self.prompt_shown_at = None;
    }

    /// Forget the previous frame.
    pub(crate) fn clear_regions(&mut self) {
        self.regions.clear();
    }

    /// Drop the regions that a surface painted at `area` covers. A tool row
    /// that is still pressed there is covered too.
    pub(crate) fn occlude(&mut self, area: Rect) {
        self.regions.retain(|region| !region.area.intersects(area));
        self.pressed = self
            .pressed
            .filter(|(command, at)| !(matches!(command, CtaCommand::OpenReview(_)) && area.contains(*at)));
    }

    pub(crate) fn register(&mut self, area: Rect, command: CtaCommand) {
        if self.enabled && !area.is_empty() {
            self.regions.push(CtaRegion { area, command });
        }
    }

    /// Register `needle` where it appears in `text`, painted from the left
    /// edge of the one-row `row`. Text that the row cuts off stays inert.
    pub(crate) fn register_text(&mut self, row: Rect, text: &str, needle: &str, command: CtaCommand) {
        if let Some(byte) = text.find(needle) {
            let start = display_width(&text[..byte]);
            self.register_columns(row, text, start, start + display_width(needle), command);
        }
    }

    /// Register every `<key> <label>` hint in `text`, replaying its key.
    pub(crate) fn register_key_hints(&mut self, row: Rect, text: &str) {
        if !self.enabled || row.is_empty() {
            return;
        }
        for hint in parse_key_hints(text) {
            self.register_columns(row, text, hint.start, hint.end, CtaCommand::Key(hint.code, hint.modifiers));
        }
    }

    /// [`Self::register_key_hints`] for painted lines, one row per line.
    pub(crate) fn register_line_hints(&mut self, area: Rect, lines: &[Line<'_>]) {
        for (row, line) in area.rows().zip(lines) {
            self.register_key_hints(row, &line_text(line));
        }
    }

    fn register_columns(&mut self, row: Rect, text: &str, start: usize, end: usize, command: CtaCommand) {
        let width = usize::from(row.width);
        // Cut-off text ends in an ellipsis, which owns the last column.
        let painted = if display_width(text) > width {
            width.saturating_sub(1)
        } else {
            width
        };
        if start < end && end <= painted {
            self.register(Rect::new(row.x + start as u16, row.y, (end - start) as u16, 1), command);
        }
    }

    fn region_at(&self, position: Position) -> Option<CtaRegion> {
        // Later registrations were painted on top.
        self.regions.iter().rev().find(|region| region.area.contains(position)).copied()
    }

    pub(crate) fn command_at(&self, column: u16, row: u16) -> Option<CtaCommand> {
        self.region_at(Position::new(column, row)).map(|region| region.command)
    }

    fn hovered(&self) -> Option<CtaRegion> {
        self.pointer.and_then(|pointer| self.region_at(pointer))
    }

    pub(crate) fn is_hovering(&self) -> bool {
        self.hovered().is_some()
    }

    /// Track the pointer; `true` when the highlighted target changed.
    pub(crate) fn set_pointer(&mut self, pointer: Option<(u16, u16)>) -> bool {
        let before = self.hovered();
        self.pointer = pointer.map(Position::from);
        match (before, self.hovered()) {
            (Some(before), Some(after)) => !before.same_target(after),
            (before, after) => before.is_some() || after.is_some(),
        }
    }

    pub(crate) fn press(&mut self, command: CtaCommand, column: u16, row: u16) {
        self.pressed = Some((command, Position::new(column, row)));
    }

    pub(crate) fn cancel_press(&mut self) {
        self.pressed = None;
    }

    /// The pressed command, if the pointer is still on it. A frame that moved
    /// the target away in between runs nothing, except for a tool row: output
    /// scrolls rows under a resting pointer, and opening one is harmless.
    pub(crate) fn take_released(&mut self, column: u16, row: u16) -> Option<CtaCommand> {
        let (pressed, at) = self.pressed.take()?;
        let rested = matches!(pressed, CtaCommand::OpenReview(_)) && at == Position::new(column, row);
        (rested || self.command_at(column, row) == Some(pressed)).then_some(pressed)
    }

    /// Show what is clickable before the pointer gets there: the first word of
    /// each target is underlined, as links are. It adds no text or color, so
    /// the layout and copied text stay the same.
    fn paint_marks(&self, buffer: &mut Buffer) {
        let mut previous: Option<CtaRegion> = None;
        for region in &self.regions {
            let continues = previous
                .replace(*region)
                .is_some_and(|previous| region.command.is_transcript_row() && region.same_target(previous));
            if !continues {
                underline_first_word(buffer, region.area);
            }
        }
    }

    /// Regions registered for `command`, top to bottom.
    #[cfg(test)]
    pub(crate) fn areas(&self, matches: impl Fn(CtaCommand) -> bool) -> Vec<Rect> {
        self.regions
            .iter()
            .filter(|region| matches(region.command))
            .map(|region| region.area)
            .collect()
    }
}

pub(crate) fn line_text(line: &Line<'_>) -> String {
    line.spans.iter().map(|span| span.content.as_ref()).collect()
}

impl Session {
    /// Mark clickable text and highlight the target under the pointer. Runs
    /// after every surface has painted, so nothing it touches is cached.
    pub(crate) fn paint_ctas(&self, buffer: &mut Buffer) {
        self.cta.paint_marks(buffer);
        if self.mouse_selection.is_selecting {
            return;
        }
        let Some(hovered) = self.cta.hovered() else {
            return;
        };
        // A link inside the row wins the click, so it alone lights up.
        if hovered.command.is_transcript_row() && self.hovered_transcript_file_link.is_some() {
            return;
        }
        let style = self.styles.hover_style();
        for region in self.cta.regions.iter().filter(|region| region.same_target(hovered)) {
            for row in region.area.intersection(buffer.area).rows() {
                let mut inked = row.positions().filter(|position| !is_blank(buffer, *position));
                let Some(first) = inked.next() else {
                    continue;
                };
                let last = inked.last().unwrap_or(first);
                for x in first.x..=last.x {
                    let cell = &mut buffer[(x, row.y)];
                    cell.modifier.remove(Modifier::DIM);
                    cell.set_style(style);
                }
            }
        }
    }
}

fn is_blank(buffer: &Buffer, position: Position) -> bool {
    buffer[position].symbol().trim().is_empty()
}

/// Underline the first word in `area`, skipping bullets and cursors.
fn underline_first_word(buffer: &mut Buffer, area: Rect) {
    let mut word: Vec<Position> = Vec::new();
    let mut names_something = false;
    for position in area.intersection(buffer.area).positions() {
        if is_blank(buffer, position) {
            if names_something {
                break;
            }
            word.clear();
        } else {
            names_something |= buffer[position].symbol().chars().any(char::is_alphanumeric);
            word.push(position);
        }
    }
    if names_something {
        for position in word {
            buffer[position].modifier.insert(Modifier::UNDERLINED);
        }
    }
}

#[cfg(test)]
mod tests;
