//! Applied edits stay inside their activity group, and the group reports files
//! and outcomes instead of calls.

use super::super::{DiffCard, DiffFile, DiffFileKind};
use super::*;

fn change(call: &str, files: &[(&str, DiffFileKind)], totals: Option<(u64, u64)>) -> TranscriptItem {
    let mut row = TranscriptItem::new(format!("{call}:changes"), "diff".into(), "Changes".into(), String::new());
    row.diff = Some(DiffCard {
        files: files
            .iter()
            .map(|(path, kind)| DiffFile { path: (*path).into(), kind: *kind })
            .collect(),
        additions: totals.map(|(added, _)| added),
        deletions: totals.map(|(_, deleted)| deleted),
        incomplete: false,
        failed: false,
        patch: String::new(),
    });
    row
}

fn tool(id: &str, category: ToolCategory, status: &str) -> TranscriptItem {
    let mut row = TranscriptItem::new(id.into(), "tool".into(), format!("Tool {id}").into(), status.into());
    row.activity_category = Some(category);
    row
}

fn run(id: &str, command: &str, status: &str) -> TranscriptItem {
    let mut row = tool(id, ToolCategory::Run, status);
    row.command = Some(command.into());
    row
}

/// Push an edit the way live events do: the change lands visible, then links.
fn push_edit(transcript: &mut Transcript, id: &str, path: &str, kind: DiffFileKind, totals: (u64, u64)) {
    transcript.push(tool(id, ToolCategory::Edit, "completed"));
    transcript.push(change(id, &[(path, kind)], Some(totals)));
    transcript.set_change_linked(&format!("{id}:changes"), true, false);
}

fn group_sentence(transcript: &Transcript, index: usize) -> String {
    let range = transcript.activity_group(index).expect("the row is grouped");
    transcript.group_digest(range).facts.sentence().unwrap_or_default()
}

#[test]
fn an_applied_edit_does_not_split_its_group() {
    let mut transcript = Transcript::default();
    push_edit(&mut transcript, "a", "src/a.rs", DiffFileKind::Update, (3, 1));
    push_edit(&mut transcript, "b", "src/b.rs", DiffFileKind::Update, (2, 0));
    transcript.push(run("c", "ls", "completed"));
    assert_eq!(transcript.activity_group(0), Some(0..5));
    assert_eq!(transcript.activity_group(4), Some(0..5));
    let head = transcript.get(0).unwrap();
    assert_eq!((head.activity_group_summary.total, head.activity_group_summary.span), (3, 5));
    assert_eq!(group_sentence(&transcript, 0), "Edited 2 files, ran a command");
    assert_eq!(transcript.group_digest(0..5).change_totals, Some((5, 1)));
}

#[test]
fn only_a_failed_change_splits_the_group() {
    for failed in [true, false] {
        let mut transcript = Transcript::default();
        push_edit(&mut transcript, "a", "a.rs", DiffFileKind::Update, (1, 1));
        transcript.push(run("b", "ls", "completed"));
        assert_eq!(transcript.activity_group(2), Some(0..3));

        let mut worse = change("a", &[("a.rs", DiffFileKind::Update)], None);
        if let Some(diff) = worse.diff.as_mut() {
            diff.failed = failed;
            diff.incomplete = !failed;
        }
        transcript.upsert(worse);
        transcript.push(run("c", "ls", "completed"));
        if failed {
            assert_eq!(transcript.activity_group(0), None, "the visible card ends the run");
            assert_eq!(transcript.activity_group(3), Some(2..4), "the run after the card keeps growing");
        } else {
            assert_eq!(transcript.activity_group(0), Some(0..4), "a shortened preview needs no card");
        }
    }
}

#[test]
fn an_unlinked_change_splits_until_it_is_linked() {
    let mut transcript = Transcript::default();
    transcript.push(tool("a", ToolCategory::Edit, "completed"));
    transcript.push(change("a", &[("a.rs", DiffFileKind::Update)], None));
    transcript.push(run("b", "ls", "completed"));
    assert_eq!(transcript.activity_group(0), None);
    transcript.set_change_linked("a:changes", true, false);
    assert_eq!(transcript.activity_group(0), Some(0..3));
    transcript.set_change_linked("a:changes", false, false);
    assert_eq!(transcript.activity_group(0), None);
}

#[test]
fn an_open_group_stays_open_while_edits_join() {
    let mut transcript = Transcript::default();
    transcript.push(run("a", "ls", "completed"));
    transcript.toggle_activity_group("a");
    push_edit(&mut transcript, "b", "b.rs", DiffFileKind::Update, (1, 0));
    transcript.push(run("c", "ls", "completed"));
    assert_eq!(transcript.activity_group(3), Some(0..4));
    assert!(transcript.items().all(|row| row.activity_expanded));
    transcript.toggle_activity_group("c");
    assert!(transcript.items().all(|row| !row.activity_expanded));
}

