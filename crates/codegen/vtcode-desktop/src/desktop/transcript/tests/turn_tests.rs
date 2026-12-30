use super::*;

#[test]
fn completion_time_requires_matching_assistant_identity() {
    let mut transcript = Transcript::default();
    transcript.push(item(1, "user", "question"));
    transcript.push(item(2, "assistant", "answer"));
    transcript.set_item_turn("1", "turn-a");
    transcript.set_item_turn("2", "turn-b");
    transcript.set_completion_time("turn-a", "1", "10:15".into(), None);
    transcript.set_completion_time("turn-a", "missing", "10:15".into(), None);
    transcript.set_completion_time("turn-a", "2", "10:15".into(), None);
    assert!(transcript.get(0).unwrap().completed_at.is_none());
    assert!(transcript.get(1).unwrap().completed_at.is_none());
    transcript.set_completion_time("turn-b", "2", "10:15".into(), Some("13m 24s".into()));
    assert_eq!(transcript.get(1).unwrap().completed_at.as_deref(), Some("10:15"));
    assert_eq!(transcript.get(1).unwrap().completed_elapsed.as_deref(), Some("13m 24s"));
}

#[test]
fn humanize_elapsed_uses_clock_symbol_tiers() {
    assert_eq!(humanize_elapsed(0), "0s");
    assert_eq!(humanize_elapsed(42), "42s");
    assert_eq!(humanize_elapsed(60), "1m 0s");
    assert_eq!(humanize_elapsed(804), "13m 24s");
    assert_eq!(humanize_elapsed(3600), "1h 0m");
    assert_eq!(humanize_elapsed(3900), "1h 5m");
    assert_eq!(humanize_elapsed(86_400), "1d 0h");
    assert_eq!(humanize_elapsed(90_061), "1d 1h");
    assert_eq!(humanize_elapsed(-5), "0s");
}

#[test]
fn item_turn_identity_survives_streamed_updates() {
    let mut transcript = Transcript::default();
    transcript.upsert(item(7, "assistant", "first"));
    transcript.set_item_turn("7", "turn-a");
    transcript.upsert(item(7, "assistant", "updated"));
    assert_eq!(transcript.get(0).unwrap().turn_id.as_deref(), Some("turn-a"));
    transcript.upsert(item(8, "tool", "running"));
    transcript.set_item_turn("8", "turn-b");
    assert_eq!(transcript.get(1).unwrap().turn_id.as_deref(), Some("turn-b"));
}

#[test]
fn complete_turn_group_invalidates_single_row_turn() {
    // With no other rows in the turn there is no group head, but the final
    // row's file summary is still rewritten. The revision and remeasure must
    // reflect that mutation instead of being skipped.
    let mut transcript = Transcript::default();
    transcript.push(item(1, "assistant", "answer"));
    transcript.set_item_turn("1", "turn-a");
    let before = transcript.revision();
    let _ = transcript.take_layout_changes();

    transcript.complete_turn_group("turn-a", "1");

    assert!(transcript.revision() > before, "single-row completion still mutates the final row",);
    assert!(
        transcript.take_layout_changes().iter().any(|change| matches!(
            change,
            super::super::TranscriptLayoutChange::RemeasureItems(range) if *range == (0..1)
        )),
        "the final row must be remeasured even without a group head",
    );
}

#[test]
fn interleaved_prose_keeps_completed_turn_group_expanded() {
    // A turn that narrates between tool groups keeps its work visible:
    // non-final assistant prose forces the completed group expanded.
    let mut transcript = Transcript::default();
    transcript.push(item(1, "assistant", "Checking the parser tests."));
    transcript.set_item_turn("1", "turn-a");
    transcript.push(item(2, "tool", "running"));
    transcript.set_item_turn("2", "turn-a");
    transcript.push(item(3, "assistant", "done"));
    transcript.set_item_turn("3", "turn-a");

    transcript.complete_turn_group("turn-a", "3");

    let head = transcript.get(0).unwrap();
    assert!(head.turn_group_head);
    assert!(head.turn_group_expanded, "prose-bearing turn stays expanded");
    // Prose is grouped like other work rows; expansion is what reveals it.
    assert!(head.turn_grouped);
    assert!(!head.is_reasoning());
}

