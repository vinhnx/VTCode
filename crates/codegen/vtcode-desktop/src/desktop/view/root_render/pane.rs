//! The pane-root surface wrapping the route center.

use super::*;

impl DesktopView {
    pub(super) fn render_pane_root(
        &self,
        center: AnyElement,
        navigation_visible: bool,
        colors: gpui_kit::component::theme::ThemeColor,
    ) -> AnyElement {
        // A route page draws this gap itself, so a press in it can dismiss.
        let framed = self.current_route() == Route::Workspace && self.canvas_framed();
        div()
            .id("pane-root")
            .test_support()
            .when(framed, |pane| pane.p(themes::layout::canvas::GAP))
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
