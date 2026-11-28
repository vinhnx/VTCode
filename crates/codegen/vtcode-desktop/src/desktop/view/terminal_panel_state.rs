//! Terminal bottom-panel state: live shell and monitor grids, pump
//! scheduling, panel geometry, typography, and mouse-selection state.
//! Extracted from `DesktopView` as the first sub-entity cluster.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{Context, FocusHandle, Pixels, ScrollHandle, Task, px};

use crate::desktop::preferences;
use crate::desktop::view::DesktopView;

/// Retained per-view terminal panel state. Owned by `DesktopView` as
/// `terminal_panel`; field doc comments carry the invariants.
pub(crate) struct TerminalPanelState {
    pub(super) terminal: Option<crate::desktop::terminal_tab::TerminalTab>,
    pub(super) terminal_visible: bool,
    /// Separate read-only grid for monitoring a running command. Kept apart
    /// from `terminal` so opening it never drops the user's live shell.
    pub(super) terminal_monitor: Option<crate::desktop::terminal_tab::TerminalTab>,
    /// Transcript row whose command output the bottom pane is mirroring.
    pub(super) terminal_monitor_row: Option<String>,
    pub(super) terminal_focus: FocusHandle,
    pub(super) terminal_pump_generation: u64,
    /// Quiet pump ticks; frame-rate while bytes flow, backed off when idle.
    pub(super) terminal_pump_idle_ticks: u8,
    /// Waker for the pump's current sleep; input interrupts the idle timer.
    pub(super) terminal_pump_wake: Option<futures::channel::oneshot::Sender<()>>,
    /// Retained drain-pump loop. Dropping a GPUI `Task` cancels it, so a
    /// fire-and-forget spawn would never tick (blank frozen panel).
    pub(super) terminal_pump_task: Option<Task<()>>,
    pub(super) terminal_panel_height: f32,
    pub(super) terminal_panel_width: f32,
    pub(super) terminal_resize_focus: FocusHandle,
    pub(super) terminal_scroll: ScrollHandle,
    /// Sub-line wheel remainder, in lines. Trackpads emit fractions of a
    /// row per event; dropping them would make slow scrolling dead.
    pub(super) terminal_wheel_remainder: f32,
    /// Grid content bounds, stashed each paint by the zero-height probe
    /// element (GPUI exposes no element-bounds lookup for mouse mapping
    /// and column sync).
    pub(super) terminal_grid_bounds: Rc<Cell<Option<gpui_kit::Bounds<Pixels>>>>,
    /// Last synced grid bounds + mono size; skips font work and PTY resizes.
    pub(super) terminal_grid_sync_key: Option<(gpui_kit::Bounds<Pixels>, Pixels)>,
    /// Effective embedded-terminal typography. Resolving it here keeps the
    /// terminal independent from the Code font used by transcript and diffs.
    pub(super) terminal_font_family: gpui_kit::SharedString,
    pub(super) terminal_font_size: Pixels,
    /// Active mouse-drag selection, if the left button went down on a cell.
    pub(super) terminal_select_drag: Option<super::terminal_panel::TerminalSelectDrag>,
    /// Selection anchor cell for shift-click extend. Rio keeps its own
    /// anchor privately, so the view retains the origin of the current
    /// selection (drag, click, word, line, or select-all start).
    pub(super) terminal_select_anchor: Option<(usize, usize)>,
}

impl TerminalPanelState {
    /// `mono_font_family` comes from the caller (theme resolution lives in
    /// the bootstrap path that has the theme trait in scope).
    pub(crate) fn new(cx: &mut Context<DesktopView>, mono_font_family: gpui_kit::SharedString) -> Self {
        Self {
            terminal: None,
            terminal_visible: false,
            terminal_monitor: None,
            terminal_monitor_row: None,
            terminal_focus: cx.focus_handle().tab_stop(true),
            terminal_pump_generation: 0,
            terminal_pump_idle_ticks: 0,
            terminal_pump_wake: None,
            terminal_pump_task: None,
            terminal_panel_height: 240.0,
            terminal_panel_width: 360.0,
            terminal_resize_focus: cx.focus_handle().tab_stop(true),
            terminal_scroll: ScrollHandle::default(),
            terminal_wheel_remainder: 0.0,
            terminal_grid_bounds: Rc::new(Cell::new(None)),
            terminal_grid_sync_key: None,
            terminal_font_family: mono_font_family,
            terminal_font_size: px(f32::from(preferences::DEFAULT_TERMINAL_FONT_SIZE)),
            terminal_select_drag: None,
            terminal_select_anchor: None,
        }
    }
}