#[test]
fn reasoning_rows_do_not_expand_completed_turn_group() {
    // Thought summaries are subordinate rows: alone they do not force the
    // group open, and they never classify as assistant prose.
    let mut transcript = Transcript::default();
    transcript.push(item(1, "reasoning", "Considering the parser."));
    transcript.set_item_turn("1", "turn-a");
    transcript.push(item(2, "tool", "running"));
    transcript.set_item_turn("2", "turn-a");
    transcript.push(item(3, "assistant", "done"));
    transcript.set_item_turn("3", "turn-a");

    let thought = transcript.get(0).unwrap();
    assert!(thought.is_reasoning());
    assert!(!thought.is_assistant());
    assert!(!thought.is_conversation_searchable());

    transcript.complete_turn_group("turn-a", "3");

    let head = transcript.get(0).unwrap();
    assert!(head.turn_group_head);
    assert!(!head.turn_group_expanded, "thought-only turn stays collapsed");
}

#[test]
fn turn_files_deduplicate_and_exclude_failed_or_other_turns() {
    use super::super::{DiffCard, DiffFile, DiffFileKind};
    let mut transcript = Transcript::default();
    for (id, turn, path, failed) in [
        (1, "a", "one.rs", false),
        (2, "a", "one.rs", false),
        (3, "a", "bad.rs", true),
        (4, "b", "other.rs", false),
    ] {
        let mut row = item(id, "diff", "");
        row.diff = Some(DiffCard {
            files: vec![DiffFile { path: path.into(), kind: DiffFileKind::Update }],
            additions: None,
            deletions: None,
            incomplete: false,
            failed,
            patch: String::new(),
        });
        transcript.push(row);
        transcript.set_item_turn(&id.to_string(), turn);
    }
    transcript.push(item(5, "assistant", "done"));
    transcript.set_item_turn("5", "a");
    transcript.complete_turn_group("a", "5");
    let files = &transcript.get(4).unwrap().turn_files;
    assert_eq!(files.iter().map(|file| file.file.path.as_str()).collect::<Vec<_>>(), ["one.rs"]);
}

#[test]
fn turn_files_deduplicate_late_repeats_without_losing_first_seen_order() {
    use super::super::{DiffCard, DiffFile, DiffFileKind};
    let patch_for = |path: &str| {
        format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1,2 @@\n-old\n+new\n+extra\n")
    };
    let mut transcript = Transcript::default();
    // Enough distinct paths that a repeated linear scan would revisit each one
    // many times, plus one late repeat of the very first path.
    for index in 1..=32 {
        let path = format!("file-{index}.rs");
        let mut row = item(index, "diff", "");
        row.diff = Some(DiffCard {
            files: vec![DiffFile { path: path.clone(), kind: DiffFileKind::Update }],
            additions: None,
            deletions: None,
            incomplete: false,
            failed: false,
            patch: patch_for(&path),
        });
        transcript.push(row);
        transcript.set_item_turn(&index.to_string(), "a");
    }
    let repeat = 33;
    let mut row = item(repeat, "diff", "");
    row.diff = Some(DiffCard {
        files: vec![DiffFile {
            path: "file-1.rs".into(),
            kind: DiffFileKind::Update,
        }],
        additions: None,
        deletions: None,
        incomplete: false,
        failed: false,
        patch: patch_for("file-1.rs"),
    });
    transcript.push(row);
    transcript.set_item_turn(&repeat.to_string(), "a");
    transcript.push(item(34, "assistant", "done"));
    transcript.set_item_turn("34", "a");
    transcript.complete_turn_group("a", "34");

    let final_item = transcript.get(33).unwrap();
    let files = &final_item.turn_files;
    assert_eq!(files.len(), 32);
    assert_eq!(files[0].file.path, "file-1.rs");
    assert_eq!(files[31].file.path, "file-32.rs");
    // The repeated path adds up both edits; the totals agree with the rows.
    assert_eq!(files[0].counts, Some((4, 2)));
    assert_eq!(files[1].counts, Some((2, 1)));
    assert_eq!(final_item.turn_file_totals, Some((66, 33)));
}

