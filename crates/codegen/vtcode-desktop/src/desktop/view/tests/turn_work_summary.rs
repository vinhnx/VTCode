use super::*;
use crate::desktop::view::{DiffCard, DiffFile, DiffFileKind};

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
fn turn_header_without_changes_omits_counts(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| seed_turn(view, false));
        window.render_frame(cx);

        assert_eq!(window.find("turn-work-turn").label(), Some("Collapse Completed 3 steps in 23m 37s"));
        assert!(window.try_find("turn-work-change-counts-turn").is_none());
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
        assert_eq!(label.origin.x, header.origin.x, "the summary stays on the shared spine");
        assert!(
            (label.size.height - counts.size.height).abs() <= px(1.),
            "counts and prose use one type tier: {label:?} vs {counts:?}"
        );

        // The prose-bearing turn starts expanded, revealing the tool group;
        // both disclosures must stay on one spine and neither control drifts.
        let group_label = window.find("activity-group-label-read").bounds();
        assert_eq!(header.origin.x, group_label.origin.x, "turn and tool disclosures share the label spine");
        assert_eq!(window.find("turn-work-summary-label-turn").bounds().origin.x, label.origin.x);
    })
    .unwrap();
}
