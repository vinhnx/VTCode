//! Terminal-only typography and macOS text-smoothing rows, split from the
//! appearance tab to keep that file inside its length budget.

use super::*;

impl DesktopView {
    pub(super) fn set_font_smoothing(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.preferences.set_font_smoothing(enabled);
        self.save_preferences();
        cx.notify();
    }

    /// Terminal font family, size, and the app-wide smoothing switch.
    pub(super) fn render_terminal_font_content(
        props: &AppearanceSettingsProps,
        view: Entity<Self>,
        cx: &mut App,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(Self::render_font_family_content(
                FontTarget::Terminal,
                props.terminal_font_family.clone(),
                view.clone(),
                cx,
            ))
            .child(Self::render_terminal_font_size_content(props.terminal_font_size, view.clone(), cx))
            .child(settings_row(
                rust_i18n::t!("app.appearance.smooth_font").to_string(),
                rust_i18n::t!("app.appearance.smooth_font_desc").to_string(),
                gpui_kit::component::switch::Switch::new("smooth-font")
                    .accessibility_label(rust_i18n::t!("app.appearance.smooth_font").to_string())
                    .checked(props.font_smoothing)
                    .on_click(switch_action(&view, DesktopView::set_font_smoothing)),
                &cx.theme().colors,
            ))
            .into_any_element()
    }

    fn render_terminal_font_size_content(size: u8, view: Entity<Self>, cx: &mut App) -> impl IntoElement {
        let label = rust_i18n::t!("app.appearance.terminal_font_size").to_string();
        settings_row(
            label.clone(),
            rust_i18n::t!("app.appearance.terminal_font_desc").to_string(),
            div()
                .flex()
                .items_center()
                .gap_2()
                .children([-1i16, 1].into_iter().enumerate().map(|(index, delta)| {
                    desktop_ghost_button(format!("font-terminal-{index}"))
                        .label(if delta < 0 { "−" } else { "+" })
                        .accessibility_label(format!(
                            "{} {label}",
                            if delta < 0 {
                                rust_i18n::t!("app.appearance.decrease").to_string()
                            } else {
                                rust_i18n::t!("app.appearance.increase").to_string()
                            }
                        ))
                        .desktop_disabled(if delta < 0 {
                            size <= preferences::MIN_TERMINAL_FONT_SIZE
                        } else {
                            size >= preferences::MAX_TERMINAL_FONT_SIZE
                        })
                        .on_click({
                            let view = view.clone();
                            move |_, _: &mut Window, cx: &mut App| {
                                view.update(cx, |view, cx| {
                                    let current = i16::from(view.preferences.terminal_font_size());
                                    let next = (current + delta).clamp(
                                        i16::from(preferences::MIN_TERMINAL_FONT_SIZE),
                                        i16::from(preferences::MAX_TERMINAL_FONT_SIZE),
                                    );
                                    let Some(next) = u8::try_from(next).ok() else {
                                        return;
                                    };
                                    view.preferences.set_terminal_font_size(next);
                                    view.apply_typography(cx);
                                    view.save_preferences();
                                });
                            }
                        })
                }))
                .child(
                    div()
                        .id("font-terminal-value")
                        .role(gpui_kit::Role::Label)
                        .aria_label(
                            rust_i18n::t!("app.appearance.size_pixels", label = label.as_str(), size = size)
                                .to_string(),
                        )
                        .test_support()
                        .text_sm()
                        .child(format!("{size} px")),
                ),
            &cx.theme().colors,
        )
    }
}
