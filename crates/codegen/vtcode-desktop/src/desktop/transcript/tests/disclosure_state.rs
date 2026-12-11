//! Reader-owned disclosure state survives streaming re-projection.

use super::*;

#[test]
fn streaming_updates_keep_open_command_and_output_disclosures() {
    let mut transcript = Transcript::default();
    let mut first = item(1, "tool", "running");
    first.command = Some("echo one\necho two\necho three\necho four".into());
    transcript.push(first);
    transcript.toggle_tool("1");
    transcript.toggle_tool_command("1");
    transcript.toggle_tool_output("1");
    let _initial_layout = transcript.take_layout_changes();

    // A live status/output event re-projects the same id with fresh content.
    transcript.upsert(item(1, "tool", "running\n\nmore output"));

    let row = transcript.get(0).unwrap();
    assert!(row.expanded, "row disclosure survives");
    assert!(row.command_expanded, "the full command stays open while it streams");
    assert!(row.output_expanded, "the output view stays open while it streams");
    assert_eq!(row.text, "running\n\nmore output", "new content still lands");
}

#[test]
fn delayed_command_remeasures_an_already_open_row() {
    let mut transcript = Transcript::default();
    transcript.push(item(1, "tool", "running"));
    transcript.toggle_tool("1");
    let _initial_layout = transcript.take_layout_changes();

    let mut with_command = item(1, "tool", "running");
    with_command.command = Some("command".into());
    transcript.upsert(with_command);

    assert!(transcript.take_layout_changes().iter().any(|change| {
        matches!(change, super::super::TranscriptLayoutChange::RemeasureItems(range) if *range == (0..1))
    }));
    let mut same_command = item(1, "tool", "running");
    same_command.command = Some("command".into());
    transcript.upsert(same_command);
    assert!(transcript.take_layout_changes().is_empty(), "unchanged commands do not remeasure");
    transcript.toggle_tool("1");
    let _collapse_layout = transcript.take_layout_changes();
    let mut another_command = item(1, "tool", "running");
    another_command.command = Some("another command".into());
    transcript.upsert(another_command);
    assert!(transcript.take_layout_changes().is_empty(), "collapsed rows need no remeasurement");
}

#[test]
fn regrouping_preserves_an_open_single_tool() {
    let mut transcript = Transcript::default();
    transcript.push(item(2, "tool", "running"));
    transcript.toggle_tool("2");
    assert_eq!(transcript.prepend_prepared(vec![item(1, "tool", "completed")]), 1);
    assert_eq!(transcript.activity_group(1), Some(0..2));
    assert!(transcript.get(0).unwrap().activity_expanded);
    assert!(transcript.get(1).unwrap().expanded);

    let mut transcript = Transcript::default();
    transcript.push(item(1, "tool", "running"));
    transcript.push(item(2, "assistant", "commentary"));
    transcript.toggle_tool("1");
    transcript.upsert(item(2, "tool", "completed"));
    assert_eq!(transcript.activity_group(0), Some(0..2));
    assert!(transcript.get(0).unwrap().activity_expanded);
    assert!(transcript.get(0).unwrap().expanded);
}

#[test]
fn removing_a_separator_remeasures_both_merged_tool_groups() {
    let mut transcript = Transcript::default();
    for (id, role) in [
        (1, "tool"),
        (2, "tool"),
        (3, "user"),
        (4, "tool"),
        (5, "tool"),
        (6, "tool"),
    ] {
        transcript.push(item(id, role, "completed"));
    }

    transcript.toggle_activity_group("4");
    let _initial_layout = transcript.take_layout_changes();

    transcript.remove("3");

    assert_eq!(transcript.activity_group(4), Some(0..5));
    assert!(!transcript.get(4).unwrap().activity_expanded);
    assert!(
        transcript.take_layout_changes().iter().any(|change| {
            matches!(change, super::super::TranscriptLayoutChange::RemeasureItems(range) if *range == (0..5))
        }),
        "all previously visible members and the new group header must be remeasured"
    );
}

