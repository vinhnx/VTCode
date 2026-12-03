//! File preview panel rendering for `DesktopView`.

use super::*;

impl DesktopView {
    pub(in crate::desktop::view) fn render_file_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let weak = cx.entity().downgrade();
        let colors = &theme.colors;
        // The only caller gates on `file_preview.is_some()`, so this
        // placeholder arm never renders; it keeps the function total.
        let Some(preview) = self.workspace_files.file_preview.as_ref() else {
            return div().into_any_element();
        };
        let mono = theme.mono_font_family.clone();
        // File commands ride a Kit toolbar: roving arrow keys across the
        // actions plus one accessible group label. Text previews were
        // removed: images view here, everything else opens externally.
        let mut actions = ToolbarGroup::new("file-preview-actions").label("File preview actions");
        actions = actions.child(
            desktop_ghost_button("open-preview-editor")
                .label(rust_i18n::t!("app.file_preview.open_in_editor").to_string())
                .small()
                .on_click(cx.listener(|view, _, window, cx| {
                    view.open_preview_in_editor(files::ExternalEditor::System, window, cx)
                })),
        );
        actions = actions.child(desktop_ghost_button("open-preview-vscode").label("VS Code").small().on_click(
            cx.listener(|view, _, window, cx| view.open_preview_in_editor(files::ExternalEditor::VsCode, window, cx)),
        ));
        actions = actions.child(
            desktop_ghost_button("close-preview")
                .tooltip_with_action(
                    rust_i18n::t!("app.file_preview.close_tooltip").to_string(),
                    &DismissOverlay,
                    Some(key_context::DESKTOP),
                )
                .label(rust_i18n::t!("app.file_preview.close").to_string())
                .small()
                .on_click(cx.listener(|this, _, window, cx| this.close_file_preview(window, cx))),
        );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .px_4()
            .pb_4()
            .pt(px(40.))
            .bg(modal_scrim(colors))
            .child(
                div()
                    .id("file-preview")
                    .test_support()
                    .track_focus(&self.workspace_files.preview_focus)
                    .focus_trap("file-preview", &self.workspace_files.preview_focus)
                    // Click-away dismissal, mirroring the palette panel: a
                    // press on the scrim closes the preview.
                    .on_mouse_down_out(move |_, window, cx| {
                        let _updated = weak.update(cx, |view, cx| {
                            // The rename dialog paints above the preview and
                            // repoints it on commit: presses inside the rename
                            // surface must not dismiss the preview beneath.
                            if view.workspace_files.file_rename.is_none() {
                                view.close_file_preview(window, cx);
                            }
                        });
                    })
                    .role(gpui_kit::Role::Dialog)
                    .accessibility_id("file-preview")
                    .aria_label(
                        rust_i18n::t!("app.file_preview.accessibility_title", path = preview.rel_path.as_str())
                            .to_string(),
                    )
                    .aria_description(rust_i18n::t!("app.file_preview.accessibility_description").to_string())
                    .w(px(860.))
                    .max_w_full()
                    .max_h_full()
                    .flex()
                    .flex_col()
                    .rounded_md()
                    .bg(colors.secondary)
                    .shadow_md()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(themes::layout::typography::ROW)
                                    .font_medium()
                                    .font_family(mono.clone())
                                    .child(preview.rel_path.clone()),
                            )
                            .child(Toolbar::new("file-preview-toolbar").small().flex_wrap().child(actions)),
                    )
                    .when_some(self.workspace_files.preview_editor_error.as_ref(), |panel, error| {
                        panel.child(warning_alert("preview-editor-error", error.clone(), colors))
                    })
                    .child(match preview.image.clone() {
                        // The viewer only ever holds images: the open path
                        // gates on the image allowlist, so the `None` arm
                        // keeps the match total without rendering.
                        Some(image) => {
                            // `img()` decodes `Arc<Image>` asynchronously. An id gives
                            // the element retained state, which animated GIF/WebP need
                            // to advance frames; without one they show only frame 0.
                            let unavailable =
                                rust_i18n::t!("app.files.preview_unavailable", path = preview.rel_path.as_str())
                                    .to_string();
                            div()
                                .id("file-preview-body")
                                .test_support()
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .overflow_hidden()
                                .p_3()
                                .child(
                                    img(image)
                                        .id("file-preview-image")
                                        .max_w_full()
                                        .max_h_full()
                                        .object_fit(gpui_kit::ObjectFit::Contain)
                                        .rounded_md()
                                        // Decode failures happen after the file read,
                                        // so `open_image_viewer` cannot catch them.
                                        .with_fallback(move || {
                                            div()
                                                .id("file-preview-unavailable")
                                                .test_support()
                                                .role(gpui_kit::Role::Label)
                                                .aria_label(unavailable.clone())
                                                .text_sm()
                                                .child(unavailable.clone())
                                                .into_any_element()
                                        })
                                        .test_support(),
                                )
                                .into_any_element()
                        }
                        None => div().into_any_element(),
                    }),
            )
            .navigation_fade("file-preview-fade", true, false, cx.theme())
            .into_any_element()
    }
}
