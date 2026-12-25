//! The canvas frame: how the work area sits on the window chrome.
//!
//! The title bar and the navigation are one sheet of chrome. The conversation,
//! the side pane, and the route pages are panels on it, each with the same gap,
//! hairline, and corner on all four sides. No line runs through the title bar
//! or the macOS window buttons.

use super::*;

/// Round `surface` and draw its hairline. The surface must be `relative` and
/// sit on the chrome fill. The hairline is an overlay, so only the 1px at the
/// top takes part in layout and the content keeps its full width.
pub(in crate::desktop::view) fn canvas_frame<E: Styled + ParentElement>(surface: E, cx: &App) -> E {
    let radius = cx.theme().radius_lg;
    surface.rounded(radius).pt(px(1.)).child(
        div()
            .id("canvas-edge")
            .test_support()
            .absolute()
            .inset_0()
            .border_1()
            .border_color(themes::soft_edge_color(&cx.theme().colors))
            .rounded(radius),
    )
}

impl DesktopView {
    /// Whether the work area is framed. Without navigation (hidden or Zen) the
    /// canvas spans the window and has no edge.
    pub(in crate::desktop::view) fn canvas_framed(&self) -> bool {
        self.preferences.navigation_visible() && !self.pane_layout.zen_mode
    }

    /// Pixel width of one gap around a framed panel, or 0 without a frame.
    pub(in crate::desktop::view) fn canvas_gap(&self, window: &Window) -> f32 {
        if self.canvas_framed() {
            themes::layout::canvas::GAP.0 * window.rem_size().as_f32()
        } else {
            0.
        }
    }

    /// Main-column width the conversation and a docked pane can share, without
    /// the gaps on both sides of the conversation.
    pub(in crate::desktop::view) fn dockable_width(&self, window: &Window) -> f32 {
        self.main_column_width(window) - 2. * self.canvas_gap(window)
    }
}
