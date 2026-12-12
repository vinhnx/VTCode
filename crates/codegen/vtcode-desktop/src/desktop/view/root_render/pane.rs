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
        div()
            .id("pane-root")
            .test_support()
            .p_3()
            // Fullscreen hides the native traffic lights and titlebar, so the
            // chrome-side rhythm reads as a dead band; hug the panes to the
            // toolbar there while windowed mode keeps the breathing room.
            .when(window.is_fullscreen(), |pane| pane.pt_0())
            // Zen is distraction-free: the conversation spans the window edge
            // to edge beneath the title bar, with no chrome rhythm inset.
            .when(self.pane_layout.zen_mode, |pane| pane.p_0())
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
