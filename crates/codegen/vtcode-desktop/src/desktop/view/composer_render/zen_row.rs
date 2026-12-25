//! Zen-mode no-workspace context row (workspace picker and CLI connect)
//! shown only when no workspace is selected.

use super::*;

impl DesktopView {
    pub(super) fn composer_zen_context_row(
        &self,
        colors: gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !(self.pane_layout.zen_mode
            && self.workspace.is_none()
            && !self.workspace_selection.workspace_selection_pending)
        {
            return None;
        }
        Some(
            div()
                .w_full()
                .child(
                    div()
                        .id("composer-context")
                        .test_support()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .bg(colors.group_box)
                        .border_1()
                        .border_color(themes::soft_edge_color(&colors))
                        .rounded(cx.theme().radius_lg)
                        .shadow(themes::elevated_card_shadows())
                        .fade_in("composer-context-fade", cx.theme())
                        .child(self.render_workspace_picker(cx))
                        .child(
                            desktop_ghost_button("composer-connect-cli")
                                .icon(IconName::Terminal)
                                .label(rust_i18n::t!(i18n::COMPOSER_CONTEXT_CLI).to_string())
                                .tooltip(rust_i18n::t!(i18n::COMPOSER_CONNECT_CLI_TOOLTIP).to_string())
                                .small()
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.settings_page.settings_tab = settings::SettingsTab::Connections;
                                    view.open_settings(window, cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}
