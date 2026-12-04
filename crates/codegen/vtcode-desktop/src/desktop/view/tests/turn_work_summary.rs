use super::*;
use crate::desktop::view::{DiffCard, DiffFile, DiffFileKind, InspectorTab};

fn seed_turn(view: &mut DesktopView, with_changes: bool) {
    for (id, role, text) in [
        ("progress", "assistant", "Working"),
        ("read", "tool", "completed"),
        ("run", "tool", "completed"),
        ("edit", "tool", "completed"),
    ] {
        view.transcript
            .push(TranscriptItem::new(id.into(), role.into(), id.into(), text.into()));
        view.transcript.set_item_turn(id, "turn");
    }
    if with_changes {
        let mut diff = TranscriptItem::new("diff".into(), "diff".into(), "Diff".into(), "".into());
        diff.diff = Some(DiffCard {
            files: vec![DiffFile { path: "main.rs".into(), kind: DiffFileKind::Update }],
            additions: None,
            deletions: None,
            incomplete: false,
            failed: false,
            patch: "diff --git a/main.rs b/main.rs\n--- a/main.rs\n+++ b/main.rs\n@@ -1 +1,2 @@\n-old\n+new\n+extra\n"
                .into(),
        });
        view.transcript.push(diff);
        view.transcript.set_item_turn("diff", "turn");
    }
    view.transcript
        .push(TranscriptItem::new("final".into(), "assistant".into(), "Agent".into(), "Done".into()));
    view.transcript.set_item_turn("final", "turn");
    view.transcript.complete_turn_group("turn", "final");
    view.transcript
        .set_completion_time("turn", "final", "10:15".into(), Some("23m 37s".into()));
}

#[gpui_kit::test]
fn turn_header_summarizes_completed_work_and_opens_changes(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            seed_turn(view, true);
            view.inspector.inspector_open = true;
            view.inspector.inspector_tab = InspectorTab::Output;
        });
        window.render_frame(cx);

        assert_eq!(
            window.find("turn-work-turn").label(),
            Some("Expand Completed 3 steps in 23m 37s +2 −1"),
            "the accessible name carries the whole summary, including counts"
        );
        assert!(window.try_find("turn-work-summary-label-turn").is_some());
        assert!(window.try_find("turn-work-change-counts-turn").is_some());
        assert_eq!(window.find("turn-work-changes-turn").label(), Some("View changes"));

        window.click("turn-work-changes-turn", cx);
        window.render_frame(cx);
        assert!(view.read(cx).inspector.inspector_open);
        assert_eq!(view.read(cx).inspector.inspector_tab, InspectorTab::Changes);
    })
    .unwrap();
}

#[gpui_kit::test]
fn turn_header_without_changes_omits_counts_and_disables_the_action(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| seed_turn(view, false));
        window.render_frame(cx);

        assert_eq!(window.find("turn-work-turn").label(), Some("Expand Completed 3 steps in 23m 37s"));
        assert!(window.try_find("turn-work-change-counts-turn").is_none());

        view.update(cx, |view, _| view.inspector.inspector_open = false);
        window.render_frame(cx);
        window.click("turn-work-changes-turn", cx);
        window.render_frame(cx);
        assert!(!view.read(cx).inspector.inspector_open, "a turn with no files has no Changes destination");
    })
    .unwrap();
}

#[gpui_kit::test]
fn turn_header_summary_keeps_the_shared_spine_and_one_type_scale(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| seed_turn(view, true));
        window.render_frame(cx);

        let header = window.find("turn-work-label-turn").bounds();
        let label = window.find("turn-work-summary-label-turn").bounds();
        let counts = window.find("turn-work-change-counts-turn").bounds();
        let changes_x = window.find("turn-work-changes-turn").bounds().origin.x;
        assert_eq!(label.origin.x, header.origin.x, "the summary stays on the shared spine");
        assert!(
            (label.size.height - counts.size.height).abs() <= px(1.),
            "counts and prose use one type tier: {label:?} vs {counts:?}"
        );
        assert!(
            (window.find("turn-work-changes-turn").bounds().size.height
                - window.find("turn-work-turn").bounds().size.height)
                .abs()
                <= px(1.),
            "the Changes action and the disclosure keep one control tier"
        );

        // Expanding the work log reveals the tool group; both disclosures must
        // stay on one spine and neither control may drift.
        window.click("turn-work-turn", cx);
        window.render_frame(cx);
        let group_label = window.find("activity-group-label-read").bounds();
        assert_eq!(header.origin.x, group_label.origin.x, "turn and tool disclosures share the label spine");
        assert_eq!(window.find("turn-work-summary-label-turn").bounds().origin.x, label.origin.x);
        assert_eq!(window.find("turn-work-changes-turn").bounds().origin.x, changes_x);
    })
    .unwrap();
}
