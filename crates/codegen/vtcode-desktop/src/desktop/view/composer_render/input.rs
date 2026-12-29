//! Composer draft input construction: geometry motion and the
//! textarea element inside the composer box.

use super::*;

impl DesktopView {
    pub(super) fn composer_input(&self, window: &mut Window, cx: &mut Context<Self>, composer_expanded: bool) -> Input {
        let weak_view = cx.entity().downgrade();
        // One size owns the composer geometry. The box insets its content, so
        // the input adds none: the draft and the button frames below start on
        // one line, and ghost labels inset by button padding (matching
        // transcript tool rows).
        let composer_size = gpui_kit::component::Size::default();
        // The compact surface rests at one row and follows the draft up to
        // five, one row at a time without easing, so the row being typed is
        // never clipped. The tall surface is a fixed sixteen rows, so the
        // toggle always shows. Long drafts switch surfaces instead of fighting
        // for more rows; the sampled motion eases only that switch.
        let target_lines = if composer_expanded {
            COMPOSER_EXPANDED_LINES
        } else {
            self.composer_compact_rows(cx)
        } as f32;
        let lines = self
            .composer_panel
            .composer_height_motion
            .sample(target_lines, cx.theme(), window, cx);
        let line_height = self
            .composer_panel
            .composer
            .read(cx)
            .line_height()
            .filter(|height| height.as_f32() > 0.)
            // Before first layout, match the `rems(1.25)` line height set on the
            // element instead of guessing from the UI font size.
            .unwrap_or(gpui_kit::rems(1.25).to_pixels(window.rem_size()));
        // The textarea carries only its top padding: the bottom inset is zero
        // so the draft sits directly above the action row, and the slot height
        // is the rows plus that top padding.
        let composer_height = px(line_height.as_f32() * lines) + composer_size.input_py();
        Textarea::new(&self.composer_panel.composer)
            .bordered(false)
            .appearance(false)
            .h(composer_height)
            // Neutralize the group's multiline `min_h_16()` floor; the explicit
            // composer height owns the geometry, including the one-row rest.
            .min_h(composer_height)
            .font_family(cx.theme().font_family.clone())
            // The draft and its placeholder share the controls' type size, so
            // the box reads as one surface. It still scales with the UI font.
            .text_size(themes::layout::typography::ROW)
            .line_height(gpui_kit::rems(1.25))
            .aria_label(rust_i18n::t!("app.composer.input_label").to_string())
            // Shift the element back by the horizontal inset so the draft
            // starts on the transcript spine, matching the button frames.
            .ml(-composer_size.input_px())
            .cursor_text()
            // Files copied in Finder arrive on the clipboard as
            // `ExternalPaths`; pasting them attaches instead of letting the
            // input insert raw paths. Plain text pastes fall through.
            .on_paste(move |item, _, app| {
                let paths: Vec<PathBuf> = item
                    .entries()
                    .iter()
                    .filter_map(|entry| match entry {
                        gpui_kit::ClipboardEntry::ExternalPaths(paths) => Some(paths.0.to_vec()),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                if paths.is_empty() {
                    return false;
                }
                if let Some(view) = weak_view.upgrade() {
                    view.update(app, |view, cx| view.attach_dropped_files(&paths, cx));
                }
                true
            })
            .into_input()
            // Override Kit's size-derived multiline padding: keep the top and
            // side insets, drop the bottom inset that read as dead space above
            // the action row.
            .editor_paddings(Edges {
                top: composer_size.input_py(),
                right: composer_size.input_px(),
                bottom: px(0.),
                left: composer_size.input_px(),
            })
            .accessibility_id("composer")
    }
}
