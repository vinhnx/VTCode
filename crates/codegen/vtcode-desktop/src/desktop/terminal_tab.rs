//! Retained state for one user-controlled terminal tab.

use std::cell::RefCell;
use std::path::Path;
use std::sync::mpsc::TryRecvError;
use std::time::Instant;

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

use super::terminal_process::{TerminalProcess, TerminalProcessEvent, TerminalWake};
use super::terminal_screen::TerminalScreen;

const MAX_EVENTS_PER_DRAIN: usize = 64;
const SCROLLBACK_LINES: usize = 10_000;

pub(super) struct TerminalDrain {
    pub(super) changed: bool,
    /// The batch hit its limit, so events may be waiting with no new wake.
    pub(super) more: bool,
}

/// Rio's compiled-in default table, parsed once: `Colors::default()` runs
/// `ColorBuilder::from_hex` per slot, and each parse compiles two regexes
/// with no cache. Rio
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
    process: TerminalProcess,
    size: PtySize,
    palette: List,
    palette_revision: u64,
    display_cache: RefCell<RowCache>,
    pub(super) screen: TerminalScreen,
    pub(super) started: Instant,
    pub(super) exit_status: Option<String>,
    pub(super) error: Option<String>,
    pub(super) output_closed: bool,
}

impl TerminalTab {
    #[cfg(test)]
    pub(super) fn spawn(
        workspace: &Path,
        shell: &Path,
        size: PtySize,
        palette: List,
        wake: TerminalWake,
    ) -> Result<Self> {
        Ok(Self::with_process(TerminalProcess::spawn(workspace, shell, size, wake)?, size, palette))
    }

    #[cfg(not(test))]
    pub(super) fn spawn_login(
        workspace: &Path,
        shell: &Path,
        size: PtySize,
        palette: List,
        wake: TerminalWake,
    ) -> Result<Self> {
        Ok(Self::with_process(TerminalProcess::spawn_login(workspace, shell, size, wake)?, size, palette))
    }

    fn with_process(process: TerminalProcess, size: PtySize, palette: List) -> Self {
        Self {
            process,
            size,
            palette,
            palette_revision: 0,
            display_cache: RefCell::new(RowCache::new()),
            screen: TerminalScreen::new(size.cols, size.rows, SCROLLBACK_LINES),
            started: Instant::now(),
            exit_status: None,
            error: None,
            output_closed: false,
        }
    }

    pub(super) fn set_palette(&mut self, palette: List) {
        self.palette = palette;
        self.palette_revision = self.palette_revision.wrapping_add(1);
    }

    pub(super) fn in_alternate_screen(&self) -> bool {
        self.screen.in_alternate_screen()
    }

    /// Whether keys go to a program other than the shell's prompt.
    pub(super) fn is_busy(&self) -> bool {
        self.process.has_foreground_job() || self.in_alternate_screen()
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

    pub(super) fn extend_selection(&mut self, row: usize, column: usize) -> bool {
        self.screen.extend_selection(row, column)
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
        self.process
            .input(bytes)
            .map_err(|error| anyhow::anyhow!("terminal input queue: {error}"))
    }

    pub(super) fn paste(&self, text: &str) -> Result<()> {
        self.input(self.screen.paste_bytes(text))
    }

    pub(super) fn resize(&mut self, mut size: PtySize) -> Result<()> {
        size.rows = size.rows.max(1);
        size.cols = size.cols.max(1);
        self.process
            .resize(size)
            .map_err(|error| anyhow::anyhow!("terminal resize queue: {error}"))?;
        let _events = self.screen.resize(size.cols, size.rows);
        self.size = size;
        Ok(())
    }

    /// Process a bounded batch, including output that arrives after shell exit.
    pub(super) fn drain(&mut self) -> TerminalDrain {
        for processed in 0..MAX_EVENTS_PER_DRAIN {
            match self.process.try_recv() {
                Ok(TerminalProcessEvent::Output(bytes)) => {
                    for event in self.screen.process(&bytes) {
                        // Child output is untrusted. Only queries that need an
                        // answer get one; clipboard access (OSC 52), titles,
                        // bells, and graphics are dropped.
                        if let Some(reply) = terminal_reply(&event, self.size, &self.screen, &self.palette)
                            && let Err(error) = self.process.input(reply.into_bytes())
                        {
                            self.error = Some(format!("Terminal reply: {error}"));
                        }
                    }
                }
                Ok(TerminalProcessEvent::OutputClosed) => self.output_closed = true,
                Ok(TerminalProcessEvent::Exited(status)) => self.exit_status = Some(status),
                Ok(TerminalProcessEvent::Error(error)) => self.error = Some(error),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => {
                    return TerminalDrain { changed: processed > 0, more: false };
                }
            }
        }
        TerminalDrain { changed: true, more: true }
    }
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
