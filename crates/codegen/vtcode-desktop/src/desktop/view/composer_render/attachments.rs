//! Composer attachment cards row.

use super::*;

impl DesktopView {
    pub(super) fn composer_attachments(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.attachment_panel.attachments.is_empty() {
            return None;
        }
        Some(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(self.attachment_panel.attachments.iter().map(|attachment| {
                    let path = attachment.path.clone();
                    let is_image = files::is_image_path(&attachment.path);
                    let thumbnail = self.attachment_panel.attachment_thumbnails.get(&path).cloned();
                    attachment_cards::base_attachment_card(&attachment.path, attachment.text.len(), is_image, thumbnail)
                        .actions(
                            AttachmentActions::new()
                                // In-app viewing is images-only now; text
                                // attachments open through Open below.
                                .when(is_image, |actions| {
                                    actions.child({
                                        let view_path = path.clone();
                                        desktop_ghost_button(opaque_path_element_id("view-attachment", &path))
                                            .icon(IconName::Eye)
                                            .accessibility_label(
                                                rust_i18n::t!("app.composer.view_attachment").to_string(),
                                            )
                                            .xsmall()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_image_viewer(view_path.clone(), window, cx);
                                            }))
                                    })
                                })
                                .child({
                                    let open_path = path.clone();
                                    let editor = self.preferences.file_open_destination().external_editor();
                                    desktop_ghost_button(opaque_path_element_id("open-attachment", &path))
                                        .icon(IconName::ExternalLink)
                                        .accessibility_label(rust_i18n::t!("app.composer.open_attachment").to_string())
                                        .xsmall()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_file_in_editor(&open_path, editor, window, cx);
                                        }))
                                })
                                .child(
                                    desktop_ghost_button(opaque_path_element_id("remove-attachment", &path))
                                        .icon(IconName::X)
                                        .accessibility_label(
                                            rust_i18n::t!(
                                                "app.composer.remove_attachment",
                                                path = attachment.path.as_str()
                                            )
                                            .to_string(),
                                        )
                                        .xsmall()
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| this.remove_attachment(path.clone(), cx)),
                                        ),
                                ),
                        )
                }))
                .into_any_element(),
        )
    }
}