#[test]
fn a_file_that_one_patch_changes_twice_counts_every_section() {
    use super::super::{DiffCard, DiffFile, DiffFileKind};
    // Two sections of one path, `+2/-1` and `+3/-1`. The producer names the
    // file once for each of them.
    let patch = concat!(
        "diff --git a/one.rs b/one.rs\n",
        "--- a/one.rs\n",
        "+++ b/one.rs\n",
        "@@ -1 +1,2 @@\n",
        "-old\n",
        "+new\n",
        "+extra\n",
        "diff --git a/one.rs b/one.rs\n",
        "--- a/one.rs\n",
        "+++ b/one.rs\n",
        "@@ -1 +1,3 @@\n",
        "-old\n",
        "+new\n",
        "+extra\n",
        "+third\n",
    );
    let mut transcript = Transcript::default();
    let mut row = item(1, "diff", "");
    row.diff = Some(DiffCard {
        files: vec![DiffFile { path: "one.rs".into(), kind: DiffFileKind::Update }; 2],
        additions: Some(5),
        deletions: Some(2),
        incomplete: false,
        failed: false,
        patch: patch.into(),
    });
    transcript.push(row);
    transcript.set_item_turn("1", "a");
    transcript.push(item(2, "assistant", "done"));
    transcript.set_item_turn("2", "a");
    transcript.complete_turn_group("a", "2");
    let answer = transcript.get(1).unwrap();
    assert_eq!(answer.turn_files.len(), 1);
    assert_eq!(answer.turn_files[0].counts, Some((5, 2)));
    assert_eq!(answer.turn_file_totals, Some((5, 2)));
}

#[test]
fn turn_file_counts_require_one_complete_parseable_change() {
    use super::super::{DiffCard, DiffFile, DiffFileKind};
    let patch = "diff --git a/one.rs b/one.rs\n--- a/one.rs\n+++ b/one.rs\n@@ -1 +1,2 @@\n-old\n+new\n+extra\n";
    let mut transcript = Transcript::default();
    for (id, path, incomplete) in [(1, "one.rs", false), (2, "two.rs", true)] {
        let mut row = item(id, "diff", "");
        row.diff = Some(DiffCard {
            files: vec![DiffFile { path: path.into(), kind: DiffFileKind::Update }],
            additions: None,
            deletions: None,
            incomplete,
            failed: false,
            patch: patch.into(),
        });
        transcript.push(row);
        transcript.set_item_turn(&id.to_string(), "a");
    }
    transcript.push(item(3, "assistant", "done"));
    transcript.set_item_turn("3", "a");
    transcript.complete_turn_group("a", "3");
    let files = &transcript.get(2).unwrap().turn_files;
    assert_eq!(files[0].counts, Some((2, 1)));
    assert_eq!(files[1].counts, None);
    assert_eq!(transcript.get(2).unwrap().turn_file_totals, None);
    assert!(transcript.get(2).unwrap().turn_files_incomplete);
    transcript.remove("2");
    transcript.complete_turn_group("a", "3");
    assert_eq!(transcript.get(1).unwrap().turn_file_totals, Some((2, 1)));
    assert!(!transcript.get(1).unwrap().turn_files_incomplete);
}

#[test]
fn a_shortened_diff_keeps_the_counts_its_producer_reported() {
    use super::super::{DiffCard, DiffFile, DiffFileKind};
    let edit = |paths: &[&str], additions: Option<u64>, deletions: Option<u64>| DiffCard {
        files: paths
            .iter()
            .map(|path| DiffFile {
                path: (*path).to_owned(),
                kind: DiffFileKind::Update,
            })
            .collect(),
        additions,
        deletions,
        incomplete: true,
        failed: false,
        patch: String::new(),
    };
    let mut transcript = Transcript::default();
    for (index, diff) in [
        edit(&["one.rs"], Some(40), Some(7)),
        edit(&["one.rs"], Some(3), Some(0)),
        // Totals of several files belong to none of them.
        edit(&["two.rs", "three.rs"], Some(9), Some(9)),
        edit(&["four.rs"], Some(5), Some(1)),
        // One edit without counts makes the sum unknown.
        edit(&["four.rs"], None, None),
    ]
    .into_iter()
    .enumerate()
    {
        let mut row = item(index, "diff", "");
        row.diff = Some(diff);
        transcript.push(row);
        transcript.set_item_turn(&index.to_string(), "a");
    }
    transcript.push(item(9, "assistant", "done"));
    transcript.set_item_turn("9", "a");
    transcript.complete_turn_group("a", "9");
    let answer = transcript.items().last().unwrap();
    let counts: Vec<_> = answer
        .turn_files
        .iter()
        .map(|file| (file.file.path.as_str(), file.counts))
        .collect();
    assert_eq!(
        counts,
        [
            ("one.rs", Some((43, 7))),
            ("two.rs", None),
            ("three.rs", None),
            ("four.rs", None)
        ]
    );
    assert!(answer.turn_files_incomplete);
    assert_eq!(answer.turn_file_totals, None);
}

