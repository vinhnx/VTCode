//! Geometry contracts for the inline diff card and transcript icon slots.
//!
//! The change summary is a peer of the turn-files card: one content inset on
//! both sides, one type size in its header, and a fixed icon slot around a
//! small glyph. Screenshots cannot prove a one-rendered-pixel drift, so these
//! tests measure resolved bounds instead.

use super::*;

fn diff_card(id: &str, path: &str) -> TranscriptItem {
    let mut item = TranscriptItem::new(id.into(), "diff".into(), "File changes".into(), String::new());
    item.diff = Some(super::super::DiffCard {
        files: vec![super::super::DiffFile {
            path: path.into(),
            kind: super::super::DiffFileKind::Update,
        }],
        additions: Some(4),
        deletions: Some(4),
        incomplete: false,
        failed: false,
        patch: String::new(),
    });
    item
}

#[gpui_kit::test]
fn diff_card_header_and_file_row_share_both_content_spines(cx: &mut TestAppContext) {
    const PATH: &str = "src/agent/runloop/unified/status_line/tests.rs";

    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| view.transcript.push(diff_card("align", PATH)));
        window.render_frame(cx);

        let title = window.find("diff-title-align").bounds();
        let stats = window.find("diff-stats-align").bounds();
        let status = window.find("diff-status-align").bounds();
        let path = window.find(format!("diff-file-path-align-{PATH}")).bounds();
        let kind = window.find(format!("diff-file-kind-align-{PATH}")).bounds();
        let actions = window.find("diff-actions-align").bounds();

        assert!(
            (title.origin.x - path.origin.x).abs() <= px(1.),
            "title and file path share the leading inset: {title:?} vs {path:?}"
        );
        assert!(
            (actions.right() - kind.right()).abs() <= px(1.),
            "header actions and file kind share the trailing inset: {actions:?} vs {kind:?}"
        );
        for (name, text) in [("stats", stats), ("status", status)] {
            assert!(
                (text.size.height - title.size.height).abs() <= px(1.),
                "{name} and title use one type size: {name}={text:?} title={title:?}"
            );
        }
        assert_eq!(
            window.find("diff-align").bounds().size.height,
            window.find("diff-open-changes-align").bounds().size.height,
            "header actions share one size tier"
        );

        let row = window.find("transcript-row-align").bounds();
        window.hover("transcript-row-align", cx);
        window.render_frame(cx);
        assert_eq!(window.find("transcript-row-align").bounds(), row, "hover must not reflow the card");

        // The relationships are rem-based, so the same spines must survive
        // accessibility font zoom rather than only the 16px default.
        view.update(cx, |view, cx| {
            view.preferences.ui_font_size = Some(24);
            view.apply_typography(cx);
        });
        window.render_frame(cx);
        let title = window.find("diff-title-align").bounds();
        let stats = window.find("diff-stats-align").bounds();
        let status = window.find("diff-status-align").bounds();
        let path = window.find(format!("diff-file-path-align-{PATH}")).bounds();
        let kind = window.find(format!("diff-file-kind-align-{PATH}")).bounds();
        let actions = window.find("diff-actions-align").bounds();
        assert!((title.origin.x - path.origin.x).abs() <= px(1.), "zoomed leading spine: {title:?} vs {path:?}");
        assert!((actions.right() - kind.right()).abs() <= px(1.), "zoomed trailing spine: {actions:?} vs {kind:?}");
        assert!((stats.size.height - title.size.height).abs() <= px(1.), "zoomed stats type scale");
        assert!((status.size.height - title.size.height).abs() <= px(1.), "zoomed status type scale");
    })
    .unwrap();
}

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
