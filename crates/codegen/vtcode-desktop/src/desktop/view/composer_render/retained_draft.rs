//! Retained (unsubmitted) draft recovery card.

use super::*;

impl DesktopView {
    pub(super) fn composer_retained_draft(
        &self,
        colors: gpui_kit::component::theme::ThemeColor,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let draft = self.submissions.retained_submission.as_ref()?;
        let prompt = draft.prompt.clone();
        let explanation = if draft.delivery_uncertain {
            rust_i18n::t!("app.composer.delivery_unconfirmed").to_string()
        } else {
            rust_i18n::t!("app.composer.draft_not_submitted").to_string()
        };
        Some(
            div()
                .w_full()
                .rounded_md()
                .border_1()
                .border_color(themes::hairline(colors.popover, colors.foreground))
                .bg(colors.popover)
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .child(row_title(explanation, &colors))
                .child(rust_i18n::t!("app.composer.clear_draft_hint").to_string())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            desktop_primary_button("restore-submission")
                                .label(rust_i18n::t!("app.composer.restore_draft").to_string())
                                .desktop_disabled(
                                    !self.composer_panel.composer.read(cx).value().is_empty()
                                        || !self.attachment_panel.attachments.is_empty()
                                        || self.attachment_panel.attachments_picker_open
                                        || self.session_load.session_request.is_some(),
                                )
                                .on_click(cx.listener(|view, _, window, cx| view.restore_submission(window, cx))),
                        )
                        .child(
                            desktop_ghost_button("copy-retained-prompt")
                                .label(rust_i18n::t!("app.composer.copy_prompt").to_string())
                                .on_click(move |_, window, cx| {
                                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(prompt.clone()));
                                    crate::desktop::notifications::copied_to_clipboard(window, cx);
                                }),
                        )
                        .child(
                            desktop_ghost_button("dismiss-retained-prompt")
                                .label(rust_i18n::t!("app.composer.dismiss").to_string())
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.submissions.retained_submission = None;
                                    view.prune_attachment_thumbnails();
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
}
