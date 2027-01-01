//! Geometry contract for transcript icon slots: a fixed slot around a small
//! glyph. Screenshots cannot prove a one-rendered-pixel drift, so this test
//! measures resolved bounds instead.

use super::*;
use crate::desktop::view::{EditTotals, ToolCategory};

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

        let lane = window.find("tool-lane-icons").bounds();
        let chevron_slot = window.find("tool-chevron-slot-icons").bounds();
        let chevron_glyph = window.find("tool-chevron-glyph-icons").bounds();
        let title = window.find("tool-title-icons").bounds();
        assert_eq!(lane.size.width, slot, "the empty lane keeps the fixed slot");
        assert!(window.try_find("tool-indicator-icons-spinner").is_none(), "a finished call shows no spinner");
        assert_eq!(chevron_slot.size.width, slot, "chevron keeps the fixed slot");
        assert!(
            chevron_glyph.size.width > px(0.) && chevron_glyph.size.width <= px(12.),
            "chevron glyph: {chevron_glyph:?}"
        );
        assert!(
            (title.origin.x - lane.right() - gap).abs() <= px(1.),
            "the empty lane holds the title spine: {title:?} {lane:?}"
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

fn command(id: &str, status: &str) -> TranscriptItem {
    let mut row = TranscriptItem::new(id.into(), "tool".into(), "Ran cargo test".into(), status.into());
    row.command = Some("cargo test".into());
    row
}

/// The verb, the spinner and the status text all follow the row's state.
#[gpui_kit::test]
fn a_tool_row_follows_its_state(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        let mut verb_left = None;
        for (status, awaiting, verb, spinner, note) in [
            ("in progress", true, "Run", false, Some("waiting for approval")),
            ("in progress", false, "Running", true, None),
            ("completed", false, "Ran", false, None),
            ("failed (exit 101)", false, "Ran", false, Some("failed (exit 101)")),
            ("interrupted", false, "Ran", false, Some("interrupted")),
        ] {
            view.update(cx, |view, _| {
                view.transcript.clear();
                let mut row = command("run", status);
                row.awaiting_approval = awaiting;
                view.transcript.push(row);
                view.transcript.toggle_activity_group("run");
            });
            window.render_frame(cx);
            let label = window.find("tool-run").label().map(str::to_owned).unwrap_or_default();
            assert!(label.contains(&format!("{verb} cargo test")), "{status}: {label}");
            assert_eq!(window.try_find("tool-indicator-run-spinner").is_some(), spinner, "{status}: row spinner");
            assert_eq!(
                window.try_find("activity-group-running-indicator-run").is_some(),
                spinner,
                "{status}: group spinner"
            );
            assert_eq!(window.try_find("tool-status-run").is_some(), note.is_some(), "{status}: status text");
            if let Some(note) = note {
                assert!(label.contains(note), "{status}: the label names the visible status: {label}");
            }
            let left = window.find("tool-title-verb-run").bounds().left();
            assert_eq!(*verb_left.get_or_insert(left), left, "{status}: the verb never moves");
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn group_rows_read_as_one_sentence_with_a_following_chevron(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.transcript.push(command("first", "failed (exit 101)"));
            let mut edit =
                TranscriptItem::new("edit".into(), "tool".into(), "Edited main.rs".into(), "completed".into());
            edit.activity_category = Some(ToolCategory::Edit);
            edit.edit_path = Some("src/main.rs".into());
            edit.edit_totals = Some(EditTotals { additions: 3, deletions: 0 });
            view.transcript.push(edit);
        });
        window.render_frame(cx);
        assert_eq!(
            window.find("activity-group-first").label(),
            Some("Expand Edited main.rs, ran a command, Tests failed +3")
        );
        let sentence = window.find("activity-group-summary-label-first").bounds();
        let failed = window.find("activity-group-tests-failed-first").bounds();
        let counts = window.find("activity-group-change-counts-first").bounds();
        let chevron = window.find("activity-group-chevron-first").bounds();
        let row = window.find("activity-group-toggle-first").bounds();
        assert!(sentence.right() < failed.left() && failed.right() < counts.left() && counts.right() < chevron.left());
        assert!(chevron.right() < row.right() - px(40.), "the chevron follows the text: {chevron:?} in {row:?}");
    })
    .unwrap();
}