#[test]
fn turn_file_pages_reach_all_paths_and_return_to_preview() {
    use super::super::{DiffFile, DiffFileKind, TurnFile};
    let mut transcript = Transcript::default();
    let mut final_item = item(1, "assistant", "done");
    final_item.turn_files = (0..120)
        .map(|index| TurnFile {
            file: DiffFile {
                path: format!("{index}.rs"),
                kind: DiffFileKind::Update,
            },
            counts: None,
        })
        .collect();
    transcript.push(final_item);
    for expected in [3, 53, 103, 0] {
        transcript.toggle_changed_files("1");
        assert_eq!(transcript.get(0).unwrap().changed_files_offset, expected);
    }
}

#[test]
fn completed_turn_groups_matching_work_around_final() {
    let mut transcript = Transcript::default();
    for (id, role, turn) in [
        (1, "assistant", "a"),
        (2, "tool", "b"),
        (3, "tool", "a"),
        (4, "assistant", "a"),
        (5, "tool", "a"),
    ] {
        transcript.push(item(id, role, "content"));
        transcript.set_item_turn(&id.to_string(), turn);
    }
    transcript.complete_turn_group("a", "4");
    assert!(transcript.get(0).unwrap().turn_group_head);
    assert!(!transcript.get(1).unwrap().turn_grouped);
    assert!(transcript.get(2).unwrap().turn_grouped);
    assert!(!transcript.get(3).unwrap().turn_grouped);
    assert!(transcript.get(4).unwrap().turn_grouped);
    transcript.set_turn_group_expanded("a", true);
    assert!(transcript.get(0).unwrap().turn_group_expanded);
    assert!(transcript.get(2).unwrap().turn_group_expanded);
    transcript.complete_turn_group("a", "4");
    assert!(transcript.get(0).unwrap().turn_group_expanded);
    assert!(transcript.get(2).unwrap().turn_group_expanded);
}

#[test]
fn completed_turn_preserves_visible_tool_disclosures_but_not_hidden_ones() {
    for (open_group, open_tool, close_group, expected) in [
        (false, false, false, false),
        (true, false, false, true),
        (true, true, false, true),
        (true, true, true, false),
    ] {
        let mut transcript = Transcript::default();
        for id in 1..=2 {
            transcript.push(item(id, "tool", "running"));
            transcript.set_item_turn(&id.to_string(), "turn");
        }
        if open_group {
            transcript.toggle_activity_group("1");
        }
        if open_tool {
            transcript.toggle_tool("2");
        }
        if close_group {
            transcript.toggle_activity_group("1");
        }
        transcript.push(item(3, "assistant", "done"));
        transcript.set_item_turn("3", "turn");
        transcript.complete_turn_group("turn", "3");
        assert_eq!(
            transcript.get(0).unwrap().turn_group_expanded,
            expected,
            "group={open_group}, tool={open_tool}, closed={close_group}"
        );
    }

    let mut transcript = Transcript::default();
    transcript.push(item(1, "tool", "running"));
    transcript.set_item_turn("1", "turn");
    transcript.toggle_tool("1");
    transcript.push(item(2, "assistant", "done"));
    transcript.set_item_turn("2", "turn");
    transcript.complete_turn_group("turn", "2");
    assert!(transcript.get(0).unwrap().turn_group_expanded);

    transcript.set_turn_group_expanded("turn", false);
    transcript.complete_turn_group("turn", "2");
    assert!(
        !transcript.get(0).unwrap().turn_group_expanded,
        "explicit parent collapse wins on repeated completion"
    );

    let mut transcript = Transcript::default();
    transcript.push(item(1, "tool", "other turn"));
    transcript.set_item_turn("1", "other");
    transcript.toggle_tool("1");
    transcript.push(item(2, "assistant", "separator"));
    transcript.push(item(3, "tool", "this turn"));
    transcript.set_item_turn("3", "turn");
    transcript.push(item(4, "assistant", "done"));
    transcript.set_item_turn("4", "turn");
    transcript.complete_turn_group("turn", "4");
    assert!(!transcript.get(2).unwrap().turn_group_expanded, "another turn's open tool must not affect this one");
}