#[test]
fn activity_groups_do_not_bridge_distinct_known_turns() {
    let mut transcript = Transcript::default();
    for (id, turn) in [(1, Some("a")), (2, None), (3, Some("b")), (4, Some("b"))] {
        let mut row = item(id, "tool", "completed");
        row.turn_id = turn.map(Into::into);
        transcript.push(row);
    }
    assert_eq!(transcript.activity_group(0), Some(0..2));
    assert_eq!(transcript.activity_group(2), Some(2..4));
    assert_eq!(transcript.get(0).unwrap().activity_group_summary.total, 2);
    assert_eq!(transcript.get(2).unwrap().activity_group_summary.total, 2);
}

#[test]
fn late_turn_identity_splits_existing_group() {
    let mut transcript = Transcript::default();
    let mut first = item(1, "tool", "completed");
    first.turn_id = Some("a".into());
    transcript.push(first);
    transcript.push(item(2, "tool", "running"));
    transcript.toggle_activity_group("1");
    let _initial_layout = transcript.take_layout_changes();
    transcript.set_item_turn("2", "b");
    assert_eq!(transcript.activity_group(0), None);
    assert_eq!(transcript.activity_group(1), None);
    assert!(!transcript.take_layout_changes().is_empty(), "visible groups must be remeasured");
}

#[test]
fn identity_namespaces_are_compared_only_with_themselves() {
    let mut transcript = Transcript::default();
    for (id, transport, canonical) in [
        (1, Some("transport-a"), None),
        (2, None, Some("canonical-a")),
        (3, Some("transport-a"), Some("canonical-a")),
        (4, Some("transport-a"), Some("canonical-b")),
        (5, Some("transport-a"), Some("canonical-b")),
    ] {
        let mut row = item(id, "tool", "completed");
        row.turn_id = transport.map(Into::into);
        row.canonical_turn_id = canonical.map(Into::into);
        transcript.push(row);
    }
    assert_eq!(transcript.activity_group(1), Some(0..3));
    assert_eq!(transcript.activity_group(3), Some(3..5));
}

#[test]
fn metadata_only_upsert_repartitions_and_preserves_output() {
    let mut transcript = Transcript::default();
    let mut first = item(1, "tool", "completed");
    first.canonical_turn_id = Some("a".into());
    transcript.push(first);
    transcript.push(item(2, "tool", "running"));
    transcript.set_output("2", Some("captured".into()));
    let _initial_layout = transcript.take_layout_changes();
    let mut update = item(2, "tool", "running");
    update.canonical_turn_id = Some("b".into());
    transcript.upsert(update);
    let row = transcript.get(1).unwrap();
    assert_eq!(row.canonical_turn_id.as_deref(), Some("b"));
    assert_eq!(row.output.as_deref(), Some("captured"));
    assert_eq!(transcript.activity_group(1), None);
    assert!(!transcript.take_layout_changes().is_empty());
}

#[test]
fn prepend_retains_existing_disclosure_without_opening_a_different_turn() {
    let mut transcript = Transcript::default();
    for id in [3, 4] {
        let mut row = item(id, "tool", "completed");
        row.turn_id = Some("b".into());
        transcript.push(row);
    }
    transcript.toggle_activity_group("3");
    let mut first = item(1, "tool", "completed");
    first.turn_id = Some("a".into());
    let mut second = item(2, "tool", "completed");
    second.turn_id = Some("a".into());
    assert_eq!(transcript.prepend_prepared(vec![first, second]), 2);
    assert_eq!(transcript.activity_group(0), Some(0..2));
    assert_eq!(transcript.activity_group(2), Some(2..4));
    assert!(!transcript.get(0).unwrap().activity_expanded);
    assert!(transcript.get(2).unwrap().activity_expanded);
}

