//! Facts behind the activity and turn headers, read from transcript rows.
//!
//! Groups and finished turns share this collector, and `vtcode-commons` owns
//! the wording. Files come from the change recorded with each edit, so several
//! edits of one file count once.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use vtcode_commons::activity_summary::{ActivityFacts, FileTally, is_test_command};
use vtcode_commons::tool_headlines::strip_mcp_prefix;

use super::{ActivityState, DiffCard, DiffFileKind, ToolCategory, Transcript, TranscriptItem};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct ActivityDigest {
    pub facts: ActivityFacts,
    /// Added and deleted lines over every edit. `None` when nothing changed
    /// or one edit has no counts.
    pub change_totals: Option<(u64, u64)>,
}

/// Digests of the groups on screen, valid for one transcript revision.
#[derive(Default)]
pub(in crate::desktop) struct ActivityDigestCache {
    revision: u64,
    groups: HashMap<usize, Rc<ActivityDigest>>,
}

impl ActivityDigestCache {
    pub(in crate::desktop) fn group(&mut self, transcript: &Transcript, group: Range<usize>) -> Rc<ActivityDigest> {
        if self.revision != transcript.revision() {
            self.clear();
            self.revision = transcript.revision();
        }
        Rc::clone(
            self.groups
                .entry(group.start)
                .or_insert_with(|| Rc::new(transcript.group_digest(group))),
        )
    }

    pub(in crate::desktop) fn clear(&mut self) {
        self.groups.clear();
    }
}

impl Transcript {
    pub(super) fn group_digest(&self, group: Range<usize>) -> ActivityDigest {
        self.digest(self.items.range(group))
    }

    pub(super) fn digest<'a>(&'a self, rows: impl Iterator<Item = &'a TranscriptItem>) -> ActivityDigest {
        let mut collector = Collector::default();
        for row in rows {
            if row.is_tool() {
                collector.add_tool(row, self.recorded_change(&row.id));
            } else if let Some(diff) = row.diff.as_ref() {
                // The call that made the change reports it.
                let has_call = row
                    .id
                    .strip_suffix(":changes")
                    .and_then(|call| self.row_by_id(call))
                    .is_some_and(TranscriptItem::is_tool);
                if !has_call && !diff.failed {
                    collector.add_change(diff, None);
                }
            } else if row.is_compaction || row.notice_stack.iter().any(|notice| notice.is_compaction) {
                collector.facts.compactions += 1;
            }
        }
        collector.finish()
    }

    fn recorded_change(&self, call: &str) -> Option<&DiffCard> {
        self.row_by_id(&format!("{call}:changes"))?
            .diff
            .as_ref()
            .filter(|diff| !diff.failed)
    }

    /// Indexed lookup only. Most calls have no change, and `position_by_id`
    /// would scan every row for each of them.
    fn row_by_id(&self, id: &str) -> Option<&TranscriptItem> {
        self.items.get(*self.index_by_id.get(id)?).filter(|row| row.id == id)
    }
}

#[derive(Default)]
struct Collector<'a> {
    facts: ActivityFacts,
    changed: HashMap<&'a str, DiffFileKind>,
    /// Edits whose change was not recorded, by path or row id, with the name.
    unrecorded: HashMap<&'a str, Option<String>>,
    read: HashSet<&'a str>,
    editing: HashMap<&'a str, Option<String>>,
    reading: HashSet<&'a str>,
    lines: (u64, u64),
    unknown_lines: bool,
}

impl<'a> Collector<'a> {
    fn add_tool(&mut self, row: &'a TranscriptItem, change: Option<&'a DiffCard>) {
        let state = ActivityState::from_status(row.text.lines().next().unwrap_or_default());
        if state == ActivityState::Running {
            self.add_live(row);
            return;
        }
        let is_command = row.is_command_run_row();
        if is_command {
            self.facts.commands += 1;
        }
        if let Some(change) = change {
            self.add_change(change, row.edit_totals.map(|totals| (totals.additions, totals.deletions)));
        }
        let failed = state == ActivityState::Failed && !row.is_empty_search();
        if row.command.as_deref().is_some_and(is_test_command) && state != ActivityState::Interrupted {
            // The run that failed last is reported by name, not by count.
            self.facts.failed += usize::from(std::mem::replace(&mut self.facts.tests_failed, failed));
        } else {
            self.facts.failed += usize::from(failed);
        }
        self.facts.interrupted += usize::from(state == ActivityState::Interrupted);
        if is_command || failed || state == ActivityState::Interrupted {
            return;
        }
        match row.activity_category {
            Some(ToolCategory::Edit) if change.is_some() => {}
            Some(ToolCategory::Edit) => {
                let _known = self.unrecorded.insert(edit_key(row), edited_name(row));
                match row.edit_totals {
                    Some(totals) => self.add_lines((totals.additions, totals.deletions)),
                    None => self.unknown_lines = true,
                }
            }
            Some(ToolCategory::Read) => match read_key(row) {
                Some(file) => {
                    let _new = self.read.insert(file);
                }
                None => self.facts.other_tools += 1,
            },
            Some(ToolCategory::Search) => self.facts.searches += 1,
            Some(ToolCategory::Tracker) => self.facts.task_updates += 1,
            Some(ToolCategory::Run | ToolCategory::Other) | None => self.facts.other_tools += 1,
        }
    }

