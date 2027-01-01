//! Center-pane slot: hosts the workspace, settings, or thread browser. The slot
//! is unpainted, because the root body is the window's one surface.

use super::*;

impl DesktopView {
    pub(super) fn render_pane_root(&self, center: AnyElement) -> AnyElement {
        div()
            .id("pane-root")
            .test_support()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .child(center)
            .into_any_element()
    }
}
