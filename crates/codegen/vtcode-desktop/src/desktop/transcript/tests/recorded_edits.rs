use super::super::recorded::{MAX_CONVERSATION_PATCH_BYTES, RecordedEdits, RecordedScope};
use super::super::types::DiffCard;
use super::*;
use gpui_kit::component::diff::{DiffFile as PatchFile, DiffSide};

/// A one-line edit whose patch text is exactly `bytes` long.
fn patch(path: &str, bytes: usize) -> String {
    let head = format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+");
    format!("{head}{}\n", "x".repeat(bytes - head.len() - 1))
}

fn edit(id: &str, turn: &str, patch: String) -> TranscriptItem {
    let mut row = TranscriptItem::new(id.into(), "diff".into(), "Edit".into(), String::new());
    row.turn_id = Some(turn.to_owned().into());
    row.diff = Some(DiffCard {
        files: Vec::new(),
        additions: None,
        deletions: None,
        incomplete: false,
        failed: false,
        patch,
    });
    row
}

fn paths(edits: &RecordedEdits) -> Vec<String> {
    edits.files.iter().map(|file| file.path().to_string()).collect()
}

#[test]
fn failed_edits_are_left_out_and_missing_previews_are_reported() {
    let mut transcript = Transcript::default();
    let mut failed = edit("a", "one", patch("failed.rs", 100));
    failed.diff.as_mut().unwrap().failed = true;
    transcript.push(failed);
    assert!(!transcript.has_recorded_edits());
    let edits = transcript.recorded_edits(&RecordedScope::Conversation);
    assert!(edits.files.is_empty() && !edits.partial, "a failed edit changed nothing");

    transcript.push(edit("b", "one", patch("kept.rs", 100)));
    assert!(!transcript.recorded_edits(&RecordedScope::Conversation).partial);

    transcript.push(edit("c", "one", String::new()));
    let edits = transcript.recorded_edits(&RecordedScope::Conversation);
    assert_eq!(paths(&edits), ["kept.rs"]);
    assert!(edits.partial, "an edit without a patch is reported, not hidden");
}

#[test]
fn incomplete_previews_still_show_what_they_have() {
    let mut transcript = Transcript::default();
    let mut row = edit("a", "one", patch("cut.rs", 100));
    row.diff.as_mut().unwrap().incomplete = true;
    transcript.push(row);
    let edits = transcript.recorded_edits(&RecordedScope::Conversation);
    assert_eq!(paths(&edits), ["cut.rs"]);
    assert!(edits.partial);
}

#[test]
fn a_conversation_keeps_the_newest_patches_up_to_its_limit() {
    let limit = MAX_CONVERSATION_PATCH_BYTES;
    for (newest, expected, partial) in [
        (limit - 100, vec!["older.rs", "newest.rs"], false),
        (limit - 99, vec!["newest.rs"], true),
        (limit + 1, vec!["newest.rs"], true),
    ] {
        let mut transcript = Transcript::default();
        transcript.push(edit("a", "one", patch("older.rs", 100)));
        transcript.push(edit("b", "two", patch("newest.rs", newest)));
        let edits = transcript.recorded_edits(&RecordedScope::Conversation);
        assert_eq!(paths(&edits), expected, "newest patch of {newest} bytes");
        assert_eq!(edits.partial, partial, "newest patch of {newest} bytes");
    }
}

#[test]
fn a_restored_card_finds_its_turns_edits() {
    let mut transcript = Transcript::default();
    for (id, turn, path) in [("a", "canonical-one", "one.rs"), ("b", "canonical-two", "two.rs")] {
        let mut row = edit(id, turn, patch(path, 100));
        row.canonical_turn_id = Some(turn.into());
        transcript.push(row);
    }
    // An archived answer carries a synthetic turn id of its own.
    let mut answer = item(6, "assistant", "Done.");
    answer.turn_id = Some("archive-6".into());
    answer.archived_phase = Some("final_answer".into());
    answer.canonical_item_id = Some("canonical-final".into());
    transcript.push(answer);
    let scope = RecordedScope::Turn("6".into());
    assert!(transcript.recorded_edits(&scope).files.is_empty());

    transcript.restore_archived_turn_files("6", "canonical-final", "canonical-two", false);
    assert_eq!(paths(&transcript.recorded_edits(&scope)), ["two.rs"]);
}

