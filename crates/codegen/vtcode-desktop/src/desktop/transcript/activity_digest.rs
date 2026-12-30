//! Facts behind the activity and turn headers, read from transcript rows.
//!
//! Groups and finished turns share this projection; `vtcode-commons` counts the
//! calls and owns the wording. Files come from the change recorded with each edit, so several
//! edits of one file count once.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use vtcode_commons::activity_summary::{
    ActivityCollector, ActivityFacts, CallActivity, CallOutcome, FileFate, NamedEdit, ToolCategory,
};
use vtcode_commons::tool_headlines::strip_mcp_prefix;

use super::{ActivityState, DiffCard, DiffFileKind, Transcript, TranscriptItem};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct ActivityDigest {
    pub facts: ActivityFacts,
    /// Added and deleted lines over every edit. `None` when nothing changed
    /// or one edit has no counts.
    pub change_totals: Option<(u64, u64)>,
    /// A command in the group could move to the background.
    pub foreground_command: bool,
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
        let mut calls = ActivityCollector::default();
        let mut foreground_command = false;
        for row in rows {
            foreground_command |= row.runs_in_foreground();
            if row.is_tool() {
                add_tool(&mut calls, row, self.recorded_change(&row.id));
            } else if row.diff.is_some() {
                if let Some(diff) = self.change_without_call(row) {
                    add_change(&mut calls, diff, None);
                }
            } else if row.is_compaction || row.notice_stack.iter().any(|notice| notice.is_compaction) {
                calls.compacted();
            }
        }
        ActivityDigest {
            facts: calls.facts(),
            change_totals: calls.change_totals(),
            foreground_command,
        }
    }

    /// The applied change of a row that no call reports.
    fn change_without_call<'a>(&self, row: &'a TranscriptItem) -> Option<&'a DiffCard> {
        let has_call = row
            .id
            .strip_suffix(":changes")
            .and_then(|call| self.row_by_id(call))
            .is_some_and(TranscriptItem::is_tool);
        row.diff.as_ref().filter(|diff| !has_call && !diff.failed)
    }

    /// The changes that the header of `group` counts.
    pub(super) fn group_changes(&self, group: Range<usize>) -> impl Iterator<Item = &DiffCard> {
        self.items.range(group).filter_map(|row| {
            if row.is_tool() {
                self.recorded_change(&row.id)
            } else {
                self.change_without_call(row)
            }
        })
    }

    /// The change that `call` applied, if one was recorded.
    pub(in crate::desktop) fn recorded_change(&self, call: &str) -> Option<&DiffCard> {
        self.change_row(call)?.diff.as_ref().filter(|diff| !diff.failed)
    }

    /// The change row named `id`, or the one that the call `id` recorded.
    pub(super) fn change_row(&self, id: &str) -> Option<&TranscriptItem> {
        self.row_by_id(id)
            .filter(|row| row.is_diff())
            .or_else(|| self.row_by_id(&format!("{id}:changes")))
    }

    /// Indexed lookup only. Most calls have no change, and `position_by_id`
    /// would scan every row for each of them.
    fn row_by_id(&self, id: &str) -> Option<&TranscriptItem> {
        self.items.get(*self.index_by_id.get(id)?).filter(|row| row.id == id)
    }
}

fn add_tool<'a>(calls: &mut ActivityCollector<'a>, row: &'a TranscriptItem, change: Option<&'a DiffCard>) {
    let state = ActivityState::from_status(row.text.lines().next().unwrap_or_default());
    if state == ActivityState::Running {
        if row.awaiting_approval {
            calls.awaiting_approval();
        } else if row.captures_detached_command() {
            calls.running_in_background();
        } else {
            calls.running(call_activity(row, false));
        }
        return;
    }
    if let Some(change) = change {
        add_change(calls, change, edit_lines(row));
    }
    let outcome = match state {
        ActivityState::Failed if !row.is_empty_search() => CallOutcome::Failed,
        ActivityState::Interrupted => CallOutcome::Interrupted,
        _ => CallOutcome::Succeeded,
    };
    calls.finished(call_activity(row, change.is_some()), outcome);
}

fn call_activity(row: &TranscriptItem, recorded: bool) -> CallActivity<'_> {
    if row.is_command_run_row() {
        return CallActivity::Command(row.command.as_deref().map(Into::into));
    }
    match row.activity_category {
        Some(ToolCategory::Edit) if recorded => CallActivity::RecordedEdit,
        Some(ToolCategory::Edit) => CallActivity::Edit(NamedEdit {
            key: edit_key(row).into(),
            name: edited_name(row),
            lines: edit_lines(row),
        }),
        Some(ToolCategory::Read) => read_key(row).map_or(CallActivity::Other, |file| CallActivity::Read(file.into())),
        Some(ToolCategory::Search) => CallActivity::Search,
        Some(ToolCategory::Tracker) => CallActivity::TaskUpdate,
        Some(ToolCategory::Run | ToolCategory::Other) | None => CallActivity::Other,
    }
}

fn add_change<'a>(calls: &mut ActivityCollector<'a>, change: &'a DiffCard, stamped: Option<(u64, u64)>) {
    for file in &change.files {
        let fate = match file.kind {
            DiffFileKind::Add => FileFate::Created,
            DiffFileKind::Delete => FileFate::Deleted,
            DiffFileKind::Update => FileFate::Updated,
        };
        calls.changed_file(file.path.as_str(), fate);
    }
    calls.changed_lines(change.additions.zip(change.deletions).or(stamped));
}

fn edit_lines(row: &TranscriptItem) -> Option<(u64, u64)> {
    row.edit_totals.map(|totals| (totals.additions, totals.deletions))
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