#[test]
fn evicting_the_only_known_head_repartitions_the_remaining_run() {
    let mut transcript = Transcript::default();
    let mut first = item(0, "tool", "completed");
    first.turn_id = Some("a".into());
    transcript.push(first);
    transcript.push(item(1, "tool", "completed"));
    for id in 2..MAX_TRANSCRIPT_ITEMS {
        let mut row = item(id, "tool", "completed");
        row.turn_id = Some("b".into());
        transcript.push(row);
    }
    let _initial_layout = transcript.take_layout_changes();
    let mut last = item(MAX_TRANSCRIPT_ITEMS, "tool", "running");
    last.turn_id = Some("b".into());
    transcript.push(last);
    assert_eq!(transcript.activity_group(0), Some(0..MAX_TRANSCRIPT_ITEMS));
    assert_eq!(usize::from(transcript.get(0).unwrap().activity_group_summary.total), MAX_TRANSCRIPT_ITEMS);
    assert_eq!(transcript.get(0).unwrap().activity_group_summary.running, 1);
    assert!(
        transcript
            .take_layout_changes()
            .iter()
            .any(|change| matches!(change, super::super::TranscriptLayoutChange::Remeasure))
    );
}

#[test]
fn removing_turn_anchor_repartitions_and_remeasures_the_whole_run() {
    let rows = [(1, Some("a")), (2, None), (3, Some("b")), (4, Some("b"))]
        .into_iter()
        .map(|(id, turn)| {
            let mut row = item(id, "tool", "completed");
            row.turn_id = turn.map(Into::into);
            row
        })
        .collect();
    let mut transcript = Transcript::default();
    transcript.replace_prepared(rows);
    assert_eq!(transcript.activity_group(0), Some(0..2));
    assert_eq!(transcript.activity_group(2), Some(2..4));
    let _initial_layout = transcript.take_layout_changes();
    transcript.remove("1");
    assert_eq!(transcript.activity_group(2), Some(0..3));
    assert!(transcript.take_layout_changes().iter().any(|change| {
        matches!(change, super::super::TranscriptLayoutChange::RemeasureItems(range) if *range == (0..3))
    }));
}

/// Command row stamped the way live/historical projection stamps it before push.
fn run_item(id: usize, text: &str) -> TranscriptItem {
    let mut row = item(id, "tool", text);
    row.activity_category = Some(ToolCategory::Run);
    row.command = Some("cargo check".into());
    row
}

fn read_item(id: usize, text: &str) -> TranscriptItem {
    let mut row = item(id, "tool", text);
    row.activity_category = Some(ToolCategory::Read);
    row
}

#[test]
fn singleton_command_row_is_grouped_from_birth() {
    let mut transcript = Transcript::default();
    transcript.push(run_item(1, "running"));

    let head = transcript.get(0).unwrap();
    assert!(head.activity_grouped, "a lone command row starts in group form");
    assert!(head.activity_group_head, "a lone command row owns its group header");
    assert!(!head.activity_expanded, "grouped-from-birth starts collapsed");
    assert_eq!(transcript.activity_group(0), Some(0..1));
    assert_eq!(head.activity_group_summary, super::super::ActivityGroupSummary { total: 1, running: 1, failed: 0 });
}

#[test]
fn singleton_non_command_row_stays_standalone() {
    let mut transcript = Transcript::default();
    transcript.push(read_item(1, "running"));

    assert!(!transcript.get(0).unwrap().activity_grouped, "a lone read keeps its standalone row");
    assert_eq!(transcript.activity_group(0), None);
}

#[test]
fn command_group_grows_without_revealing_or_hiding_a_head_flip() {
    let mut transcript = Transcript::default();
    transcript.push(run_item(1, "completed"));
    transcript.push(read_item(2, "running"));

    assert_eq!(transcript.activity_group(0), Some(0..2));
    assert_eq!(
        transcript.get(0).unwrap().activity_group_summary,
        super::super::ActivityGroupSummary { total: 2, running: 1, failed: 0 }
    );
    assert!(!transcript.get(0).unwrap().activity_expanded);
    assert!(!transcript.get(1).unwrap().activity_expanded);
}