#[test]
fn an_evicted_edit_makes_its_turn_and_the_conversation_partial() {
    let mut transcript = Transcript::default();
    transcript.push(edit("a", "one", patch("evicted.rs", 100)));
    transcript.push(edit("b", "one", patch("kept.rs", 100)));
    for id in 2..MAX_TRANSCRIPT_ITEMS {
        transcript.push(item(id, "assistant", "text"));
    }
    assert!(!transcript.recorded_edits(&RecordedScope::Conversation).partial, "exactly full");

    transcript.push(item(MAX_TRANSCRIPT_ITEMS, "assistant", "text"));
    let edits = transcript.recorded_edits(&RecordedScope::Conversation);
    assert_eq!(paths(&edits), ["kept.rs"]);
    assert!(edits.partial);

    // Only the turn that lost the edit is partial.
    let partial =
        |transcript: &Transcript, id: &str| transcript.recorded_edits(&RecordedScope::Turn(id.into())).partial;
    assert!(partial(&transcript, "b"));
    transcript.push(edit("c", "two", patch("later.rs", 100)));
    assert!(!partial(&transcript, "c"));

    transcript.clear();
    transcript.push(edit("c", "two", patch("fresh.rs", 100)));
    assert!(!transcript.recorded_edits(&RecordedScope::Conversation).partial);
}

/// First and last modified line, and the added and deleted counts, per file.
fn extents(patch: &str) -> Vec<(String, usize, usize, usize, usize)> {
    let mut transcript = Transcript::default();
    transcript.push(edit("a", "one", patch.to_owned()));
    let edits = transcript.recorded_edits(&RecordedScope::Conversation);
    let modified = |file: &PatchFile| {
        file.source_lines()
            .filter(|(position, _)| position.side() == DiffSide::Modified)
            .map(|(position, _)| position.line())
            .collect::<Vec<_>>()
    };
    edits
        .files
        .iter()
        .map(|file| {
            let lines = modified(file);
            let (first, last) = (lines[0], lines[lines.len() - 1]);
            (file.path().to_string(), first, last, file.additions(), file.deletions())
        })
        .collect()
}

#[test]
fn shortened_previews_keep_both_ends_at_their_own_lines() {
    let new_file = "--- a/new.rs\n+++ b/new.rs\n@@ -0,0 +1,300 @@\n+first\n... 297 lines omitted ...\n+near\n+last";
    // A second file of the same call follows the shortened one directly.
    let both = format!("{new_file}\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-old\n+new\n");
    assert_eq!(extents(&both), [("new.rs".into(), 1, 300, 3, 0), ("b.rs".into(), 1, 1, 1, 1)]);

    let one_hunk = "--- a/a.rs\n+++ b/a.rs\n@@ -10,200 +10,210 @@\n context\n-gone\n... 300 lines omitted ...\n\\ No newline at end of file\n+added\n end\n";
    assert_eq!(extents(one_hunk), [("a.rs".into(), 10, 219, 1, 1)]);

    let own_header = "--- a/a.rs\n+++ b/a.rs\n@@ -1,90 +1,90 @@\n-old\n+new\n... 170 lines omitted ...\n@@ -400,2 +400,2 @@\n-older\n+newer\n end\n";
    assert_eq!(extents(own_header), [("a.rs".into(), 1, 401, 2, 2)]);
}

#[test]
fn an_edited_line_that_mentions_a_gap_is_source() {
    let patch = "--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+... 5 lines omitted ...\n";
    assert_eq!(extents(patch), [("a.rs".into(), 1, 1, 1, 1)]);
}

#[test]
fn sections_of_one_file_combine_into_one_entry() {
    let edit_patch = |old: &str, new: &str| format!("--- a/same.rs\n+++ b/same.rs\n@@ -1 +1 @@\n-{old}\n+{new}\n");
    let mut transcript = Transcript::default();
    transcript.push(edit("a", "one", edit_patch("old", "new")));
    transcript.push(edit("b", "two", edit_patch("new", "old")));
    let edits = transcript.recorded_edits(&RecordedScope::Conversation);
    assert_eq!(paths(&edits), ["same.rs"]);
    assert_eq!((edits.files[0].additions(), edits.files[0].deletions()), (2, 2));
    assert_eq!(
        edits.files[0]
            .source_lines()
            .map(|(_, text)| text.to_string())
            .collect::<Vec<_>>(),
        ["old", "new", "new", "old"]
    );
}

#[test]
fn a_group_lists_only_the_edits_it_counts() {
    let mut transcript = Transcript::default();
    let call = |id: &str| TranscriptItem::new(id.into(), "tool".into(), "Apply patch".into(), "completed".into());
    let answer = |id: &str| TranscriptItem::new(id.into(), "assistant".into(), "Agent".into(), "Next.".into());
    for (call_id, path) in [
        ("a", "before.rs"),
        ("b", "first.rs"),
        ("c", "second.rs"),
        ("d", "after.rs"),
    ] {
        if call_id != "c" {
            transcript.push(answer(&format!("prose-{call_id}")));
        }
        transcript.push(call(call_id));
        let mut change = edit(&format!("{call_id}:changes"), "one", patch(path, 100));
        change.change_covered = true;
        transcript.push(change);
    }
    let edits = transcript.recorded_edits(&RecordedScope::Group("b".into()));
    assert_eq!(paths(&edits), ["first.rs", "second.rs"]);
    assert!(
        transcript
            .recorded_edits(&RecordedScope::Group("missing".into()))
            .files
            .is_empty()
    );
}
