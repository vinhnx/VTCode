//! Pane layout state: sidebar visibility and hover peek, Zen mode and its
//! transient inspector reveal and drag strip, pane widths, and splitter
//! resizing.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `pane_layout`; field
/// doc comments carry the invariants.
pub(crate) struct PaneLayoutState {
    /// Whether the navigation sidebar is pinned open.
    pub(super) sidebar_open: bool,
    /// Hovering the home rail while the sidebar is closed shows it
    /// temporarily; leaving the panel clears the peek.
    pub(super) navigation_peek: bool,
    /// Zen mode hides the sidebar and inspector dock.
    pub(super) zen_mode: bool,
    /// Keeps the inspector visible for this Zen session after an explicit
    /// reveal, without persisting a mode change.
    pub(super) zen_inspector_revealed: bool,
    /// Left button is down on the Zen drag strip (Zen owns window dragging).
    pub(super) zen_drag_armed: bool,
    /// Current sidebar and inspector widths in logical pixels.
    pub(super) sidebar_width: f32,
    pub(super) inspector_width: f32,
    /// Splitter drag in progress, if any.
    pub(super) resizing: Option<PaneResize>,
    /// Splitter arrow-key resizes defer the write to key release: key repeat
    /// fires many presses per physical press, so this avoids an fsync each one.
    pub(super) layout_save_pending: bool,
    /// Tab stop for keyboard resizing of the sidebar splitter.
    pub(super) sidebar_resize_focus: FocusHandle,
    /// Tab stop for the Home/Workspace button. Focusing it reveals the same
    /// transient peek as hovering; Enter/Space pins through its click handler.
    pub(super) home_focus: FocusHandle,
    /// Focus anchor for the whole navigation panel, so a keyboard peek stays
    /// open while focus moves from the rail into the revealed sidebar.
    pub(super) navigation_focus: FocusHandle,
}

impl PaneLayoutState {
    /// Pin a hover peek, pin a closed sidebar, or unpin a pinned one. Every
    /// entry point (Home button, sidebar body click, keyboard, shortcut)
    /// goes through this one transition so peek and pinned state never
    /// disagree. Returns whether visibility changed.
    pub(super) fn toggle_pinned(&mut self) -> bool {
        if self.navigation_peek {
            self.sidebar_open = true;
            self.navigation_peek = false;
            return true;
        }
        self.sidebar_open = !self.sidebar_open;
        true
    }

    /// Pin an open peek without affecting an already pinned sidebar.
    pub(super) fn pin_peek(&mut self) -> bool {
        if !self.navigation_peek || self.sidebar_open {
            return false;
        }
        self.navigation_peek = false;
        self.sidebar_open = true;
        true
    }

    pub(super) fn new(cx: &mut Context<DesktopView>, zen_mode: bool) -> Self {
        Self {
            sidebar_open: false,
            navigation_peek: false,
            zen_mode,
            zen_inspector_revealed: false,
            zen_drag_armed: false,
            sidebar_width: 270.0,
            inspector_width: preferences::DEFAULT_INSPECTOR_WIDTH,
            resizing: None,
            layout_save_pending: false,
            sidebar_resize_focus: cx.focus_handle().tab_stop(true),
            home_focus: cx.focus_handle().tab_stop(true),
            navigation_focus: cx.focus_handle(),
        }
    }
}