#[test]
fn removal_to_singleton_keeps_command_grouped_but_releases_reads() {
    let mut commands = Transcript::default();
    commands.push(run_item(1, "completed"));
    commands.push(read_item(2, "completed"));
    commands.remove("2");
    assert_eq!(commands.activity_group(0), Some(0..1), "the surviving command stays grouped");
    assert!(commands.get(0).unwrap().activity_group_head);

    let mut reads = Transcript::default();
    reads.push(read_item(1, "completed"));
    reads.push(run_item(2, "completed"));
    reads.remove("2");
    assert_eq!(reads.activity_group(0), None, "the surviving read returns to a standalone row");
    assert!(!reads.get(0).unwrap().activity_grouped);
}

#[test]
fn reader_opened_singleton_command_stays_visible_when_group_forms() {
    let mut transcript = Transcript::default();
    transcript.push(run_item(1, "running"));
    transcript.toggle_tool("1");
    let _layout = transcript.take_layout_changes();

    transcript.push(read_item(2, "running"));
    assert_eq!(transcript.activity_group(0), Some(0..2));
    assert!(
        transcript.get(0).unwrap().activity_expanded,
        "a command the reader opened remains visible when its group forms"
    );

    // A rebuild (removal elsewhere) must not collapse it either.
    transcript.remove("2");
    assert_eq!(transcript.activity_group(0), Some(0..1));
    assert!(transcript.get(0).unwrap().activity_expanded, "rebuild preserves the reader's disclosure");
    assert!(transcript.get(0).unwrap().expanded, "the row's own disclosure also survives");
}

#[test]
fn activity_category_survives_follow_up_output_upserts() {
    let mut transcript = Transcript::default();
    let mut first = item(1, "tool", "in-progress\n\nmeta");
    first.activity_category = Some(ToolCategory::Read);
    transcript.push(first);
    assert_eq!(transcript.get(0).unwrap().activity_category, Some(ToolCategory::Read));
    // Follow-up output arrives as a fresh unclassified row for the same id.
    let mut output = item(1, "tool", "completed\n\nmeta");
    output.output = Some("done".into());
    transcript.upsert(output);
    assert_eq!(
        transcript.get(0).unwrap().activity_category,
        Some(ToolCategory::Read),
        "output upsert must not wipe the invocation's verb"
    );
    assert_eq!(transcript.get(0).unwrap().output.as_deref(), Some("done"));
}

#[test]
fn late_command_identity_groups_a_previously_standalone_row() {
    // First projection arrives without invocation details (an output delta
    // ahead of its arguments); the stamped re-projection must re-decide
    // birth grouping instead of carrying the standalone flags over.
    let mut transcript = Transcript::default();
    transcript.push(item(1, "tool", "running"));
    assert_eq!(transcript.activity_group(0), None);

    let mut update = item(1, "tool", "running\n\noutput");
    update.activity_category = Some(ToolCategory::Run);
    update.command = Some("cargo check".into());
    transcript.upsert(update);

    assert_eq!(transcript.activity_group(0), Some(0..1), "late-stamped command groups from its stamp on");
    let head = transcript.get(0).unwrap();
    assert!(head.activity_grouped && head.activity_group_head);

    // Asymmetric control: a late non-command identity stays standalone.
    let mut reads = Transcript::default();
    reads.push(item(1, "tool", "running"));
    let mut read_update = item(1, "tool", "running\n\noutput");
    read_update.activity_category = Some(ToolCategory::Read);
    reads.upsert(read_update);
    assert_eq!(reads.activity_group(0), None);
    assert!(!reads.get(0).unwrap().activity_grouped);
}
