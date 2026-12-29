//! Pane layout state: sidebar visibility and hover peek, Zen mode and its
//! drag strip, pane widths, and splitter resizing.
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
    /// Where the pointer was when Zen closed. The rail then appears under it,
    /// which reports a hover the user never made; it must not open the peek.
    pub(super) zen_exit_pointer: Option<gpui_kit::Point<Pixels>>,
    /// Zen mode hides the sidebar.
    pub(super) zen_mode: bool,
    /// The sidebar was explicitly opened while Zen hid it. Zen keeps the
    /// conversation chrome hidden, but an explicit open request wins and
    /// the sidebar takes its lane until Zen is toggled again.
    pub(super) zen_sidebar_open: bool,
    /// Left button is down on the Zen drag strip (Zen owns window dragging).
    pub(super) zen_drag_armed: bool,
    /// Preferred sidebar width in logical pixels. A narrow window lays out
    /// less than this, see [`DesktopView::effective_sidebar_width`].
    pub(super) sidebar_width: f32,
    /// The width the pinned sidebar was last laid out at. A drag starts here,
    /// so the divider follows the pointer even when the window is narrower
    /// than the preference allows.
    pub(super) sidebar_docked_width: Option<f32>,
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
            if self.zen_mode {
                self.zen_sidebar_open = true;
            }
            self.navigation_peek = false;
            return true;
        }
        self.sidebar_open = !self.sidebar_open;
        true
    }

    /// Whether the transient sidebar is visible for the current viewport.
    /// Compact layouts keep the rail even when the saved preference is open.
    pub(super) fn peek_visible(&self, compact: bool) -> bool {
        self.navigation_peek && (!self.sidebar_open || compact)
    }

    /// Whether Zen still hides the sidebar. An explicit open in Zen
    /// overrides the hiding until Zen is toggled.
    pub(super) fn zen_hides_sidebar(&self) -> bool {
        self.zen_mode && !self.zen_sidebar_open
    }

    /// Open the sidebar from an explicit toggle. In Zen this reveals the
    /// sidebar without leaving Zen; in both modes the expanded panel is
    /// pinned open, not merely peeked, so the toggle always expands it.
    pub(super) fn open_sidebar(&mut self) {
        if self.zen_mode {
            self.zen_sidebar_open = true;
        }
        self.sidebar_open = true;
        self.navigation_peek = false;
    }

    /// Close the sidebar from an explicit toggle.
    pub(super) fn close_sidebar(&mut self) {
        self.zen_sidebar_open = false;
        self.sidebar_open = false;
        self.navigation_peek = false;
    }

    /// Pin an open peek without affecting an already pinned sidebar.
    pub(super) fn pin_peek(&mut self) -> bool {
        if !self.navigation_peek || self.sidebar_open {
            return false;
        }
        self.navigation_peek = false;
        self.sidebar_open = true;
        if self.zen_mode {
            self.zen_sidebar_open = true;
        }
        true
    }

    pub(super) fn new(cx: &mut Context<DesktopView>, zen_mode: bool) -> Self {
        Self {
            sidebar_open: false,
            navigation_peek: false,
            zen_exit_pointer: None,
            zen_mode,
            zen_sidebar_open: false,
            zen_drag_armed: false,
            sidebar_width: 270.0,
            sidebar_docked_width: None,
            resizing: None,
            layout_save_pending: false,
            sidebar_resize_focus: cx.focus_handle().tab_stop(true),
            home_focus: cx.focus_handle().tab_stop(true),
            navigation_focus: cx.focus_handle(),
        }
    }
}
