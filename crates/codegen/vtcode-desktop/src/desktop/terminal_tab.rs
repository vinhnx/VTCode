//! Retained state for one user-controlled terminal tab.

use std::cell::RefCell;
use std::path::Path;
use std::sync::mpsc::TryRecvError;

use anyhow::Result;
use gpui_kit::{Hsla, Rgba, component::theme::ThemeColor};
use portable_pty::PtySize;
use rio_vt::config::colors::{
    ColorRgb, Colors, NamedColor,
    term::{COUNT, List},
};
use rio_vt::crosswords::Mode;
use rio_vt::crosswords::grid::Scroll;
use rio_vt::crosswords::pos::Side;
use rio_vt::event::{RioEvent, WindowSize};
use rio_vt::selection::SelectionType;

use super::terminal_process::{TerminalProcess, TerminalProcessEvent};
use super::terminal_program_status::{TerminalProgramStatus, TerminalProgramStatusSummary};
use super::terminal_screen::TerminalScreen;

const MAX_EVENTS_PER_DRAIN: usize = 64;
/// View-bound events kept per drain batch. Rio emits one event per BEL
/// with no coalescing, so a bell flood would otherwise grow this vec by
/// ~500k entries per pump tick; the pump drops these today and no
/// legitimate batch nears this ceiling.
const MAX_VIEW_EVENTS_PER_DRAIN: usize = 256;
const SCROLLBACK_LINES: usize = 10_000;

pub(super) struct TerminalDrain {
    pub(super) changed: bool,
    /// Raw view events for this drain. The pump drops them today (bells,
    /// titles, and cwd have no view surface yet); tests inspect the routing.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "view events have no production surface yet; tests inspect the routing"
        )
    )]
    pub(super) events: Vec<RioEvent>,
}

/// Rio's compiled-in default table, parsed once: `Colors::default()` runs
/// `ColorBuilder::from_hex` per slot, and each parse compiles two regexes
/// with no cache, so rebuilding it per settings frame cost ~50ms (samply:
/// hundreds of NFA builds per frame across the five scheme previews). Rio
/// defaults never change within a binary; every palette below starts here
/// and overwrites its slots.
fn default_list() -> List {
    static DEFAULT: std::sync::LazyLock<List> = std::sync::LazyLock::new(|| List::from(&Colors::default()));
    *DEFAULT
}

pub(super) fn palette_for_theme(colors: &ThemeColor, dark: bool) -> List {
    let mut palette = default_list();
    if !dark {
        for (slot, color) in super::themes::light_ansi_slots().into_iter().enumerate() {
            palette[slot] = color;
        }
    }
    apply_chrome_slots(&mut palette, colors);
    palette
}

/// Fixed Ciapre colorscheme: the authored 16 slots regardless of mode,
/// with the default cells still tracking the active theme chrome.
pub(super) fn ciapre_palette(colors: &ThemeColor) -> List {
    let mut palette = default_list();
    for (slot, color) in super::themes::ciapre_ansi_slots().into_iter().enumerate() {
        palette[slot] = color;
    }
    apply_chrome_slots(&mut palette, colors);
    palette
}

/// Fixed Latte colorscheme: the authored 16 slots regardless of mode,
/// with the default cells still tracking the active theme chrome.
pub(super) fn latte_palette(colors: &ThemeColor) -> List {
    let mut palette = default_list();
    for (slot, color) in super::themes::latte_ansi_slots().into_iter().enumerate() {
        palette[slot] = color;
    }
    apply_chrome_slots(&mut palette, colors);
    palette
}

/// Default cells track the active theme in every palette: foreground,
/// background, and caret follow the chrome, never the ANSI table.
fn apply_chrome_slots(palette: &mut List, colors: &ThemeColor) {
    let rgba = |color: Hsla| {
        let color: Rgba = color.into();
        [color.r, color.g, color.b, color.a]
    };
    palette[NamedColor::Foreground] = rgba(colors.foreground);
    palette[NamedColor::Background] = rgba(colors.background);
    palette[NamedColor::Cursor] = rgba(colors.caret);
}

mod display;
use display::RowCache;

pub(super) struct TerminalTab {
    /// `None` for a read-only monitor that renders an external command's
    /// output in the grid without owning a shell (no second process).
    process: Option<TerminalProcess>,
    size: PtySize,
    palette: List,
    palette_revision: u64,
    display_cache: RefCell<RowCache>,
    pub(super) screen: TerminalScreen,
    program_status: TerminalProgramStatus,
    pub(super) exit_status: Option<String>,
    pub(super) error: Option<String>,
    pub(super) output_closed: bool,
}