#[test]
fn turn_final_prefers_reported_identity_then_newest_message() {
    let mut transcript = Transcript::default();
    for (id, role, turn) in [
        (1, "user", "a"),
        (2, "assistant", "a"),
        (3, "tool", "a"),
        (4, "assistant", "a"),
        (5, "assistant", "b"),
    ] {
        transcript.push(item(id, role, "content"));
        transcript.set_item_turn(&id.to_string(), turn);
    }
    assert_eq!(transcript.resolve_turn_final("a", Some("2")).as_deref(), Some("2"));
    assert_eq!(transcript.resolve_turn_final("a", None).as_deref(), Some("4"));
    assert_eq!(transcript.resolve_turn_final("a", Some("missing")).as_deref(), Some("4"));
    assert_eq!(transcript.resolve_turn_final("a", Some("5")).as_deref(), Some("4"));
    assert_eq!(transcript.resolve_turn_final("a", Some("1")).as_deref(), Some("4"));
    assert_eq!(transcript.resolve_turn_final("a", Some("3")).as_deref(), Some("4"));
    assert_eq!(transcript.resolve_turn_final("b", None).as_deref(), Some("5"));
    assert_eq!(transcript.resolve_turn_final("b", Some("4")).as_deref(), Some("5"));
}

#[test]
fn turn_final_without_assistant_row_resolves_to_nothing() {
    let mut transcript = Transcript::default();
    transcript.push(item(1, "user", "question"));
    transcript.set_item_turn("1", "a");
    transcript.push(item(2, "tool", "work"));
    transcript.set_item_turn("2", "a");
    assert_eq!(transcript.resolve_turn_final("a", None), None);
    assert_eq!(transcript.resolve_turn_final("a", Some("2")), None);
    assert_eq!(transcript.resolve_turn_final("missing-turn", None), None);
}

#[test]
fn missing_or_foreign_final_identity_does_not_hide_work() {
    let mut transcript = Transcript::default();
    transcript.push(item(1, "tool", "work"));
    transcript.set_item_turn("1", "turn-a");
    transcript.push(item(2, "assistant", "other answer"));
    transcript.set_item_turn("2", "turn-b");
    transcript.complete_turn_group("turn-a", "missing");
    transcript.complete_turn_group("turn-a", "2");
    assert!(!transcript.get(0).unwrap().turn_grouped);
    assert!(!transcript.get(1).unwrap().turn_grouped);
}

#[test]
fn removing_turn_group_head_promotes_remaining_work() {
    let mut transcript = Transcript::default();
    // Tool rows isolate head promotion from the prose auto-expansion rule;
    // only the final row is assistant prose.
    for id in 1..=3 {
        let role = if id == 3 { "assistant" } else { "tool" };
        transcript.push(item(id, role, "content"));
        transcript.set_item_turn(&id.to_string(), "turn");
    }
    transcript.complete_turn_group("turn", "3");
    transcript.remove("1");
    assert!(transcript.get(0).unwrap().turn_group_head);
    assert!(!transcript.get(0).unwrap().turn_group_expanded);
}

fn turn_with_diff(complete: bool) -> Transcript {
    use super::super::{DiffCard, DiffFile, DiffFileKind};
    let mut transcript = Transcript::default();
    transcript.push(item(1, "assistant", "working"));
    transcript.set_item_turn("1", "turn");
    for id in 2..=4 {
        let mut tool = item(id, "tool", "completed");
        tool.turn_id = Some("turn".into());
        transcript.push(tool);
    }
    let mut diff = item(5, "diff", "");
    diff.diff = Some(DiffCard {
        files: vec![DiffFile { path: "main.rs".into(), kind: DiffFileKind::Update }],
        additions: None,
        deletions: None,
        incomplete: !complete,
        failed: false,
        patch: "diff --git a/main.rs b/main.rs\n--- a/main.rs\n+++ b/main.rs\n@@ -1 +1,2 @@\n-old\n+new\n+extra\n"
            .into(),
    });
    transcript.push(diff);
    transcript.set_item_turn("5", "turn");
    transcript.push(item(6, "assistant", "done"));
    transcript.set_item_turn("6", "turn");
    transcript.complete_turn_group("turn", "6");
    transcript
}