#[test]
fn a_turn_boundary_still_ends_the_group() {
    let mut transcript = Transcript::default();
    push_edit(&mut transcript, "a", "a.rs", DiffFileKind::Update, (1, 0));
    transcript.set_item_turn("a", "one");
    let mut next = run("b", "ls", "completed");
    next.turn_id = Some("two".into());
    transcript.push(next);
    assert_eq!(transcript.activity_group(0), None);
    assert_eq!(transcript.activity_group(2), Some(2..3));
}

#[test]
fn removal_and_prepend_keep_hidden_changes_inside() {
    let mut transcript = Transcript::default();
    push_edit(&mut transcript, "b", "b.rs", DiffFileKind::Update, (1, 0));
    transcript.push(run("c", "ls", "completed"));
    transcript.toggle_activity_group("b");
    assert_eq!(transcript.prepend_prepared(vec![run("a", "ls", "completed")]), 1);
    assert_eq!(transcript.activity_group(0), Some(0..4));
    assert!(transcript.get(0).unwrap().activity_expanded);
    transcript.remove("b");
    assert_eq!(transcript.activity_group(0), Some(0..3));
    assert_eq!(transcript.get(0).unwrap().activity_group_summary.total, 2);
}

#[test]
fn evicting_an_edit_leaves_a_valid_group() {
    let mut transcript = Transcript::default();
    push_edit(&mut transcript, "edit", "a.rs", DiffFileKind::Update, (1, 0));
    for id in 2..MAX_TRANSCRIPT_ITEMS {
        transcript.push(run(&id.to_string(), "ls", "completed"));
    }
    assert_eq!(transcript.activity_group(0), Some(0..MAX_TRANSCRIPT_ITEMS));
    transcript.push(run("next", "ls", "completed"));
    // The orphaned change leads the list now; the group starts after it.
    assert_eq!(transcript.get(0).unwrap().id, "edit:changes");
    assert_eq!(transcript.activity_group(1), Some(1..MAX_TRANSCRIPT_ITEMS));
    transcript.push(run("last", "ls", "completed"));
    assert_eq!(transcript.activity_group(0), Some(0..MAX_TRANSCRIPT_ITEMS));
}

#[test]
fn files_count_once_under_what_became_of_them() {
    let mut transcript = Transcript::default();
    push_edit(&mut transcript, "a", "src/new.rs", DiffFileKind::Add, (10, 0));
    push_edit(&mut transcript, "b", "src/new.rs", DiffFileKind::Update, (1, 2));
    push_edit(&mut transcript, "c", "src/main.rs", DiffFileKind::Update, (4, 0));
    push_edit(&mut transcript, "d", "src/main.rs", DiffFileKind::Update, (1, 1));
    push_edit(&mut transcript, "e", "src/old.rs", DiffFileKind::Delete, (0, 7));
    assert_eq!(group_sentence(&transcript, 0), "Edited main.rs, created a file, deleted a file");
    let range = transcript.activity_group(0).unwrap();
    assert_eq!(transcript.group_digest(range).change_totals, Some((16, 10)));
}

#[test]
fn failed_edits_and_unknown_counts_make_no_claims() {
    let mut transcript = Transcript::default();
    push_edit(&mut transcript, "a", "a.rs", DiffFileKind::Update, (3, 1));
    transcript.push(tool("b", ToolCategory::Edit, "failed"));
    assert_eq!(group_sentence(&transcript, 0), "Edited a.rs, 1 failed");
    assert_eq!(transcript.group_digest(0..3).change_totals, Some((3, 1)), "a failed edit changed nothing");

    transcript.push(tool("c", ToolCategory::Edit, "completed"));
    transcript.push(change("c", &[("c.rs", DiffFileKind::Update)], None));
    transcript.set_change_linked("c:changes", true, false);
    transcript.push(run("d", "ls", "completed"));
    assert_eq!(group_sentence(&transcript, 0), "Edited 2 files, ran a command, 1 failed");
    assert_eq!(transcript.group_digest(0..6).change_totals, None, "one unknown count hides the total");
}

#[test]
fn the_newest_test_run_decides_whether_tests_failed() {
    let mut transcript = Transcript::default();
    transcript.push(run("a", "cargo test", "failed (exit 101)"));
    transcript.push(run("b", "make", "failed (exit 2)"));
    let digest = transcript.group_digest(0..2);
    assert!(digest.facts.tests_failed);
    assert_eq!(digest.facts.sentence().as_deref(), Some("Ran 2 commands, 1 failed"), "the test run is not repeated");
    transcript.push(run("c", "cargo test", "completed"));
    let digest = transcript.group_digest(0..3);
    assert!(!digest.facts.tests_failed);
    assert_eq!(digest.facts.sentence().as_deref(), Some("Ran 3 commands, 2 failed"));
}