impl TerminalTab {
    #[cfg(test)]
    pub(super) fn spawn(workspace: &Path, shell: &Path, size: PtySize, palette: List) -> Result<Self> {
        Self::with_process(TerminalProcess::spawn(workspace, shell, size)?, size, palette)
    }

    pub(super) fn spawn_login(workspace: &Path, shell: &Path, size: PtySize, palette: List) -> Result<Self> {
        Self::with_process(TerminalProcess::spawn_login(workspace, shell, size)?, size, palette)
    }

    fn with_process(process: TerminalProcess, size: PtySize, palette: List) -> Result<Self> {
        let mut screen = TerminalScreen::new(size.cols, size.rows, SCROLLBACK_LINES);
        screen.enable_program_status();
        Ok(Self {
            process: Some(process),
            size,
            palette,
            palette_revision: 0,
            display_cache: RefCell::new(RowCache::new()),
            screen,
            program_status: TerminalProgramStatus::default(),
            exit_status: None,
            error: None,
            output_closed: false,
        })
    }

    /// Read-only monitor: renders bytes from the agent's own command stream in
    /// the terminal grid. There is no shell process, so the command is never
    /// run a second time and the pane stays in sync with the transcript.
    pub(super) fn monitor(size: PtySize, palette: List) -> Self {
        Self {
            process: None,
            size,
            palette,
            palette_revision: 0,
            display_cache: RefCell::new(RowCache::new()),
            screen: TerminalScreen::new(size.cols, size.rows, SCROLLBACK_LINES),
            program_status: TerminalProgramStatus::default(),
            exit_status: None,
            error: None,
            output_closed: true,
        }
    }

    /// Feed one output chunk from the monitored command into the grid.
    pub(super) fn feed_output(&mut self, text: &str) -> TerminalDrain {
        let mut events = Vec::new();
        // Progress callbacks carry text with bare LF. Rio treats LF as a
        // vertical move, so supply CR as well for this text-only monitor.
        let normalized = text.replace('\n', "\r\n");
        for event in self.screen.process(normalized.as_bytes()) {
            if may_forward_to_view(&event) && events.len() < MAX_VIEW_EVENTS_PER_DRAIN {
                events.push(event);
            }
        }
        TerminalDrain { changed: true, events }
    }

    pub(super) fn set_palette(&mut self, palette: List) {
        self.palette = palette;
        self.palette_revision = self.palette_revision.wrapping_add(1);
    }

    /// Test-only: whether this tab owns a shell process (false for a monitor).
    #[cfg(test)]
    pub(super) fn has_process(&self) -> bool {
        self.process.is_some()
    }

    /// Visible cell of the cursor in the live session. Test-only: a
    /// palette probe records it before writing its marker cell.
    #[cfg(test)]
    pub(super) fn visible_cursor_cell(&self) -> Option<(usize, usize)> {
        self.screen.visible_cursor_cell()
    }

    /// Resolved foreground of one visible grid cell in the live session,
    /// against the session's current palette. Test-only probe.
    #[cfg(test)]
    pub(super) fn visible_cell_fg(&self, row: usize, column: usize) -> Option<Rgba> {
        self.screen.visible_cell_fg(row, column, &self.palette)
    }

    pub(super) fn in_alternate_screen(&self) -> bool {
        self.screen.in_alternate_screen()
    }

    pub(super) fn current_directory(&self) -> Option<std::path::PathBuf> {
        self.screen.current_directory().map(Path::to_path_buf)
    }

    /// Aggregate OSC 7501 program status for the tab header, if any record
    /// deserves the eye. Read at render time like the working directory.
    pub(super) fn program_status_summary(&self) -> Option<TerminalProgramStatusSummary> {
        self.program_status.summary()
    }

    pub(super) fn app_cursor(&self) -> bool {
        self.screen.mode().contains(Mode::APP_CURSOR)
    }

    pub(super) fn grid_size(&self) -> PtySize {
        self.size
    }

    pub(super) fn scroll_to(&mut self, target: Scroll) {
        let _events = self.screen.scroll_to(target);
    }

    pub(super) fn start_selection(&mut self, row: usize, column: usize, side: Side, ty: SelectionType) {
        self.screen.start_selection(row, column, side, ty);
    }