#[test]
fn completed_turn_projects_work_summary_onto_the_head() {
    let mut transcript = turn_with_diff(true);
    let head = transcript.get(0).unwrap();
    assert!(head.turn_group_head);
    let work = head.turn_work.as_ref().expect("the head carries a work snapshot");
    assert_eq!(work.facts.other_tools, 3, "every tool row in the turn is a step");
    assert_eq!(work.elapsed, None, "elapsed lands after grouping");
    assert_eq!(work.change_totals, Some((2, 1)), "counts come from the final row's diff projection");

    transcript.set_completion_time("turn", "6", "10:15".into(), Some("23m 37s".into()));
    let work = transcript.get(0).unwrap().turn_work.as_ref().unwrap();
    assert_eq!(work.elapsed.as_deref(), Some("23m 37s"), "completion time refreshes the snapshot");
    assert_eq!(work.facts.other_tools, 3, "a later completion must not double-count steps");
}

#[test]
fn partial_turn_diff_leaves_change_counts_unset() {
    let transcript = turn_with_diff(false);
    let work = transcript.get(0).unwrap().turn_work.as_ref().unwrap();
    assert!(work.change_totals.is_none(), "partial diffs must not claim final line counts");
}

#[test]
fn archived_completion_and_files_refresh_the_work_snapshot() {
    let mut transcript = turn_with_diff(true);
    for index in [4, 5] {
        if let Some(row) = transcript.items.get_mut(index) {
            row.canonical_turn_id = Some("canonical-turn".into());
        }
    }
    if let Some(final_row) = transcript.items.get_mut(5) {
        final_row.archived_phase = Some("final_answer".into());
        final_row.canonical_item_id = Some("canonical-final".into());
    }
    transcript.set_archived_completion_time("6", "canonical-final", "10:15".into(), Some("1m 24s".into()));
    assert_eq!(
        transcript.get(0).unwrap().turn_work.as_ref().unwrap().elapsed.as_deref(),
        Some("1m 24s"),
        "restored elapsed refreshes the head"
    );

    // A late archive file update must refresh the same snapshot instead of
    // leaving the header on the older count.
    transcript.set_completion_time("turn", "6", "10:15".into(), None);
    assert_eq!(transcript.get(0).unwrap().turn_work.as_ref().unwrap().elapsed, None);
    transcript.restore_archived_turn_files("6", "canonical-final", "canonical-turn", true);
    let work = transcript.get(0).unwrap().turn_work.as_ref().unwrap();
    assert!(work.change_totals.is_none(), "an incomplete archive diff carries no totals");
}

#[test]
fn promoted_turn_head_inherits_the_work_snapshot() {
    let mut transcript = turn_with_diff(true);
    transcript.set_completion_time("turn", "6", "10:15".into(), Some("23m 37s".into()));
    transcript.remove("1");
    let head = transcript.get(0).unwrap();
    assert!(head.turn_group_head);
    let work = head.turn_work.as_ref().unwrap();
    assert_eq!(work.facts.other_tools, 3);
    assert_eq!(work.elapsed.as_deref(), Some("23m 37s"));
    assert_eq!(work.change_totals, Some((2, 1)));
}

#[test]
fn late_tool_append_and_removal_refresh_a_grouped_turn_summary() {
    let mut transcript = turn_with_diff(true);
    let mut late = item(7, "tool", "completed");
    late.turn_id = Some("turn".into());
    transcript.push(late);
    assert_eq!(
        transcript.get(0).unwrap().turn_work.as_ref().unwrap().facts.other_tools,
        4,
        "a late tool row is reflected in the grouped turn header"
    );
    transcript.remove("4");
    assert_eq!(
        transcript.get(0).unwrap().turn_work.as_ref().unwrap().facts.other_tools,
        3,
        "removing a grouped step cannot leave the header stale"
    );
}
