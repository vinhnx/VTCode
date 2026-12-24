//! Terminal grid state for the desktop's user-controlled PTY.
//!
//! Rio owns the grid, scrollback, alternate screen, and parser. Keeping the
//! grid here avoids flattening styles or losing terminal replies on the way
//! to the desktop renderer.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::Rgba;
use rio_vt::ansi::CursorShape;
use rio_vt::config::colors::{AnsiColor, ColorArray, NamedColor, term::List, term::TermColors};
use rio_vt::crosswords::grid::{Dimensions, Grid, Scroll};
use rio_vt::crosswords::pos::{Column, CursorState, Line, Pos, Side};
use rio_vt::crosswords::square::{Square, Wide};
use rio_vt::crosswords::style::StyleFlags;
use rio_vt::crosswords::{Crosswords, CrosswordsSize, Mode};
use rio_vt::event::{EventListener, RioEvent, WindowId};
use rio_vt::performer::handler::Processor;
use rio_vt::selection::{Selection, SelectionRange, SelectionType};

use super::themes::{TEXT_CONTRAST, contrast_ratio};

#[derive(Clone, Default)]
struct TerminalEvents(Rc<RefCell<Vec<RioEvent>>>);

impl EventListener for TerminalEvents {
    fn send_event(&self, event: RioEvent, _: WindowId) {
        self.0.borrow_mut().push(event);
    }

    fn send_event_with_high_priority(&self, event: RioEvent, _: WindowId) {
        self.0.borrow_mut().push(event);
    }
}

pub(super) struct TerminalScreen {
    terminal: Crosswords<TerminalEvents>,
    parser: Processor,
    events: TerminalEvents,
    /// Monotonic projection revision. Every mutation of visible grid state
    /// bumps it so the row projection can be memoized across unrelated
    /// repaints instead of reflattening the whole viewport each frame.
    revision: u64,
    /// Off while another part of the app has focus: the block cursor is what
    /// shows that typing goes to the shell.
    cursor_shown: bool,
    /// Fill behind selected cells. `None` swaps their colors instead.
    selection_fill: Option<Rgba>,
}

impl TerminalScreen {
    pub(super) fn new(columns: u16, rows: u16, scrollback: usize) -> Self {
        let events = TerminalEvents::default();
        let terminal =
            Crosswords::new(size(columns, rows), CursorShape::Block, events.clone(), WindowId::from(0), 0, scrollback);
        Self {
            terminal,
            parser: Processor::default(),
            events,
            revision: 0,
            cursor_shown: true,
            selection_fill: None,
        }
    }

    /// Current projection revision. Read-only callers compare it to decide
    /// whether a cached `display_rows` projection is still valid.
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn process(&mut self, bytes: &[u8]) -> Vec<RioEvent> {
        self.parser.advance(&mut self.terminal, bytes);
        self.bump_revision();
        std::mem::take(&mut *self.events.0.borrow_mut())
    }

    pub(super) fn resize(&mut self, columns: u16, rows: u16) -> Vec<RioEvent> {
        self.terminal.resize(size(columns, rows));
        self.bump_revision();
        std::mem::take(&mut *self.events.0.borrow_mut())
    }

    #[cfg(test)]
    pub(super) fn history_size(&self) -> usize {
        self.terminal.history_size()
    }

    #[cfg(test)]
    pub(super) fn scroll(&mut self, lines: i32) -> Vec<RioEvent> {
        self.terminal.scroll_display(Scroll::Delta(lines));
        self.bump_revision();
        std::mem::take(&mut *self.events.0.borrow_mut())
    }

    #[cfg(test)]
    pub(super) fn grid(&self) -> &Grid<Square> {
        &self.terminal.grid
    }

    /// Per-session palette overrides set by terminal applications.
    pub(super) fn color_overrides(&self) -> &TermColors {
        &self.terminal.colors
    }

    /// Resolve an ANSI palette entry against the current desktop palette.
    pub(super) fn palette_color(&self, index: u8, fallback: ColorArray) -> ColorArray {
        self.terminal.colors[usize::from(index)].unwrap_or(fallback)
    }

    pub(super) fn set_cursor_shown(&mut self, shown: bool) {
        if self.cursor_shown != shown {
            self.cursor_shown = shown;
            self.bump_revision();
        }
    }

    pub(super) fn set_selection_fill(&mut self, fill: Rgba) {
        if self.selection_fill != Some(fill) {
            self.selection_fill = Some(fill);
            self.bump_revision();
        }
    }

    pub(super) fn cursor(&self) -> CursorState {
        self.terminal.cursor()
    }

