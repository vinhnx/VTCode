//! Retained state for the Terminal tab: one shell per workspace, kept alive
//! while the tab is out of sight and killed when it closes.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{Bounds, Context, FocusHandle, Hsla, Pixels, Subscription, Task};

use super::DesktopView;
use super::side_pane::PendingCommand;
use crate::desktop::terminal_tab::TerminalTab;

/// Painted cell metrics and where the grid sits in the window.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PaintedGrid {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) row_height: f32,
    pub(super) char_width: f32,
}

/// Theme colors the current palette was built from.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PaletteKey {
    pub(super) foreground: Hsla,
    pub(super) background: Hsla,
    pub(super) caret: Hsla,
    pub(super) hues: [Hsla; 6],
}

pub(super) struct TerminalPaneState {
    pub(super) tab: Option<TerminalTab>,
    /// Why the last shell could not start.
    pub(super) start_error: Option<String>,
    /// A command from the conversation or Settings, waiting for the prompt.
    pub(super) pending: Option<PendingCommand>,
    /// Why the last request did nothing. The user's next input clears it.
    pub(super) notice: Option<String>,
    pub(super) focus: FocusHandle,
    /// Drains the PTY for as long as the shell lives.
    pub(super) pump: Option<Task<()>>,
    /// Written while painting; pointer mapping and PTY size read it.
    pub(super) grid: Rc<Cell<Option<PaintedGrid>>>,
    pub(super) palette_key: Option<PaletteKey>,
    /// Trackpads send fractions of a row; dropping them would deaden slow
    /// scrolling.
    pub(super) wheel_remainder: f32,
    /// Cell under the pointer while a drag selects. The grid keeps where the
    /// selection began, so it moves with the text when output scrolls.
    pub(super) drag: Option<(usize, usize)>,
    pub(super) _key_interceptor: Subscription,
}

impl TerminalPaneState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        let view = cx.entity().downgrade();
        Self {
            tab: None,
            start_error: None,
            pending: None,
            notice: None,
            focus: cx.focus_handle().tab_stop(true),
            pump: None,
            grid: Rc::default(),
            palette_key: None,
            wheel_remainder: 0.0,
            drag: None,
            // Ahead of key bindings, so Ctrl chords and Escape reach the shell
            // whatever the app or the user has bound them to.
            _key_interceptor: cx.intercept_keystrokes(move |event, window, cx| {
                let _handled = view.update(cx, |view, cx| {
                    if view.terminal_pane.focus.is_focused(window) {
                        view.handle_terminal_key(&event.keystroke, cx);
                    }
                });
            }),
        }
    }

    /// Kill the shell with its foreground job and forget its screen.
    pub(super) fn close(&mut self) {
        self.tab = None;
        self.pump = None;
        self.start_error = None;
        self.pending = None;
        self.notice = None;
        self.drag = None;
        self.wheel_remainder = 0.0;
    }

    /// The user sent input, so a waiting command no longer fits the line.
    pub(super) fn user_typed(&mut self) {
        self.pending = None;
        self.notice = None;
    }

    pub(super) fn running(&self) -> bool {
        self.tab.as_ref().is_some_and(|tab| tab.exit_status.is_none())
    }
}