    fn add_live(&mut self, row: &'a TranscriptItem) {
        let live = &mut self.facts.live;
        if row.awaiting_approval {
            live.awaiting_approval += 1;
        } else if row.is_command_run_row() {
            live.commands += 1;
        } else {
            match (row.activity_category, read_key(row)) {
                (Some(ToolCategory::Edit), _) => {
                    let _known = self.editing.insert(edit_key(row), edited_name(row));
                }
                (Some(ToolCategory::Read), Some(file)) => {
                    let _new = self.reading.insert(file);
                }
                (Some(ToolCategory::Search), _) => live.searches += 1,
                _ => live.other_tools += 1,
            }
        }
    }

    fn add_change(&mut self, change: &'a DiffCard, stamped: Option<(u64, u64)>) {
        for file in &change.files {
            let _fate = self
                .changed
                .entry(file.path.as_str())
                .and_modify(|fate| {
                    *fate = match (*fate, file.kind) {
                        (_, DiffFileKind::Delete) => DiffFileKind::Delete,
                        // Edits after the creation still leave a new file.
                        (DiffFileKind::Add, _) => DiffFileKind::Add,
                        _ => DiffFileKind::Update,
                    };
                })
                .or_insert(file.kind);
        }
        match change.additions.zip(change.deletions).or(stamped) {
            Some(lines) => self.add_lines(lines),
            None => self.unknown_lines = true,
        }
    }

    fn add_lines(&mut self, (added, deleted): (u64, u64)) {
        self.lines = (self.lines.0.saturating_add(added), self.lines.1.saturating_add(deleted));
    }

    fn finish(self) -> ActivityDigest {
        let Self { mut facts, changed, mut unrecorded, .. } = self;
        let touched = !changed.is_empty() || !unrecorded.is_empty();
        for (path, fate) in changed {
            // An edit of the same file without a change adds nothing to it.
            let _same_file = unrecorded.remove(path);
            match fate {
                DiffFileKind::Add => facts.created += 1,
                DiffFileKind::Delete => facts.deleted += 1,
                DiffFileKind::Update => {
                    let _new = unrecorded.insert(path, Some(file_name(path)));
                }
            }
        }
        facts.edited = tally(unrecorded.into_values());
        facts.read = tally(self.read.into_iter().map(|path| Some(file_name(path))));
        facts.live.editing = tally(self.editing.into_values());
        facts.live.reading = tally(self.reading.into_iter().map(|path| Some(file_name(path))));
        ActivityDigest {
            facts,
            change_totals: (touched && !self.unknown_lines).then_some(self.lines),
        }
    }
}

fn tally(names: impl ExactSizeIterator<Item = Option<String>>) -> FileTally {
    let count = names.len();
    FileTally {
        count,
        sole_name: names.last().flatten().filter(|_| count == 1),
    }
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

/// Identity of the file an edit row changed, or the row when no file is known.
fn edit_key(row: &TranscriptItem) -> &str {
    row.edit_path.as_deref().or(row.edit_target.as_deref()).unwrap_or(&row.id)
}

/// File an edit row's title names, without its line counts.
fn edited_name(row: &TranscriptItem) -> Option<String> {
    let name = row.title.strip_prefix("Edited ")?;
    let name = row
        .edit_totals
        .and_then(|totals| {
            name.strip_suffix(&Transcript::title_with_edit_stats("", totals.additions, totals.deletions))
        })
        .unwrap_or(name);
    Some(name.to_owned())
}

/// Identity of the file a read row opened. A file outside the workspace has no
/// recorded path, so its title stands in. `None` when it read something else.
fn read_key(row: &TranscriptItem) -> Option<&str> {
    row.read_path.as_deref().or_else(|| {
        let reads_files = row
            .tool_name
            .as_deref()
            .is_none_or(|name| matches!(strip_mcp_prefix(name), "read_file" | "file_operation_internal"));
        reads_files.then_some(row.title.as_str())
    })
}