    /// Alternate-screen apps own the viewport: no scrollback, so the wheel
    /// becomes arrow keys instead of history motion.
    pub(super) fn in_alternate_screen(&self) -> bool {
        self.mode().contains(Mode::ALT_SCREEN)
    }

    pub(super) fn mode(&self) -> Mode {
        self.terminal.mode()
    }

    /// Whether the program takes a paste as text, so its line breaks do not
    /// act as Return. Shells turn this on when their prompt is ready.
    pub(super) fn brackets_paste(&self) -> bool {
        self.mode().contains(Mode::BRACKETED_PASTE)
    }

    /// Clipboard text as terminal input. Control characters are dropped so a
    /// paste cannot end its own bracket, send Ctrl-C, or drive the line editor;
    /// line breaks become the carriage return that Enter sends.
    pub(super) fn paste_bytes(&self, text: &str) -> Vec<u8> {
        let text: String = text
            .replace("\r\n", "\r")
            .replace('\n', "\r")
            .chars()
            .filter(|character| !character.is_control() || matches!(character, '\t' | '\r'))
            .collect();
        if self.brackets_paste() {
            [b"\x1b[200~".as_slice(), text.as_bytes(), b"\x1b[201~"].concat()
        } else {
            text.into_bytes()
        }
    }

    /// Start a selection at a visible grid cell. Invalid coordinates clear
    /// it. Single-point `Semantic`/`Lines` selections expand to the word or
    /// row under the cell (plus bracket matching for semantic).
    pub(super) fn start_selection(&mut self, row: usize, column: usize, side: Side, ty: SelectionType) {
        self.terminal.selection = self
            .viewport_position(row, column)
            .map(|position| Selection::new(ty, position, side));
        self.bump_revision();
    }

    /// Extend the current selection to a visible grid cell, in either
    /// direction and with both end cells included. Returns whether there was a
    /// selection to extend.
    pub(super) fn extend_selection(&mut self, row: usize, column: usize) -> bool {
        let Some(position) = self.viewport_position(row, column) else {
            return false;
        };
        let Some(selection) = self.terminal.selection.as_mut() else {
            return false;
        };
        selection.update(position, Side::Right);
        selection.include_all();
        self.bump_revision();
        true
    }

    pub(super) fn clear_selection(&mut self) {
        self.terminal.selection = None;
        self.bump_revision();
    }

    /// Select the whole scrollback plus the screen, down to the last row with
    /// text: empty rows below the prompt stay unmarked. Rio absolute
    /// rows put history at negative `Line`s, so the anchor is the oldest
    /// history row; alternate-screen grids report no history and the
    /// selection naturally stays on screen. Scroll position never shrinks it.
    pub(super) fn select_all(&mut self) {
        let (rows, columns) = (self.terminal.grid.screen_lines(), self.terminal.grid.columns());
        if rows == 0 || columns == 0 {
            return;
        }
        let (Some(screen_end), Some(history)) =
            (i32::try_from(rows - 1).ok(), i32::try_from(self.terminal.history_size()).ok())
        else {
            return;
        };
        let has_text = |row: &i32| {
            (0..columns).any(|column| {
                let mut glyphs = self.terminal.grid.cell_text(Pos::new(Line(*row), Column(column)));
                glyphs.any(|glyph| glyph != '\0' && !glyph.is_whitespace())
            })
        };
        let last_row = (0..=screen_end).rev().find(has_text).unwrap_or(0);
        let last_col = columns - 1;
        let first_row = if self.in_alternate_screen() { 0 } else { -history };
        self.terminal.selection =
            Some(Selection::new(SelectionType::Simple, Pos::new(Line(first_row), Column(0)), Side::Left));
        if let Some(selection) = self.terminal.selection.as_mut() {
            selection.update(Pos::new(Line(last_row), Column(last_col)), Side::Right);
        }
        self.bump_revision();
    }

    /// Scroll the viewport by a Rio target (page, top, bottom).
    pub(super) fn scroll_to(&mut self, target: Scroll) -> Vec<RioEvent> {
        self.terminal.scroll_display(target);
        self.bump_revision();
        std::mem::take(&mut *self.events.0.borrow_mut())
    }

    pub(super) fn selection_range(&self) -> Option<SelectionRange> {
        self.terminal.selection.as_ref()?.to_range(&self.terminal)
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        self.terminal.selection_to_string()
    }

    fn viewport_position(&self, row: usize, column: usize) -> Option<Pos> {
        let grid = &self.terminal.grid;
        if row >= grid.screen_lines() || column >= grid.columns() {
            return None;
        }
        let row = i32::try_from(row).ok()?;
        let offset = i32::try_from(grid.display_offset()).ok()?;
        Some(Pos::new(Line(row.checked_sub(offset)?), Column(column)))
    }
}