    pub(super) fn update_selection(&mut self, row: usize, column: usize, side: Side) {
        self.screen.update_selection(row, column, side);
    }

    pub(super) fn select_all(&mut self) {
        self.screen.select_all();
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        self.screen.selected_text()
    }

    /// Clear any selection, returning whether one existed.
    pub(super) fn clear_selection(&mut self) -> bool {
        let had_selection = self.screen.selection_range().is_some();
        self.screen.clear_selection();
        had_selection
    }

    pub(super) fn input(&self, bytes: Vec<u8>) -> Result<()> {
        let Some(process) = self.process.as_ref() else {
            return Ok(()); // read-only monitor accepts no input
        };
        process
            .input(bytes)
            .map_err(|error| anyhow::anyhow!("terminal input queue: {error}"))
    }

    pub(super) fn paste(&self, text: &str) -> Result<()> {
        self.input(self.screen.paste_bytes(text))
    }

    pub(super) fn resize(&mut self, mut size: PtySize) -> Result<()> {
        size.rows = size.rows.max(1);
        size.cols = size.cols.max(1);
        if let Some(process) = self.process.as_ref() {
            process
                .resize(size)
                .map_err(|error| anyhow::anyhow!("terminal resize queue: {error}"))?;
        }
        let _events = self.screen.resize(size.cols, size.rows);
        self.size = size;
        Ok(())
    }

    /// Process a bounded batch, including output that arrives after shell exit.
    /// Returns whether state changed, another batch may be waiting, and view events.
    pub(super) fn drain(&mut self) -> TerminalDrain {
        let Some(process) = self.process.as_ref() else {
            return TerminalDrain { changed: false, events: Vec::new() };
        };
        let mut view_events = Vec::new();
        for processed in 0..MAX_EVENTS_PER_DRAIN {
            match process.try_recv() {
                Ok(TerminalProcessEvent::Output(bytes)) => {
                    for event in self.screen.process(&bytes) {
                        if let RioEvent::ProgramStatus(status) = &event {
                            self.program_status.apply(status);
                            continue;
                        }
                        let reply = terminal_reply(&event, self.size, &self.screen, &self.palette);
                        if let Some(reply) = reply
                            && let Some(process) = self.process.as_ref()
                            && let Err(error) = process.input(reply.into_bytes())
                        {
                            self.error = Some(format!("Terminal reply: {error}"));
                        } else if may_forward_to_view(&event) {
                            if view_events.len() < MAX_VIEW_EVENTS_PER_DRAIN {
                                view_events.push(event);
                            }
                        }
                    }
                }
                Ok(TerminalProcessEvent::OutputClosed) => self.output_closed = true,
                Ok(TerminalProcessEvent::Exited(status)) => {
                    self.program_status.on_process_exit();
                    self.exit_status = Some(status);
                }
                Ok(TerminalProcessEvent::Error(error)) => self.error = Some(error),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => {
                    return TerminalDrain { changed: processed > 0, events: view_events };
                }
            }
        }
        TerminalDrain { changed: true, events: view_events }
    }
}

// Child output is untrusted. OSC clipboard operations must not bypass the
// user's explicit copy/paste actions or expose clipboard contents to a shell.
// OSC 7501 program status is consumed into the tab's record store on the
// interactive drain path; monitors drop it here (no record surface there).
fn may_forward_to_view(event: &RioEvent) -> bool {
    !matches!(
        event,
        RioEvent::PtyWrite(..)
            | RioEvent::TextAreaSizeRequest(..)
            | RioEvent::ColorRequest(..)
            | RioEvent::ClipboardStore(..)
            | RioEvent::ClipboardLoad(..)
            | RioEvent::ProgramStatus(..)
    )
}

fn terminal_reply(event: &RioEvent, size: PtySize, screen: &TerminalScreen, palette: &List) -> Option<String> {
    match event {
        RioEvent::PtyWrite(_, reply) => Some(reply.clone()),
        RioEvent::TextAreaSizeRequest(_, format) => Some(format(WindowSize {
            rows: size.rows,
            cols: size.cols,
            width: size.pixel_width,
            height: size.pixel_height,
        })),
        RioEvent::ColorRequest(_, index, format) if *index < COUNT => {
            let color = screen.color_overrides()[*index].unwrap_or(palette[*index]);
            Some(format(ColorRgb::from_color_arr(color)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
