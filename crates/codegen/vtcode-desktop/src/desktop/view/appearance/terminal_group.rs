//! Terminal settings card: ANSI palette, dock position, and typography.
//! Split from `appearance.rs` to keep that file inside its length budget.

use super::*;

impl DesktopView {
    pub(super) fn render_terminal_group_content(
        props: &AppearanceSettingsProps,
        view: Entity<Self>,
        cx: &mut App,
    ) -> impl IntoElement {
        // Own the theme: later chain links borrow `cx` mutably again.
        let theme = cx.theme().clone();
        let colors = &theme.colors;
        let title = rust_i18n::t!("app.settings.appearance.terminal_group").to_string();
        let selected_scheme = props.terminal_ansi_theme;
        let scheme_mode = props.theme_mode;
        accessible_group_box(
            "appearance-terminal-group",
            title.clone(),
            settings_group_box(title, colors)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(row_description(
                            rust_i18n::t!("app.settings.appearance.terminal_colors_description").to_string(),
                            colors,
                        ))
                        .child(div().flex().flex_row().flex_wrap().gap_2().children(
                            preferences::TerminalAnsiTheme::ALL.map(|scheme| {
                                Self::render_terminal_scheme_content(
                                    scheme,
                                    scheme == selected_scheme,
                                    scheme_mode,
                                    view.clone(),
                                    cx,
                                )
                            }),
                        )),
                )
                .child(settings_row(
                    rust_i18n::t!("app.settings.appearance.terminal_position").to_string(),
                    rust_i18n::t!("app.settings.appearance.terminal_position_description").to_string(),
                    Select::new(&props.terminal_position_select)
                        .id("terminal-position-select")
                        .accessibility_label(rust_i18n::t!("app.settings.appearance.terminal_position").to_string())
                        .menu_max_h(px(320.))
                        .w(px(240.)),
                    colors,
                ))
                .child(Self::render_terminal_font_content(props, view, cx)),
        )
    }
}
