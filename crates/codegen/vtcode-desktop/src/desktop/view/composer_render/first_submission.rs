//! First-submission waiting card shown while the initial session loads.

use super::*;

impl DesktopView {
    pub(super) fn composer_first_submission_card(
        &self,
        colors: gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.submissions.first_submission.is_none() || self.session_load.session_request.is_some() {
            return None;
        }
        let waiting_label = rust_i18n::t!("app.session.waiting_to_send").to_string();
        Some(
            div()
                .w_full()
                .rounded_md()
                .border_1()
                .border_color(themes::hairline(colors.popover, colors.foreground))
                .bg(colors.popover)
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .id("startup-send-status")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(waiting_label.clone())
                        .child(waiting_label),
                )
                .child(
                    desktop_ghost_button("cancel-startup-send")
                        .label(rust_i18n::t!("app.session.keep_as_draft").to_string())
                        .small()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.submissions.retained_submission = view.submissions.first_submission.take();
                            view.status = rust_i18n::t!(i18n::COMPOSER_MESSAGE_NOT_SUBMITTED).to_string();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}
