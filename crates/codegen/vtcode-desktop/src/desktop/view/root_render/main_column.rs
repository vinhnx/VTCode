//! Main column: top chrome, content row, status bar, and zen floating chrome.

use super::*;

impl DesktopView {
    pub(super) fn render_main_column(
        &mut self,
        content: impl IntoElement,
        _navigation_visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let top_chrome = if self.pane_layout.zen_mode {
            (!window.is_fullscreen()).then(|| self.render_zen_drag_strip(cx))
        } else {
            Some(self.render_toolbar(window, cx))
        };
        let content_row = div().flex_1().min_w_0().min_h_0().flex().child(content);
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .children(top_chrome)
            .child(content_row)
            .when(self.preferences.show_status_bar && !self.pane_layout.zen_mode, |main| {
                main.child(self.render_status_bar(cx))
            })
            .when(self.pane_layout.zen_mode, |main| main.child(self.render_zen_floating_chrome(cx)))
    }
}
