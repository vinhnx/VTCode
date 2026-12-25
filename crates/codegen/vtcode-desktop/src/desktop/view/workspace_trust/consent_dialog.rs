//! Checkbox-gated confirmation shown before a workspace is trusted.

use super::*;
use gpui_kit::component::checkbox::Checkbox;

impl DesktopView {
    /// Checkbox-gated consent modal for a full-auto trust grant.
    pub(in crate::desktop::view) fn render_trust_consent(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let Some(state) = self.trust_panel.workspace_trust_confirm.as_ref() else {
            return div().into_any_element();
        };
        let acknowledged = state.acknowledged;
        let decline_label = if state.first_prompt {
            rust_i18n::t!("app.trust.stay_restricted").to_string()
        } else {
            rust_i18n::t!("app.trust.confirm_cancel").to_string()
        };
        let title = rust_i18n::t!("app.trust.confirm_title").to_string();

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(modal_scrim(&colors))
            .child(
                div()
                    .id("workspace-trust-confirm-dialog")
                    .test_support()
                    .track_focus(&self.trust_panel.workspace_trust_focus)
                    .focus_trap("workspace-trust-confirm-dialog", &self.trust_panel.workspace_trust_focus)
                    .on_mouse_down_out(move |_, window, cx| {
                        let _updated = weak.update(cx, |view, cx| view.cancel_trust_consent(window, cx));
                    })
                    .role(gpui_kit::Role::Dialog)
                    .accessibility_id("workspace-trust-confirm-dialog")
                    .aria_label(title.clone())
                    .w(px(480.))
                    .max_w_full()
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .rounded_md()
                    .bg(colors.popover)
                    .border_1()
                    .border_color(themes::soft_edge_color(&colors))
                    .shadow_md()
                    .p_5()
                    .child(consent_title_row(title, &colors))
                    .child(
                        div()
                            .text_sm()
                            .text_color(colors.muted_foreground)
                            .child(rust_i18n::t!("app.trust.confirm_body").to_string()),
                    )
                    .child(
                        Checkbox::new("workspace-trust-acknowledge")
                            .label(rust_i18n::t!("app.trust.confirm_risk").to_string())
                            .checked(acknowledged)
                            .cursor_pointer()
                            .on_change(cx.listener(|view, checked: &bool, _, cx| {
                                if let Some(state) = view.trust_panel.workspace_trust_confirm.as_mut() {
                                    state.acknowledged = *checked;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                desktop_secondary_button("workspace-trust-cancel")
                                    .label(decline_label)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.cancel_trust_consent(window, cx);
                                    })),
                            )
                            .child(
                                desktop_danger_button("workspace-trust-confirm")
                                    .label(rust_i18n::t!("app.trust.confirm_action").to_string())
                                    .desktop_disabled(!acknowledged || self.trust_panel.workspace_trust_pending)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.confirm_trust_consent(window, cx);
                                    })),
                            ),
                    ),
            )
            .navigation_fade("workspace-trust-consent-fade", true, false, cx.theme())
            .into_any_element()
    }
}