#[test]
fn a_search_without_matches_is_not_a_failure() {
    let mut transcript = Transcript::default();
    transcript.push(run("a", "rg TODO", "failed (exit 1)"));
    transcript.push(run("b", "rg '('", "failed (exit 2)"));
    assert!(transcript.get(0).unwrap().is_empty_search());
    assert!(!transcript.get(1).unwrap().is_empty_search());
    assert_eq!(group_sentence(&transcript, 0), "Ran 2 commands, 1 failed");
}

#[test]
fn live_calls_lead_and_name_what_they_touch() {
    let mut transcript = Transcript::default();
    push_edit(&mut transcript, "a", "a.rs", DiffFileKind::Update, (1, 0));
    let mut editing = tool("b", ToolCategory::Edit, "in progress");
    editing.title = "Edited b.rs".into();
    transcript.push(editing);
    assert_eq!(group_sentence(&transcript, 0), "Editing b.rs, edited a.rs");
    let mut waiting = run("c", "make", "in progress");
    waiting.awaiting_approval = true;
    transcript.push(waiting);
    assert_eq!(group_sentence(&transcript, 0), "Editing b.rs, waiting for approval, edited a.rs");
}

#[test]
fn reads_count_files_and_other_reads_count_as_tools() {
    let mut transcript = Transcript::default();
    for (id, path) in [("a", Some("src/lib.rs")), ("b", Some("src/lib.rs")), ("c", None)] {
        let mut row = tool(id, ToolCategory::Read, "completed");
        row.read_path = path.map(Into::into);
        row.tool_name = Some(if path.is_some() { "read_file" } else { "web_fetch" }.into());
        transcript.push(row);
    }
    assert_eq!(group_sentence(&transcript, 0), "Read a file, used a tool");
    transcript.remove("c");
    assert_eq!(group_sentence(&transcript, 0), "Read lib.rs");
}

#[test]
fn a_finished_turn_reports_its_facts_and_a_folded_compaction() {
    let mut transcript = Transcript::default();
    push_edit(&mut transcript, "a", "a.rs", DiffFileKind::Update, (1, 0));
    transcript.set_item_turn("a", "turn");
    transcript.set_item_turn("a:changes", "turn");
    for (id, compaction) in [("reset", false), ("compact", true)] {
        let mut notice =
            TranscriptItem::notice(id.into(), "Notice".into(), "body".into(), super::super::NoticeSeverity::Info);
        notice.turn_id = Some("turn".into());
        notice.is_compaction = compaction;
        transcript.push(notice);
    }
    assert_eq!(transcript.len(), 3, "the second notice folds into the first");
    transcript.push(TranscriptItem::new("final".into(), "assistant".into(), "Agent".into(), "Done".into()));
    transcript.set_item_turn("final", "turn");
    transcript.complete_turn_group("turn", "final");
    let work = transcript.get(0).unwrap().turn_work.as_ref().unwrap();
    assert_eq!(work.facts.sentence().as_deref(), Some("Edited a.rs, compacted the session"));
}

#[test]
fn titles_follow_the_state_of_their_call() {
    use super::super::title_in_state;
    for (title, state, expected) in [
        ("Ran cargo test", ActivityState::Running, "Running cargo test"),
        ("Ran cargo test", ActivityState::Completed, "Ran cargo test"),
        ("Ran cargo test", ActivityState::Failed, "Ran cargo test"),
        ("Edited main.rs +3 -1", ActivityState::Running, "Editing main.rs +3 -1"),
        ("Edited main.rs", ActivityState::Failed, "Edit main.rs"),
        ("Edited main.rs", ActivityState::Interrupted, "Edit main.rs"),
        ("cargo check", ActivityState::Running, "cargo check"),
    ] {
        assert_eq!(title_in_state(title, state, false), expected, "{title:?} {state:?}");
    }
    assert_eq!(title_in_state("Ran cargo test", ActivityState::Running, true), "Run cargo test");
}

#[test]
fn a_digest_is_reused_until_the_transcript_changes() {
    let mut transcript = Transcript::default();
    let mut cache = super::super::ActivityDigestCache::default();
    transcript.push(run("a", "ls", "in progress"));
    let live = cache.group(&transcript, 0..1);
    assert!(std::rc::Rc::ptr_eq(&live, &cache.group(&transcript, 0..1)));
    transcript.upsert(run("a", "ls", "completed"));
    assert_eq!(cache.group(&transcript, 0..1).facts.sentence().as_deref(), Some("Ran a command"));
}

#[test]
fn a_command_that_outlives_its_call_runs_in_background() {
    let mut transcript = Transcript::default();
    let mut server = run("server", "npm run dev", "in progress");
    server.output_item_id = Some(format!("server{}", vtcode_exec_events::EXEC_SESSION_OUTPUT_ITEM_SUFFIX));
    transcript.push(server);
    transcript.push(run("list", "ls", "completed"));
    assert_eq!(group_sentence(&transcript, 0), "Running a command in background, ran a command");
}
