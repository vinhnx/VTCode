//! Main column: top chrome, content, side pane, status bar, and zen floating
//! chrome.

use super::*;

impl DesktopView {
    pub(super) fn render_main_column(
        &mut self,
        content: impl IntoElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let zen_mode = self.pane_layout.zen_mode;
        let placement = self.side_pane_placement(window);
        // The strip clears the traffic lights, which fullscreen hides. A pane
        // that fills the slot still needs it there: the floating chrome would
        // otherwise cover the pane's own header.
        let zen_strip = !window.is_fullscreen() || placement == SidePanePlacement::Full;
        let top_chrome = if zen_mode {
            zen_strip.then(|| self.render_zen_drag_strip(cx))
        } else {
            Some(self.render_toolbar(window, cx))
        };
        let content = match placement {
            SidePanePlacement::Full => self.render_side_pane(window, cx),
            SidePanePlacement::Hidden | SidePanePlacement::Beside(_) => content.into_any_element(),
        };
        let docked = match placement {
            SidePanePlacement::Beside(width) => Some(self.render_docked_side_pane(width, window, cx)),
            SidePanePlacement::Hidden | SidePanePlacement::Full => None,
        };
        // A framed canvas draws its own top edge, and a route page floats on the
        // chrome, so only a square canvas needs a line under the title bar.
        let toolbar_line = !zen_mode && self.current_route() == Route::Workspace && !self.canvas_framed();
        let conversation = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .children(top_chrome)
            .when(toolbar_line, |main| main.child(pane_divider("toolbar-divider", false, &cx.theme().colors)))
            .child(div().flex_1().min_w_0().min_h_0().flex().child(content))
            .when(zen_mode, |main| main.child(self.render_zen_floating_chrome(cx)))
            .children(self.render_web_float(window, cx));
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().flex().child(conversation).children(docked))
            .when(self.preferences.show_status_bar && !zen_mode, |main| main.child(self.render_status_bar(cx)))
    }
}
