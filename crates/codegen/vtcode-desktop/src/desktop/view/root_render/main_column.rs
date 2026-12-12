//! Main column: top chrome, content row, terminal docks, status bar,
//! and zen floating chrome.

use super::*;

impl DesktopView {
    pub(super) fn render_main_column(
        &mut self,
        content: impl IntoElement,
        navigation_visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let top_chrome = if self.pane_layout.zen_mode {
            (!window.is_fullscreen()).then(|| self.render_zen_drag_strip(cx))
        } else {
            Some(self.render_toolbar(window, cx))
        };
        let terminal_position = self.preferences.terminal_position();
        let terminal_bottom =
            self.terminal_panel.terminal_visible && terminal_position == preferences::TerminalPosition::Bottom;
        let terminal_left =
            self.terminal_panel.terminal_visible && terminal_position == preferences::TerminalPosition::Left;
        let terminal_right =
            self.terminal_panel.terminal_visible && terminal_position == preferences::TerminalPosition::Right;
        let content_row = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .when(terminal_left, |row| {
                row.child(self.render_terminal_dock(preferences::TerminalPosition::Left, navigation_visible, cx))
            })
            .child(content)
            .when(terminal_right, |row| {
                row.child(self.render_terminal_dock(preferences::TerminalPosition::Right, navigation_visible, cx))
            });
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
            .when(terminal_bottom, |main| {
                main.child(self.render_terminal_dock(preferences::TerminalPosition::Bottom, navigation_visible, cx))
            })
            .when(self.preferences.show_status_bar && !self.pane_layout.zen_mode, |main| {
                main.child(self.render_status_bar(cx))
            })
            .when(self.pane_layout.zen_mode, |main| main.child(self.render_zen_floating_chrome(cx)))
    }
}
