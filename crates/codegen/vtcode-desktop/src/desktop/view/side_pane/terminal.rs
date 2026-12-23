//! Terminal tab: the user's login shell beside the conversation.
//!
//! The shell belongs to the user. Nothing it prints reaches the agent unless the
//! user adds a selection to a message, and the agent has no way to start it or
//! type into it. While the grid has focus every
//! key goes to the shell except Cmd chords, which stay with the app.

use super::super::terminal_pane_state::{PaintedGrid, PaletteKey};
use super::*;
use crate::desktop::terminal_tab::{TerminalDrain, TerminalTab, palette_for_theme};
use futures::StreamExt as _;
use gpui_kit::component::menu::ContextMenuExt as _;
use portable_pty::PtySize;
use rio_vt::crosswords::grid::Scroll;

mod geometry;
mod handoff;
mod input;
mod mouse;

use geometry::*;
pub(in crate::desktop::view) use handoff::PendingCommand;
use handoff::terminal_menu;
use input::*;

/// One drain per display frame keeps typing and flooding output smooth.
const DRAIN_INTERVAL: Duration = Duration::from_millis(16);
/// Until the first paint measures the pane (xterm's default).
const FALLBACK_SIZE: PtySize = PtySize {
    rows: 24,
    cols: 80,
    pixel_width: 0,
    pixel_height: 0,
};

