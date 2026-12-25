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

/// Success is the expected outcome: only states that need attention take a
/// color, and the accessible name still announces completion.
#[gpui_kit::test]
fn completed_tools_stay_quiet_and_exceptions_keep_their_color(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let colors = cx.theme().colors;
        let muted = crate::desktop::themes::muted_text(&colors);
        assert_eq!(DesktopView::activity_status_color(ActivityState::Completed, colors), muted);
        assert_eq!(DesktopView::activity_status_color(ActivityState::Running, colors), colors.primary);
        assert_eq!(DesktopView::activity_status_color(ActivityState::Failed, colors), colors.danger);
        assert_eq!(DesktopView::activity_status_color(ActivityState::Interrupted, colors), colors.warning);

        view.update(cx, |view, _| {
            view.transcript.push(TranscriptItem::new(
                "done".into(),
                "tool".into(),
                "Read Cargo.toml".into(),
                "completed".into(),
            ));
        });
        window.render_frame(cx);
        let label = window.find("tool-done").label().map(str::to_owned).unwrap_or_default();
        assert!(label.contains("completed"), "status stays in the accessible name: {label}");
    })
    .unwrap();
}

/// An edit row splits its title into two targets but reads like any other
/// tool row: same spine, same gap, at default and zoomed sizes.
#[gpui_kit::test]
fn edit_rows_share_the_tool_title_rhythm(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        view.transcript.push(TranscriptItem::new(
            "read".into(),
            "tool".into(),
            "Read Cargo.toml".into(),
            "completed".into(),
        ));
        view.transcript.push(TranscriptItem::new(
            "between".into(),
            "assistant".into(),
            "VT Code".into(),
            "Working.".into(),
        ));
        let mut edit =
            TranscriptItem::new("edit".into(), "tool".into(), "Edited main.rs +3 -1".into(), "completed".into());
        edit.edit_path = Some("src/main.rs".into());
        view.transcript.push(edit);
    });
    for font_size in [16., 24.] {
        cx.update(|cx| gpui_kit::component::theme::Theme::update(cx, |theme| theme.font_size = px(font_size)));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let left = |window: &gpui_kit::Window, id: &str| window.find(id.to_owned()).bounds().left();
            let gap = |window: &gpui_kit::Window, id: &str| {
                left(window, &format!("tool-title-rest-{id}"))
                    - window.find(format!("tool-title-verb-{id}")).bounds().right()
            };
            let spine = left(window, "tool-title-verb-edit") - left(window, "tool-title-verb-read");
            assert!(spine.abs() <= px(1.), "{font_size}px: verbs share one spine, off by {spine:?}");
            let drift = gap(window, "edit") - gap(window, "read");
            assert!(drift.abs() <= px(1.), "{font_size}px: verb-to-name gap differs by {drift:?}");
        })
        .unwrap();
    }
}

/// A command card and its title start on the same line.
#[gpui_kit::test]
fn command_cards_start_on_the_title_spine(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    view.update(cx, |view, _| {
        let mut row = TranscriptItem::new("run".into(), "tool".into(), "Ran cargo test".into(), "completed".into());
        row.command = Some("cargo test".into());
        row.expanded = true;
        view.transcript.push(row);
    });
    for font_size in [16., 24.] {
        cx.update(|cx| gpui_kit::component::theme::Theme::update(cx, |theme| theme.font_size = px(font_size)));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let card = window.find("tool-command-card-run").bounds().left();
            let title = window.find("tool-title-run").bounds().left();
            assert!((card - title).abs() <= px(1.), "{font_size}px: card at {card:?}, title at {title:?}");
        })
        .unwrap();
    }
}

/// Group markers use the same glyph size as tool rows.
#[gpui_kit::test]
fn idle_group_markers_match_tool_glyphs(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            for id in ["first", "second"] {
                view.transcript.push(TranscriptItem::new(
                    id.into(),
                    "tool".into(),
                    "Read Cargo.toml".into(),
                    "completed".into(),
                ));
            }
            view.transcript.push(TranscriptItem::new(
                "prose".into(),
                "assistant".into(),
                "VT Code".into(),
                "Done.".into(),
            ));
        });
        window.render_frame(cx);
        let glyph = window.find("activity-group-glyph-first").bounds();
        assert!(glyph.size.width > px(0.) && glyph.size.width <= px(12.), "group glyph: {glyph:?}");
    })
    .unwrap();
}
