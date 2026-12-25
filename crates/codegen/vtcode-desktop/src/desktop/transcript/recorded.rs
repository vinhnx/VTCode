//! Patches recorded with the agent's edits, collected for the Changes tab.
//!
//! Every edit is kept as its own section instead of being folded into a net
//! diff: an edit that a later one undoes still happened, and the recorded
//! hunks only number lines against the file as it was at that moment.

use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry;

use gpui_kit::SharedString;
use gpui_kit::component::diff::{DiffFile as PatchFile, DiffParseOptions};

use super::{DiffCard, Transcript, TranscriptItem};

/// Newest patch text a whole conversation contributes. Parsing runs on the UI
/// thread, and one turn or call is already bounded by its previews.
pub(super) const MAX_CONVERSATION_PATCH_BYTES: usize = 512 * 1024;

/// Which recorded edits to collect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum RecordedScope {
    Conversation,
    /// The turn that the row with this id belongs to.
    Turn(String),
    /// The request that the row with this id belongs to, across its turns.
    Request(String),
    /// The activity group that the row with this id heads.
    Group(String),
    /// One edit, by the id of its change row or of its call's tool row.
    Call(String),
}

impl RecordedScope {
    /// The transcript row the scope is anchored to.
    pub(in crate::desktop) fn row_id(&self) -> Option<&str> {
        match self {
            Self::Conversation => None,
            Self::Turn(id) | Self::Request(id) | Self::Group(id) | Self::Call(id) => Some(id),
        }
    }
}

#[derive(Default)]
pub(in crate::desktop) struct RecordedEdits {
    /// One section per edit, in order. Sections of one file are adjacent, and
    /// files keep the order in which they were first edited.
    pub files: Vec<PatchFile>,
    /// The patches behind `files`, in the order they were applied.
    pub patch: String,
    /// Some edits have no complete preview, or were left out.
    pub partial: bool,
}

pub(super) fn applied_diff(item: &TranscriptItem) -> Option<&DiffCard> {
    item.diff.as_ref().filter(|diff| !diff.failed)
}

/// The turn a row belongs to. Restored rows share only the canonical identity,
/// live rows may have only the turn id.
#[derive(Clone)]
pub(super) struct RowTurn {
    canonical: Option<SharedString>,
    live: Option<SharedString>,
}

impl RowTurn {
    pub(super) fn of(row: &TranscriptItem) -> Self {
        Self {
            canonical: row.canonical_turn_id.clone(),
            live: row.turn_id.clone(),
        }
    }

    pub(super) fn contains(&self, row: &TranscriptItem) -> bool {
        match (&self.canonical, &row.canonical_turn_id) {
            (Some(turn), Some(row)) => turn == row,
            _ => self.live.is_some() && self.live == row.turn_id,
        }
    }
}

impl Transcript {
    pub(in crate::desktop) fn has_recorded_edits(&self) -> bool {
        self.items.iter().any(|item| applied_diff(item).is_some())
    }

    /// A file that the edits in `scope` changed, for asking Git when none of
    /// their patches can be read.
    pub(in crate::desktop) fn first_changed_path(&self, scope: &RecordedScope) -> Option<&str> {
        let index = self.position_by_id(scope.row_id()?)?;
        let own = self.get(index).and_then(TranscriptItem::first_changed_path);
        own.or_else(|| match scope {
            RecordedScope::Group(_) => self.group_changes(self.activity_group(index)?).find_map(DiffCard::first_path),
            RecordedScope::Call(id) => self.recorded_change(id).and_then(DiffCard::first_path),
            RecordedScope::Conversation | RecordedScope::Turn(_) | RecordedScope::Request(_) => None,
        })
    }

    pub(in crate::desktop) fn recorded_edits(&self, scope: &RecordedScope) -> RecordedEdits {
        let row = |id: &str| self.position_by_id(id).and_then(|index| self.get(index));
        match scope {
            RecordedScope::Conversation => {
                let mut bytes = 0_usize;
                let mut newest: Vec<_> = self
                    .items_newest_first()
                    .filter_map(applied_diff)
                    .take_while(|diff| {
                        // The newest edit always shows, whatever its size.
                        let first = bytes == 0;
                        bytes = bytes.saturating_add(diff.patch.len());
                        first || bytes <= MAX_CONVERSATION_PATCH_BYTES
                    })
                    .collect();
                newest.reverse();
                let omitted = self.items.iter().filter_map(applied_diff).count() > newest.len();
                let mut edits = collect(newest);
                edits.partial |= omitted || self.evicted_edit_turn.is_some();
                edits
            }
            RecordedScope::Turn(id) => row(id).map_or_else(RecordedEdits::default, |row| {
                let turn = RowTurn::of(row);
                let mut edits = collect(self.items.iter().filter(|item| turn.contains(item)).filter_map(applied_diff));
                edits.partial |= self.evicted_edit_turn.as_ref().is_some_and(|evicted| evicted.contains(row));
                edits
            }),
            RecordedScope::Request(id) => {
                let request = row(id).and_then(|row| row.request_id.as_ref());
                let rows = self
                    .items
                    .iter()
                    .filter(|item| request.is_some() && item.request_id.as_ref() == request);
                let mut edits = collect(rows.filter_map(applied_diff));
                edits.partial |= self.evicted_edit_turn.is_some();
                edits
            }
            RecordedScope::Group(id) => self
                .position_by_id(id)
                .and_then(|index| self.activity_group(index))
                .map_or_else(RecordedEdits::default, |group| collect(self.group_changes(group))),
            RecordedScope::Call(id) => {
                let change = row(id).filter(|row| row.is_diff());
                collect(change.or_else(|| row(&format!("{id}:changes"))).and_then(applied_diff))
            }
        }
    }
}