impl DesktopView {
    /// Show the terminal ready for typing, or go back to the conversation.
    pub(in crate::desktop::view) fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side_pane_shows(SidePaneTab::Terminal) {
            self.toggle_side_pane(window, cx);
        } else {
            self.open_side_pane_tab(SidePaneTab::Terminal, window, cx);
        }
    }

    /// Start the shell unless one is there, even one that has ended: its last
    /// output may be what the user came back for.
    pub(super) fn ensure_terminal(&mut self, cx: &mut Context<Self>) {
        if self.terminal_pane.tab.is_none() {
            self.start_terminal(cx);
        }
    }

    fn start_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminal_pane.close();
        let Some(directory) = self.workspace.clone().or_else(dirs::home_dir) else {
            return;
        };
        let (wake, mut woken) = futures::channel::mpsc::channel(0);
        let (palette, size) = (self.terminal_palette(cx), self.painted_terminal_size().unwrap_or(FALLBACK_SIZE));
        // Tests stay clear of the developer's own shell and profile.
        #[cfg(test)]
        let started = TerminalTab::spawn(&directory, Path::new("/bin/sh"), size, palette, wake);
        #[cfg(not(test))]
        let started = TerminalTab::spawn_login(
            &directory,
            &crate::desktop::terminal_shell::login_shell(self.config_page.cli_config_settings.as_deref()),
            size,
            palette,
            wake,
        );
        match started {
            Ok(tab) => self.terminal_pane.tab = Some(tab),
            Err(error) => self.terminal_pane.start_error = Some(format!("{error:#}")),
        }
        self.terminal_pane.pump = Some(cx.spawn(async move |view, cx| {
            // Ends when the PTY threads are gone. Runs while hidden too: a
            // full queue would stall the user's build.
            while woken.next().await.is_some() {
                loop {
                    let Ok(more) = view.update(cx, |view, cx| view.drain_terminal(cx)) else {
                        return;
                    };
                    cx.background_executor().timer(DRAIN_INTERVAL).await;
                    if !more {
                        break;
                    }
                }
            }
        }));
        cx.notify();
    }

    /// Take one bounded batch. Returns whether more may be waiting.
    pub(in crate::desktop::view) fn drain_terminal(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.terminal_pane.tab.as_mut() else {
            return false;
        };
        let TerminalDrain { changed, more } = tab.drain();
        // Also without output: the end of a program wakes the pump too.
        self.settle_pending_command(cx);
        self.retire_busy_notice(cx);
        if changed && self.side_pane_shows(SidePaneTab::Terminal) {
            cx.notify();
        }
        more
    }

    fn terminal_palette_key(&self, cx: &App) -> PaletteKey {
        let colors = cx.theme().colors;
        PaletteKey {
            foreground: colors.foreground,
            background: colors.background,
            caret: colors.caret,
            dark: self.theme_mode == ThemeMode::Dark,
        }
    }

    fn terminal_palette(&mut self, cx: &App) -> rio_vt::config::colors::term::List {
        let key = self.terminal_palette_key(cx);
        self.terminal_pane.palette_key = Some(key);
        palette_for_theme(&cx.theme().colors, key.dark)
    }

    fn painted_terminal_size(&self) -> Option<PtySize> {
        let grid = self.terminal_pane.grid.get()?;
        Some(PtySize {
            rows: terminal_rows_for_height(grid.bounds.size.height.as_f32(), grid.row_height)?,
            cols: terminal_cols_for_width(grid.bounds.size.width.as_f32(), grid.char_width)?,
            pixel_width: 0,
            pixel_height: 0,
        })
    }

    /// Match the PTY to the grid that was just painted.
    fn sync_terminal_size(&mut self, cx: &mut Context<Self>) {
        // The last screen of an ended shell stays as the shell left it.
        if !self.terminal_pane.running() {
            return;
        }
        let (Some(size), Some(tab)) = (self.painted_terminal_size(), self.terminal_pane.tab.as_mut()) else {
            return;
        };
        if size != tab.grid_size() && tab.resize(size).is_ok() {
            cx.notify();
        }
    }

    pub(in crate::desktop::view) fn handle_terminal_key(
        &mut self,
        keystroke: &gpui_kit::Keystroke,
        cx: &mut Context<Self>,
    ) {
        if is_copy(keystroke) {
            if self.copy_terminal_selection(cx) {
                cx.stop_propagation();
            }
            return;
        }
        if is_paste(keystroke) {
            if self.paste_into_terminal(cx) {
                cx.stop_propagation();
            }
            return;
        }
        let running = self.terminal_pane.running();
        let Some(tab) = self.terminal_pane.tab.as_mut() else {
            return;
        };
        if is_select_all(keystroke) {
            tab.select_all();
        } else if let Some(target) = scroll_target(keystroke) {
            tab.scroll_to(target);
        } else if !running {
            // Nobody is listening, so Escape and Tab work as they do elsewhere.
            return;
        } else if let Some(bytes) = key_bytes(keystroke, tab.app_cursor()) {
            let _cleared = tab.clear_selection();
            tab.scroll_to(Scroll::Bottom);
            let _sent = tab.input(bytes);
            self.terminal_pane.user_typed();
        } else if keystroke.modifiers.platform {
            return;
        }
        cx.notify();
        cx.stop_propagation();
    }

    pub(super) fn render_terminal_pane(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.terminal_pane.palette_key != Some(self.terminal_palette_key(cx)) {
            let palette = self.terminal_palette(cx);
            if let Some(tab) = self.terminal_pane.tab.as_mut() {
                tab.set_palette(palette);
            }
        }
        let focused = self.terminal_pane.focus.is_focused(window) && self.terminal_pane.running();
        if let Some(tab) = self.terminal_pane.tab.as_mut() {
            tab.screen.set_cursor_shown(focused);
            tab.screen
                .set_selection_fill(themes::terminal_selection_fill(&cx.theme().colors).into());
        }
        let colors = cx.theme().colors;
        let ended = !self.terminal_pane.running();
        let notice = self.terminal_pane.notice.clone();
        div()
            .id("side-pane-terminal")
            .test_support()
            .track_focus(&self.side_pane.content_focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .when(self.terminal_pane.tab.is_some(), |pane| pane.child(self.render_terminal_grid(cx)))
            .when_some(notice, |pane, notice| {
                pane.child(
                    div()
                        .id("terminal-notice")
                        .test_support()
                        .role(gpui_kit::Role::Alert)
                        .aria_label(notice.clone())
                        .p_3()
                        .text_sm()
                        .text_color(themes::muted_text(&colors))
                        .child(notice),
                )
            })
            .when(ended, |pane| {
                let failure = self
                    .terminal_pane
                    .start_error
                    .clone()
                    .or_else(|| self.terminal_pane.tab.as_ref().and_then(|tab| tab.error.clone()));
                let note = if self.terminal_pane.tab.is_some() {
                    rust_i18n::t!("app.side_pane.terminal_ended")
                } else {
                    rust_i18n::t!("app.side_pane.terminal_idle")
                }
                .to_string();
                pane.child(
                    div()
                        .id("terminal-ended")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(note.clone())
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .when_some(failure, |bar, error| bar.child(accessible_error("terminal-error", error, &colors)))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(div().text_sm().text_color(themes::muted_text(&colors)).child(note))
                                .child(
                                    desktop_secondary_button("terminal-start")
                                        .label(rust_i18n::t!("app.side_pane.terminal_start").to_string())
                                        .small()
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.start_terminal(cx);
                                            view.focus_side_pane(window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_terminal_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (font, font_size) = (theme.mono_font_family.clone(), theme.mono_font_size);
        let row_height = terminal_row_height(cx.text_system(), &font, font_size);
        let char_width = terminal_column_width(cx.text_system(), &font, font_size);
        let painted = self.terminal_pane.grid.clone();
        let view = cx.entity().downgrade();
        let menu_view = view.clone();
        // Fills the rows area, so its bounds are the space available and not
        // the rows already drawn.
        let probe = gpui_kit::canvas(
            move |bounds, window, cx| {
                let grid = PaintedGrid { bounds, row_height, char_width };
                if painted.replace(Some(grid)) != Some(grid) {
                    window.defer(cx, move |_, cx| {
                        let _synced = view.update(cx, |view, cx| view.sync_terminal_size(cx));
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let rows: Vec<AnyElement> = self
            .terminal_pane
            .tab
            .iter()
            .flat_map(|tab| {
                tab.display_rows()
                    .iter()
                    .enumerate()
                    .map(|(index, runs)| {
                        div()
                            .id(("terminal-row", index))
                            .test_support()
                            .relative()
                            .w_full()
                            .flex_shrink_0()
                            .h(px(row_height))
                            .children(
                                runs.iter()
                                    .scan(0, |column, run| {
                                        let (left, width) = terminal_run_span(*column, run.columns, char_width);
                                        *column += run.columns;
                                        Some((run, left, width))
                                    })
                                    .map(|(run, left, width)| {
                                        div()
                                            .absolute()
                                            .left(px(left))
                                            .w(px(width))
                                            .h_full()
                                            .whitespace_nowrap()
                                            .when(run.bold, |cell| cell.font_weight(gpui_kit::FontWeight::SEMIBOLD))
                                            .when(run.italic, |cell| cell.italic())
                                            .when(run.underline, |cell| cell.underline())
                                            .when(run.strikeout, |cell| cell.line_through())
                                            .text_color(gpui_kit::Hsla::from(run.fg))
                                            .when(!run.default_bg, |cell| cell.bg(gpui_kit::Hsla::from(run.bg)))
                                            .child(run.text.clone())
                                    }),
                            )
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        div()
            .id("terminal-grid")
            .test_support()
            .track_focus(&self.terminal_pane.focus)
            .role(gpui_kit::Role::Terminal)
            .aria_label(rust_i18n::t!("app.side_pane.tab_terminal").to_string())
            .aria_description(rust_i18n::t!("app.side_pane.terminal_hint").to_string())
            .flex_1()
            .min_h_0()
            .w_full()
            .p_2()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_terminal_mouse_down))
            .on_mouse_move(cx.listener(Self::handle_terminal_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_terminal_mouse_up))
            .on_scroll(cx.listener(Self::handle_terminal_scroll))
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .font_family(font)
                    .text_size(font_size)
                    .line_height(px(row_height))
                    .child(probe)
                    .children(rows),
            )
            .context_menu(move |menu, _, cx| terminal_menu(menu, &menu_view, cx))
            .into_any_element()
    }
}