fn size(columns: u16, rows: u16) -> CrosswordsSize {
    CrosswordsSize::new(usize::from(columns.max(1)), usize::from(rows.max(1)))
}

/// One styled text run for the panel renderer: the logical row model shared
/// by the grid projection and its tests. Inverse and dim are already in the
/// colors, and concealed text is already blank. Blinking text stays still.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TerminalRowRun {
    pub(super) text: String,
    /// Grid columns the run covers. Fonts seldom draw a wide glyph exactly two
    /// cells wide, so the renderer sizes runs by this and not by their text.
    pub(super) columns: usize,
    /// Holds one wide glyph and takes no more cells.
    wide: bool,
    pub(super) fg: Rgba,
    pub(super) bg: Rgba,
    pub(super) bold: bool,
    pub(super) italic: bool,
    /// Every underline shape is drawn as one plain line.
    pub(super) underline: bool,
    pub(super) strikeout: bool,
    /// Default-background cell: the renderer leaves it transparent so the
    /// grid always matches the panel, no matter how stale the palette is.
    /// Only explicit SGR backgrounds (and inverse/cursor/selection swaps,
    /// which repaint the cell) carry `false` and paint `bg`.
    pub(super) default_bg: bool,
}

impl TerminalScreen {
    /// Visible rows as coalesced style runs with the cursor cell inverted
    /// unless the cursor is hidden (e.g. scrolled into history).
    pub(super) fn display_rows(&self, palette: &List) -> Vec<Vec<TerminalRowRun>> {
        let grid = &self.terminal.grid;
        let columns = grid.columns();
        if columns == 0 {
            return Vec::new();
        }
        let cursor = self.cursor_cell(grid);
        let selected = self.selection_range();
        let offset = i32::try_from(grid.display_offset()).ok();
        let cells: Vec<_> = grid.display_iter().collect();
        cells
            .chunks(columns)
            .enumerate()
            .map(|(row, chunk)| {
                let line = offset.and_then(|offset| i32::try_from(row).ok().and_then(|row| row.checked_sub(offset)));
                let mut runs = Vec::new();
                for (column, cell) in chunk.iter().enumerate() {
                    let highlighted = line.is_some_and(|grid_line| {
                        selected
                            .as_ref()
                            .is_some_and(|range| selection_contains(range, grid_line, column))
                    });
                    self.push_cell(&mut runs, cell.pos, (row, column), cursor, highlighted, palette);
                }
                if runs.is_empty() {
                    let fg = self.resolve_color(AnsiColor::Named(NamedColor::Foreground), palette);
                    let bg = self.resolve_color(AnsiColor::Named(NamedColor::Background), palette);
                    runs.push(TerminalRowRun {
                        text: " ".into(),
                        columns: 1,
                        wide: false,
                        fg,
                        bg,
                        bold: false,
                        italic: false,
                        underline: false,
                        strikeout: false,
                        default_bg: true,
                    });
                }
                runs
            })
            .collect()
    }

    /// Cursor position as a visible `(row, column)` cell, if shown.
    fn cursor_cell(&self, grid: &Grid<Square>) -> Option<(usize, usize)> {
        let cursor = self.cursor();
        if !self.cursor_shown || cursor.content == CursorShape::Hidden {
            return None;
        }
        let offset = i32::try_from(grid.display_offset()).ok()?;
        let row = usize::try_from(cursor.pos.row.0.checked_add(offset)?).ok()?;
        let column = cursor.pos.col.0;
        (row < grid.screen_lines() && column < grid.columns()).then_some((row, column))
    }

