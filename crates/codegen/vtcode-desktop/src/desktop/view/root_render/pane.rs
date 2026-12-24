//! The pane-root surface wrapping the route center.

use super::*;

impl DesktopView {
    pub(super) fn render_pane_root(
        &self,
        center: AnyElement,
        navigation_visible: bool,
        colors: gpui_kit::component::theme::ThemeColor,
        window: &Window,
    ) -> AnyElement {
        // Route panels are dismissible dialogs floating on the chrome, so they
        // keep a gutter. The conversation is the canvas and Zen is
        // distraction-free: both meet the chrome hairlines with no inset.
        let floats = self.current_route() != Route::Workspace && !self.pane_layout.zen_mode;
        div()
            .id("pane-root")
            .test_support()
            .when(floats, |pane| pane.p_3())
            // Fullscreen hides the native traffic lights and titlebar, so a top
            // gutter reads as a dead band there.
            .when(window.is_fullscreen(), |pane| pane.pt_0())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .when(!self.effective_translucent_sidebar() || !navigation_visible, |pane| {
                pane.bg(chrome_background(&colors))
            })
            .child(center)
            .into_any_element()
    }
}
