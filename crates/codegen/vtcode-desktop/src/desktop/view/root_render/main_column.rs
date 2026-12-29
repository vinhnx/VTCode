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
        let conversation = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .children(top_chrome)
            .child(div().flex_1().min_w_0().min_h_0().flex().child(content))
            .when(zen_mode, |main| main.child(self.render_zen_floating_chrome(window, cx)))
            .children(self.render_web_float(window, cx));
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().flex().child(conversation).children(docked))
            .when(self.preferences.show_status_bar && !zen_mode, |main| main.child(self.render_status_bar(cx)))
            .child(self.render_content_frame(window, cx))
    }

    /// The hairline around the content below the title bar. It turns one
    /// rounded corner into the navigation edge, so no line ever reaches the
    /// window buttons. The far side needs none: the window edge closes it.
    /// Zen has no title bar to separate, so it keeps the navigation edge only.
    fn render_content_frame(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let zen_mode = self.pane_layout.zen_mode;
        let top = match (zen_mode, window.is_fullscreen()) {
            (false, _) => TOOLBAR_HEIGHT,
            (true, false) => ZEN_DRAG_STRIP_HEIGHT,
            (true, true) => 0.,
        };
        let navigation_on_right = self.preferences.navigation_on_right();
        let frame = div()
            .id("content-frame")
            .test_support()
            .absolute()
            .top(px(top))
            .bottom_0()
            .left_0()
            .right_0()
            .border_color(themes::hairline(colors.background, colors.foreground))
            .when(!zen_mode, |frame| frame.border_t_1())
            // The navigation reserves a 1px lane beside this column for the line.
            .when(self.navigation_lane_visible(), |frame| {
                if navigation_on_right {
                    frame.right(px(-1.)).border_r_1()
                } else {
                    frame.left(px(-1.)).border_l_1()
                }
            });
        self.round_content_corner(frame, cx)
    }

    /// Round the corner where the title bar meets the navigation. Every fill
    /// that reaches it needs this, because GPUI clips children to a rectangle
    /// and translucent chrome would show a square corner behind the line.
    pub(in crate::desktop::view) fn round_content_corner<E: Styled>(&self, surface: E, cx: &App) -> E {
        let radius = cx.theme().radius_lg;
        if self.pane_layout.zen_mode || !self.navigation_lane_visible() {
            surface
        } else if self.preferences.navigation_on_right() {
            surface.rounded_tr(radius)
        } else {
            surface.rounded_tl(radius)
        }
    }
}
