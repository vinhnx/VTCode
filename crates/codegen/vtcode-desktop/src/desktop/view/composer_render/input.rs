//! Composer draft editor construction: geometry motion and the
//! editor element inside the composer box.

use super::*;

impl DesktopView {
    pub(super) fn composer_input(&self, window: &mut Window, cx: &mut Context<Self>, composer_expanded: bool) -> Input {
        let weak_view = cx.entity().downgrade();
        // One size owns the composer geometry. The box insets its content, so
        // the input adds none: the draft and the button frames below start on
        // one line, and ghost labels inset by button padding (matching
        // transcript tool rows).
        let composer_size = gpui_kit::component::Size::default();
        // The compact surface rests at two rows and follows the draft up to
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
        // Kit pads the text inside the editor, so the slot carries that padding
        // on top of the rows; without it the last row is clipped.
        let composer_height = px(line_height.as_f32() * lines) + composer_size.input_py() * 2.;
        // Strip the editor's code-editor chrome (border, background, mono font,
        // taller leading) so it renders like the Textarea it replaced.
        Editor::new(&self.composer_panel.composer)
            .bordered(false)
            .appearance(false)
            .h(composer_height)
            .font_family(cx.theme().font_family.clone())
            // The draft and its placeholder share the controls' type size, so
            // the box reads as one surface. It still scales with the UI font.
            .text_size(themes::layout::typography::ROW)
            .line_height(gpui_kit::rems(1.25))
            .aria_label(rust_i18n::t!("app.composer.input_label").to_string())
            // Kit insets multiline editor text by the size input token
            // with no override (`set_editor_paddings` is crate-private
            // and unconditional), so shift the element back by that same
            // public token: the draft starts on the transcript spine.
            // Pinned with Kit =0.9.0 (verified: set_editor_paddings still crate-private); recheck the formula on upgrade.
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
            .min_h(px(32.))
            .into_input()
            .accessibility_id("composer")
    }
}
