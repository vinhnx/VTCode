//! Geometry contract for transcript icon slots: a fixed slot around a small
//! glyph. Screenshots cannot prove a one-rendered-pixel drift, so this test
//! measures resolved bounds instead.

use super::*;

#[gpui_kit::test]
fn transcript_indicators_and_chevrons_use_xsmall_glyphs_in_a_fixed_slot(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.transcript.push(TranscriptItem::new(
                "icons".into(),
                "tool".into(),
                "Apply Patch".into(),
                "completed".into(),
            ));
            // Break the consecutive tool run so both rows render standalone
            // instead of folding into one activity group.
            view.transcript.push(TranscriptItem::new(
                "between".into(),
                "assistant".into(),
                "VT Code".into(),
                "Working.".into(),
            ));
            view.transcript.push(TranscriptItem::new(
                "live".into(),
                "tool".into(),
                "Apply Patch".into(),
                "in progress".into(),
            ));
        });
        window.render_frame(cx);

        let slot = super::super::themes::layout::ICON_SLOT.to_pixels(window.rem_size());
        let gap = super::super::themes::layout::gap::TITLE.to_pixels(window.rem_size());

        let kind_slot = window.find("tool-kind-slot-icons").bounds();
        let kind_glyph = window.find("tool-kind-glyph-icons").bounds();
        let chevron_slot = window.find("tool-chevron-slot-icons").bounds();
        let chevron_glyph = window.find("tool-chevron-glyph-icons").bounds();
        let title = window.find("tool-title-icons").bounds();
        assert_eq!(kind_slot.size.width, slot, "kind icon keeps the fixed slot");
        assert_eq!(chevron_slot.size.width, slot, "chevron keeps the fixed slot");
        assert!(kind_glyph.size.width > px(0.) && kind_glyph.size.width <= px(12.), "kind glyph: {kind_glyph:?}");
        assert!(
            chevron_glyph.size.width > px(0.) && chevron_glyph.size.width <= px(12.),
            "chevron glyph: {chevron_glyph:?}"
        );
        assert!(
            (title.origin.x - kind_slot.right() - gap).abs() <= px(1.),
            "shrinking the glyph must not move the title spine: {title:?} {kind_slot:?}"
        );

        let spinner = window.find("tool-indicator-live-spinner").bounds();
        assert!(spinner.size.width > px(0.) && spinner.size.width <= px(12.), "spinner: {spinner:?}");
    })
    .unwrap();
}