fn collect<'a>(diffs: impl IntoIterator<Item = &'a DiffCard>) -> RecordedEdits {
    let mut edits = RecordedEdits::default();
    let mut by_path: Vec<Vec<PatchFile>> = Vec::new();
    let mut indices: HashMap<SharedString, usize> = HashMap::new();
    for diff in diffs {
        let files = parse_recorded(&diff.patch);
        edits.partial |= diff.incomplete || files.is_empty();
        if files.is_empty() {
            continue;
        }
        edits.patch.push_str(&diff.patch);
        if !edits.patch.ends_with('\n') {
            edits.patch.push('\n');
        }
        for file in files {
            match indices.entry(file.path().clone()) {
                Entry::Occupied(entry) => {
                    if let Some(sections) = by_path.get_mut(*entry.get()) {
                        sections.push(file);
                    }
                }
                Entry::Vacant(entry) => {
                    let _index = entry.insert(by_path.len());
                    by_path.push(vec![file]);
                }
            }
        }
    }
    edits.files = by_path.into_iter().flatten().collect();
    edits
}

/// Sections of one recorded patch, including a preview that was shortened.
fn parse_recorded(patch: &str) -> Vec<PatchFile> {
    let options = DiffParseOptions::new().truncated_hunks(true);
    match close_gaps(patch) {
        Cow::Borrowed(patch) => PatchFile::parse(patch),
        Cow::Owned(patch) => PatchFile::parse_with(&patch, options),
    }
    .unwrap_or_default()
}

/// The line that stands for the middle of a long preview. Source lines carry
/// a diff prefix, so they never look like it.
fn is_gap(line: &str) -> bool {
    line.strip_prefix("... ")
        .and_then(|rest| rest.strip_suffix(" lines omitted ..."))
        .is_some_and(|count| count.parse::<usize>().is_ok())
}

/// Replace each gap with the header its following lines need. A preview keeps
/// the end of its last hunk, so that hunk's own header locates those lines.
fn close_gaps(patch: &str) -> Cow<'_, str> {
    if !patch.lines().any(is_gap) {
        return Cow::Borrowed(patch);
    }
    let lines: Vec<&str> = patch.lines().collect();
    let mut closed = String::with_capacity(patch.len());
    let mut hunk = None;
    let mut after_gap = false;
    for (index, line) in lines.iter().enumerate() {
        if is_gap(line) {
            after_gap = true;
            let rest = lines.get(index + 1..).unwrap_or_default();
            if let Some(header) = hunk.and_then(|hunk| tail_header(hunk, rest)) {
                closed.push_str(&header);
                closed.push('\n');
            }
            continue;
        }
        if line.starts_with("@@ ") {
            hunk = hunk_ranges(line);
        } else if after_gap && line.starts_with('\\') {
            // Its source line fell into the gap.
            continue;
        } else {
            after_gap = false;
        }
        closed.push_str(line);
        closed.push('\n');
    }
    Cow::Owned(closed)
}

/// Start and line count of one side of a hunk.
type HunkRange = (usize, usize);

fn hunk_ranges(header: &str) -> Option<(HunkRange, HunkRange)> {
    let (ranges, _) = header.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let range = |value: &str| {
        let (start, count) = value.split_once(',').unwrap_or((value, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    Some((range(old)?, range(new)?))
}

/// Header for the end of `hunk` in `rest`, or `None` when `rest` brings its own.
fn tail_header((old, new): (HunkRange, HunkRange), rest: &[&str]) -> Option<String> {
    let mut lines = rest.iter().copied().skip_while(|line| line.starts_with('\\')).peekable();
    if lines.peek().is_none_or(|line| line.starts_with("@@ ")) {
        return None;
    }
    let (mut old_lines, mut new_lines) = (0_usize, 0_usize);
    while let Some(line) = lines.next() {
        // The next file of the same call follows without a separator.
        if line.starts_with("--- ") && lines.peek().is_some_and(|next| next.starts_with("+++ ")) {
            break;
        }
        match line.as_bytes().first() {
            Some(b' ') => {
                old_lines += 1;
                new_lines += 1;
            }
            Some(b'-') => old_lines += 1,
            Some(b'+') => new_lines += 1,
            Some(b'\\') => {}
            _ => break,
        }
    }
    let side = |(start, count): HunkRange, tail: usize| {
        let end = start.saturating_add(count);
        // A side without lines names the line before it.
        let first = if tail == 0 && count > 0 {
            end.saturating_sub(1)
        } else {
            end.saturating_sub(tail)
        };
        format!("{first},{tail}")
    };
    Some(format!("@@ -{} +{} @@", side(old, old_lines), side(new, new_lines)))
}