    fn push_cell(
        &self,
        runs: &mut Vec<TerminalRowRun>,
        position: Pos,
        cell: (usize, usize),
        cursor: Option<(usize, usize)>,
        selected: bool,
        palette: &List,
    ) {
        let grid = &self.terminal.grid;
        let square = &grid[position];
        let columns = match square.wide() {
            Wide::Spacer => return,
            Wide::Wide => 2,
            Wide::Narrow | Wide::LeadingSpacer => 1,
        };
        let style = grid.style_of(square);
        let (mut fg, mut bg) = (self.resolve_color(style.fg, palette), self.resolve_color(style.bg, palette));
        let at_cursor = Some(cell) == cursor;
        let fill = self.selection_fill.filter(|_| selected && !at_cursor);
        let swapped = style.flags.contains(StyleFlags::INVERSE) || at_cursor || (selected && fill.is_none());
        if swapped {
            std::mem::swap(&mut fg, &mut bg);
        }
        let readable = |text: Rgba, ground: Rgba| contrast_ratio(text.into(), ground.into()) >= TEXT_CONTRAST;
        if let Some(fill) = fill {
            bg = fill;
            // A color picked for another background may vanish on this one.
            if !readable(fg, fill) {
                fg = self.resolve_color(AnsiColor::Named(NamedColor::Foreground), palette);
            }
        } else if !swapped && style.fg == AnsiColor::Named(NamedColor::Foreground) && !readable(fg, bg) {
            // A program that sets only the background leaves the text color to
            // the terminal, so take whichever default reads on it.
            let other = self.resolve_color(AnsiColor::Named(NamedColor::Background), palette);
            if contrast_ratio(other.into(), bg.into()) > contrast_ratio(fg.into(), bg.into()) {
                fg = other;
            }
        }
        if style.flags.contains(StyleFlags::DIM) && readable(fg, bg) {
            fg = dimmed(fg, bg);
        }
        let bold = style.flags.contains(StyleFlags::BOLD);
        let italic = style.flags.contains(StyleFlags::ITALIC);
        let underline = style.flags.intersects(StyleFlags::ALL_UNDERLINES);
        let strikeout = style.flags.contains(StyleFlags::STRIKEOUT);
        // Concealed text shows while selected: copying it, or adding it to a
        // message, must not hand over anything the user could not see.
        let hidden = style.flags.contains(StyleFlags::HIDDEN) && !selected;
        // A swap repaints the cell with the foreground color, so even a
        // default-background cell stops being transparent once swapped.
        let default_bg = matches!(style.bg, AnsiColor::Named(NamedColor::Background)) && !swapped && fill.is_none();
        // With its combining marks. Rio blanks cells with NUL; the renderer
        // wants spaces.
        let glyphs = grid
            .cell_text(position)
            .map(|glyph| if glyph == '\0' || hidden { ' ' } else { glyph });
        // A wide glyph stands alone, so its own box corrects its width before
        // the next cell.
        if columns == 1
            && let Some(run) = runs.last_mut()
            && !run.wide
            && run.fg == fg
            && run.bg == bg
            && run.bold == bold
            && run.italic == italic
            && run.underline == underline
            && run.strikeout == strikeout
            && run.default_bg == default_bg
        {
            run.text.extend(glyphs);
            run.columns += 1;
        } else {
            runs.push(TerminalRowRun {
                text: glyphs.collect(),
                columns,
                wide: columns == 2,
                fg,
                bg,
                bold,
                italic,
                underline,
                strikeout,
                default_bg,
            });
        }
    }

    fn resolve_color(&self, color: AnsiColor, palette: &List) -> Rgba {
        let [red, green, blue, alpha] = match color {
            AnsiColor::Named(named) => palette[named],
            AnsiColor::Indexed(index) => self.palette_color(index, palette[usize::from(index)]),
            AnsiColor::Spec(rgb) => [
                f32::from(rgb.r) / 255.0,
                f32::from(rgb.g) / 255.0,
                f32::from(rgb.b) / 255.0,
                1.0,
            ],
        };
        Rgba { r: red, g: green, b: blue, a: alpha }
    }
}

/// Faint text, as far toward its background as it stays readable.
fn dimmed(text: Rgba, ground: Rgba) -> Rgba {
    let blend = |amount: f32| {
        let mix = |from: f32, to: f32| from + (to - from) * amount;
        Rgba {
            r: mix(text.r, ground.r),
            g: mix(text.g, ground.g),
            b: mix(text.b, ground.b),
            a: text.a,
        }
    };
    [0.4, 0.3, 0.2, 0.1]
        .into_iter()
        .map(blend)
        .find(|faint| contrast_ratio((*faint).into(), ground.into()) >= TEXT_CONTRAST)
        .unwrap_or(text)
}

/// Row-major membership for a normalized [`SelectionRange`]: the first line
/// runs from the start column, middle lines span fully, the last runs to the
/// end column (inclusive, matching [`TerminalScreen::selected_text`]).
fn selection_contains(range: &SelectionRange, line: i32, column: usize) -> bool {
    let (start_line, start_column) = (range.start.row.0, range.start.col.0);
    let (end_line, end_column) = (range.end.row.0, range.end.col.0);
    if line < start_line || line > end_line {
        return false;
    }
    if line > start_line && line < end_line {
        return true;
    }
    if start_line == end_line {
        return column >= start_column && column <= end_column;
    }
    if line == start_line {
        column >= start_column
    } else {
        column <= end_column
    }
}

#[cfg(test)]
mod tests;
