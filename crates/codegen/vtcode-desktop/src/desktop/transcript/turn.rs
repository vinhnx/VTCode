use super::*;
use std::collections::HashSet;
use std::collections::hash_map::Entry;
use vtcode_commons::activity_summary::ActivityFacts;
use vtcode_commons::message_timestamp::{ElapsedUnit, elapsed_tiers};

/// Compact work metrics displayed on a completed turn's disclosure header.
///
/// The turn's rows supply the facts; the final assistant row owns the rest (`completed_elapsed`,
/// `turn_file_totals`); this snapshot is projected onto the group head so the
/// transcript renderer stays O(1) per row. Kept `Default` for rows that have
/// not been grouped yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct TurnWorkSummary {
    /// What the turn's rows did.
    pub(in crate::desktop) facts: ActivityFacts,
    /// Already-humanized duration from the turn's completion event.
    pub(in crate::desktop) elapsed: Option<SharedString>,
    /// Added/deleted line totals, only when the turn's diff is complete.
    pub(in crate::desktop) change_totals: Option<(u64, u64)>,
    /// The row that shows the turn's changes card, which the totals link to.
    pub(in crate::desktop) answer_id: Option<SharedString>,
}

/// Assistant rows that can carry an answer. A tool-call-only assistant message
/// restores as a blank row: it says nothing about the turn's final phase, so
/// it must not make archived grouping ambiguous.
fn is_answer_row(item: &TranscriptItem) -> bool {
    item.is_assistant() && !item.is_blank_assistant()
}

impl Transcript {
    /// Refresh the work snapshot on a turn's group head from its source rows.
    ///
    /// Called whenever a source can land: grouping, completion time, archived
    /// file restore, or head promotion after eviction. The comparison keeps
    /// duplicate notifications from repainting an unchanged header.
    pub(in crate::desktop) fn refresh_turn_work_summary(&mut self, turn_id: &str) {
        let head_index = self
            .items
            .iter()
            .position(|item| item.turn_group_head && item.turn_id.as_deref() == Some(turn_id));
        let Some(index) = head_index else {
            return;
        };
        let final_row = self
            .items
            .iter()
            .rfind(|item| item.is_assistant() && item.turn_id.as_deref() == Some(turn_id));
        let rows = self.items.iter().filter(|item| item.turn_id.as_deref() == Some(turn_id));
        let summary = TurnWorkSummary {
            facts: self.digest(rows).facts,
            elapsed: final_row.and_then(|item| item.completed_elapsed.clone()),
            change_totals: final_row
                .filter(|item| !item.turn_files_incomplete)
                .and_then(|item| item.turn_file_totals),
            answer_id: final_row.map(|item| item.id.clone().into()),
        };
        if self
            .items
            .get(index)
            .is_some_and(|head| head.turn_work.as_ref() != Some(&summary))
        {
            if let Some(head) = self.items.get_mut(index) {
                head.turn_work = Some(summary);
            }
            self.bump_revision();
            self.layout_changes
                .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        }
    }

    /// Groups restored archive rows into synthetic turns: each `final_answer`
    /// row closes the turn opened by the nearest preceding user row, and the
    /// rows between them are stamped with an `archive-{id}` turn identity.
    /// Bounds hold by construction (a turn start always trails the current
    /// index); the accessors stay fail-safe regardless.
    pub(in crate::desktop) fn group_archive_turns(
        mut rows: Vec<TranscriptItem>,
        phases: Vec<Option<String>>,
    ) -> Vec<TranscriptItem> {
        let mut start = None;
        let mut ambiguous = false;
        for index in 0..rows.len() {
            let is_user = rows.get(index).is_some_and(TranscriptItem::is_user);
            let is_assistant = rows.get(index).is_some_and(is_answer_row);
            if is_user {
                // A new user row proves the previous turn ended. Turns that
                // finish without an explicit `final_answer` (plan-approval
                // exits, user interrupts) still need a work log: mirror the
                // live path's `resolve_turn_final` by collapsing around the
                // newest assistant row so it stays visible after the group.
                if let Some(start_index) = start.take() {
                    close_archive_turn(&mut rows, start_index, index, None);
                }
                start = Some(index);
                ambiguous = false;
            } else if is_assistant {
                match ArchivedPhase::from_phase(phases.get(index).and_then(|phase| phase.as_deref())) {
                    Some(ArchivedPhase::Commentary) => {}
                    Some(ArchivedPhase::FinalAnswer) if start.is_some() && !ambiguous => {
                        if let Some(start_index) = start.take() {
                            close_archive_turn(&mut rows, start_index, index.saturating_add(1), Some(index));
                        }
                    }
                    _ => ambiguous = true,
                }
            }
        }
        // The trailing window is intentionally left open: it may be the turn
        // that is still active when the session is resumed, and the live path
        // collapses it on TurnCompleted.
        rows
    }

    pub(in crate::desktop) fn restore_archived_turn_files(
        &mut self,
        row_id: &str,
        canonical_item_id: &str,
        canonical_turn_id: &str,
        incomplete: bool,
    ) {
        let Some(index) = self.position_by_id(row_id) else {
            return;
        };
        if !self.items.get(index).is_some_and(|item| {
            item.is_assistant()
                && ArchivedPhase::from_phase(item.archived_phase.as_deref()) == Some(ArchivedPhase::FinalAnswer)
                && item.canonical_item_id.as_deref() == Some(canonical_item_id)
        }) {
            return;
        }
        let (files, totals, partial) = summarize_turn_files(
            self.items
                .iter()
                .filter(|item| item.canonical_turn_id.as_deref() == Some(canonical_turn_id)),
            incomplete,
        );
        let turn_id = self.items.get(index).and_then(|item| item.turn_id.clone());
        if let Some(item) = self.items.get_mut(index) {
            item.turn_files = files;
            item.turn_file_totals = totals;
            item.turn_files_incomplete = partial;
            // The card's Undo and View changes both name the turn, and the
            // row itself carries only a synthetic archive id.
            if item.canonical_turn_id.is_none() {
                item.canonical_turn_id = Some(canonical_turn_id.to_owned().into());
            }
        }
        self.cover_summarized_changes(index);
        self.bump_revision();
        self.layout_changes
            .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        if let Some(turn_id) = turn_id.as_deref() {
            self.refresh_turn_work_summary(turn_id);
        }
    }

    pub(in crate::desktop) fn set_archived_completion_time(
        &mut self,
        id: &str,
        canonical_id: &str,
        time: SharedString,
        elapsed: Option<SharedString>,
    ) {
        let Some(index) = self.position_by_id(id) else { return };
        let work_turn_id = self.items.get(index).and_then(|item| item.turn_id.clone());
        let Some(item) = self.items.get_mut(index).filter(|item| {
            item.is_assistant()
                && ArchivedPhase::from_phase(item.archived_phase.as_deref()) == Some(ArchivedPhase::FinalAnswer)
                && item.canonical_item_id.as_deref() == Some(canonical_id)
        }) else {
            return;
        };
        item.completed_at = Some(time);
        item.completed_elapsed = elapsed;
        self.bump_revision();
        self.layout_changes
            .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        if let Some(turn_id) = work_turn_id.as_deref() {
            self.refresh_turn_work_summary(turn_id);
        }
    }

    /// Join only a turn whose user row is in the new page and whose explicitly
    /// phased final row is in the already loaded page.
    pub(in crate::desktop) fn group_archived_boundary(&mut self, inserted: usize) {
        let Some(start) = self.items.iter().take(inserted).rposition(TranscriptItem::is_user) else {
            return;
        };
        let mut final_index = None;
        for (index, item) in self.items().enumerate().skip(start + 1) {
            if item.is_user() || item.turn_id.is_some() {
                return;
            }
            if is_answer_row(item) {
                match ArchivedPhase::from_phase(item.archived_phase.as_deref()) {
                    Some(ArchivedPhase::Commentary) => {}
                    Some(ArchivedPhase::FinalAnswer) if index >= inserted => {
                        final_index = Some(index);
                        break;
                    }
                    _ => return,
                }
            }
        }
        let Some(end) = final_index else { return };
        let Some(user) = self.items.get(start) else { return };
        let turn_id: SharedString = format!("archive-{}", user.id).into();
        let Some(final_id) = self.items.get(end).map(|item| item.id.clone()) else {
            return;
        };
        for index in start + 1..=end {
            if let Some(item) = self.items.get_mut(index)
                && (item.is_assistant() || item.is_tool())
            {
                item.turn_id = Some(turn_id.clone());
                item.archived_final = index == end;
            }
        }
        self.rebuild_activity_group_flags();
        self.refresh_trailing_tool_group_start();
        self.remeasure();
        self.complete_turn_group_inner(&turn_id, &final_id, false);
    }

    pub(in crate::desktop) fn group_archived_prefix(&mut self, count: usize) {
        let completed: Vec<_> = self
            .items()
            .take(count)
            .filter(|item| item.archived_final)
            .filter_map(|item| Some((item.turn_id.as_ref()?.to_string(), item.id.clone())))
            .collect();
        for (turn_id, final_id) in completed {
            self.complete_turn_group_inner(&turn_id, &final_id, false);
        }
    }

    pub(in crate::desktop) fn set_completion_time(
        &mut self,
        turn_id: &str,
        id: &str,
        completed_at: SharedString,
        elapsed: Option<SharedString>,
    ) {
        let Some(index) = self.position_by_id(id) else { return };
        let Some(item) = self
            .items
            .get_mut(index)
            .filter(|item| item.is_assistant() && item.turn_id.as_deref() == Some(turn_id))
        else {
            return;
        };
        item.completed_at = Some(completed_at);
        item.completed_elapsed = elapsed;
        self.bump_revision();
        self.layout_changes
            .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        self.refresh_turn_work_summary(turn_id);
    }

    pub(in crate::desktop) fn set_item_turn(&mut self, id: &str, turn_id: &str) {
        let Some(index) = self.position_by_id(id) else { return };
        let Some(item) = self.items.get_mut(index) else { return };
        if item.turn_id.is_none() {
            item.turn_id = Some(turn_id.to_string().into());
            let is_tool = item.is_tool();
            self.bump_revision();
            if is_tool {
                self.rebuild_activity_group_flags();
                self.refresh_trailing_tool_group_start();
                self.remeasure();
            }
        }
    }

    pub(in crate::desktop) fn set_item_canonical_turn(&mut self, id: &str, turn_id: &str) {
        let Some(index) = self.position_by_id(id) else { return };
        let Some(item) = self.items.get_mut(index) else { return };
        if item.canonical_turn_id.is_none() {
            item.canonical_turn_id = Some(turn_id.to_owned().into());
            let is_tool = item.is_tool();
            self.bump_revision();
            if is_tool {
                self.rebuild_activity_group_flags();
                self.refresh_trailing_tool_group_start();
                self.remeasure();
            }
        }
    }

    pub(in crate::desktop) fn accepts_item_turn(&self, id: &str, turn_id: Option<&str>) -> bool {
        let existing = self
            .position_by_id(id)
            .and_then(|index| self.get(index))
            .and_then(|item| item.turn_id.as_deref());
        !matches!((existing, turn_id), (Some(previous), Some(incoming)) if previous != incoming)
    }

    /// Whether this row is the copyable final answer of its turn: the only
    /// assistant row that offers the inline message-copy action. Intermediate
    /// commentary stays copyable through the palette command.
    ///
    /// Signals, in order: explicit archived finals; grouped live turns (the
    /// ungrouped row); single-message completed turns (the timestamped tail);
    /// legacy rows without a turn identity (the newest assistant overall).
    /// Incomplete turns fail closed to no inline copy.
    pub(in crate::desktop) fn is_final_turn_response(&self, id: &str) -> bool {
        let Some(index) = self.position_by_id(id) else {
            return false;
        };
        let Some(item) = self.items.get(index) else {
            return false;
        };
        if !item.is_assistant() {
            return false;
        }
        if item.archived_final {
            return true;
        }
        let Some(turn_id) = item.turn_id.as_deref() else {
            return self
                .items()
                .rev()
                .find(|row| row.is_assistant())
                .is_some_and(|row| row.id == id);
        };
        if self
            .items()
            .any(|row| row.turn_grouped && row.turn_id.as_deref() == Some(turn_id))
        {
            return !item.turn_grouped;
        }
        item.completed_at.is_some()
            && self
                .items()
                .rev()
                .find(|row| row.is_assistant() && row.turn_id.as_deref() == Some(turn_id))
                .is_some_and(|row| row.id == id)
    }

    /// Row that stays visible when a turn collapses: the reported final when
    /// it names this turn's assistant row, else the turn's newest assistant
    /// row. Turns that complete without an identified final response
    /// (plan-approval exits, user exits) still collapse around their latest
    /// message instead of staying expanded forever; turns with no assistant
    /// row name no survivor and stay ungrouped.
    pub(in crate::desktop) fn resolve_turn_final(
        &self,
        turn: impl Into<LiveTurn>,
        preferred_id: Option<&str>,
    ) -> Option<String> {
        let turn = turn.into();
        if let Some(row) = preferred_id
            .and_then(|id| self.position_by_id(id))
            .and_then(|index| self.items.get(index))
            .filter(|row| row.is_assistant() && turn.contains(row))
        {
            return Some(row.id.clone());
        }
        self.items
            .iter()
            .rev()
            .find(|row| row.is_assistant() && turn.contains(row))
            .map(|row| row.id.clone())
    }

    /// Sum up the turn's edits on its answer and collapse its work. Only a turn
    /// with a service id collapses: its rows group by that id.
    pub(in crate::desktop) fn complete_turn_group(&mut self, turn: impl Into<LiveTurn>, final_id: &str) {
        let turn = turn.into();
        self.summarize_answer(&turn, final_id, false);
        if let Some(turn_id) = turn.service_id() {
            self.complete_turn_group_inner(turn_id, final_id, true);
        }
    }

    /// An edit of an answered turn changed, so the answer that lists the turn's
    /// edits has to list it too. A list that was already partial stays so.
    pub(super) fn refresh_answer_summary(&mut self, turn: &LiveTurn) {
        let Some(answer) = self
            .items
            .iter()
            .find(|item| item.is_assistant() && !item.turn_files.is_empty() && turn.contains(item))
        else {
            return;
        };
        let evicted = self.evicted_edit_turn.as_ref().is_some_and(|evicted| evicted.contains(answer));
        let incomplete = answer.turn_files_incomplete || evicted;
        let (answer_id, turn_id) = (answer.id.clone(), answer.turn_id.clone());
        self.summarize_answer(turn, &answer_id, incomplete);
        if let Some(turn_id) = turn_id {
            self.refresh_turn_work_summary(&turn_id);
        }
    }

    /// List the turn's edits on its answer, in place of their own cards.
    /// `incomplete` tells that some of them are no longer loaded.
    fn summarize_answer(&mut self, turn: &LiveTurn, final_id: &str, incomplete: bool) {
        let Some(final_index) = self.position_by_id(final_id).filter(|index| {
            self.items
                .get(*index)
                .is_some_and(|item| item.is_assistant() && turn.contains(item))
        }) else {
            return;
        };
        let rows = self.items.iter().filter(|item| turn.contains(item));
        let (files, totals, files_incomplete) = summarize_turn_files(rows, incomplete);
        let summarized = !files.is_empty();
        if let Some(final_item) = self.items.get_mut(final_index) {
            final_item.turn_files = files;
            final_item.turn_file_totals = totals;
            final_item.turn_files_incomplete = files_incomplete;
        }
        if summarized {
            for index in 0..self.items.len() {
                if self.items.get(index).is_some_and(|item| item.is_diff() && turn.contains(item)) {
                    self.set_card_covered(index, true);
                }
            }
        }
        // The summary was rewritten even when the turn has no rows to group.
        self.bump_revision();
        self.layout_changes
            .push(TranscriptLayoutChange::RemeasureItems(final_index..final_index + 1));
    }

    /// `expand_for_prose` is live-only: archived turns keep the compact
    /// collapsed grouping when a session is restored.
    fn complete_turn_group_inner(&mut self, turn_id: &str, final_id: &str, expand_for_prose: bool) {
        let Some(final_index) = self.position_by_id(final_id) else {
            return;
        };
        if !self
            .items
            .get(final_index)
            .is_some_and(|item| item.is_assistant() && item.turn_id.as_deref() == Some(turn_id))
        {
            return;
        }
        let was_expanded = self
            .items
            .iter()
            .find(|item| item.turn_group_head && item.turn_id.as_deref() == Some(turn_id))
            .map_or_else(
                || {
                    // Interleaved assistant prose stays visible: a turn that
                    // narrates between tool groups does not collapse its work.
                    self.items.iter().any(|item| {
                        item.turn_id.as_deref() == Some(turn_id)
                            && ((expand_for_prose && item.is_assistant() && item.id != final_id)
                                || (item.is_tool()
                                    && if item.activity_grouped {
                                        item.activity_expanded
                                    } else {
                                        item.expanded
                                    }))
                    })
                },
                |item| item.turn_group_expanded,
            );
        let mut first = None;
        let mut end = final_index + 1;
        for (index, item) in self.items.iter_mut().enumerate() {
            if index != final_index && item.turn_id.as_deref() == Some(turn_id) && !item.is_user() {
                item.turn_grouped = true;
                item.turn_group_head = first.is_none();
                item.turn_group_expanded = was_expanded;
                let _first = first.get_or_insert(index);
                end = end.max(index + 1);
            }
        }
        // A turn may have no other rows to group. `end` starts past the final row, so the
        // remeasure range covers it even without a group head.
        self.bump_revision();
        let start = first.unwrap_or(final_index);
        self.layout_changes
            .push(TranscriptLayoutChange::RemeasureItems(start.min(final_index)..end));
        self.refresh_turn_work_summary(turn_id);
    }

    pub(in crate::desktop) fn set_turn_group_expanded(&mut self, turn_id: &str, expanded: bool) {
        let mut first = None;
        let mut end = 0;
        for (index, item) in self.items.iter_mut().enumerate() {
            if item.turn_grouped && item.turn_id.as_deref() == Some(turn_id) {
                item.turn_group_expanded = expanded;
                let _first = first.get_or_insert(index);
                end = index + 1;
            }
        }
        if let Some(first) = first {
            self.bump_revision();
            self.layout_changes.push(TranscriptLayoutChange::RemeasureItems(first..end));
        }
    }

    /// Show the next page of a changes card, or return to its preview.
    pub(in crate::desktop) fn toggle_changed_files(&mut self, id: &str) {
        let Some(index) = self.position_by_id(id) else { return };
        let Some(item) = self.items.get_mut(index) else { return };
        let end = item.changed_files_offset.saturating_add(item.changed_files_page());
        item.changed_files_offset = if end >= item.changed_files_len() { 0 } else { end };
        self.bump_revision();
        self.layout_changes.push(TranscriptLayoutChange::PauseFollowingTail);
        self.layout_changes
            .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
    }
}

/// Close an archived turn window `[start_index, end)` so `group_archived_prefix`
/// collapses its work into one "Activity" group. `final_index`, when supplied,
/// names an explicit `final_answer` row; turns without one collapse around
/// their newest assistant row, which stays visible after the group.
fn close_archive_turn(rows: &mut [TranscriptItem], start_index: usize, end: usize, final_index: Option<usize>) {
    let Some(user_row) = rows.get(start_index) else {
        return;
    };
    let turn_id: SharedString = format!("archive-{}", user_row.id).into();
    let survivor = final_index
        .filter(|index| *index < end && rows.get(*index).is_some_and(TranscriptItem::is_assistant))
        .or_else(|| {
            (start_index + 1..end)
                .rev()
                .find(|index| rows.get(*index).is_some_and(TranscriptItem::is_assistant))
        });
    let Some(survivor) = survivor else {
        return;
    };
    for index in start_index + 1..end {
        if let Some(row) = rows.get_mut(index)
            && (row.is_assistant() || row.is_tool())
        {
            row.turn_id = Some(turn_id.clone());
        }
    }
    if let Some(row) = rows.get_mut(survivor) {
        row.archived_final = true;
    }
}

/// Each distinct file of one edit with its added and deleted lines, `None`
/// when they are unknown.
fn edit_counts(diff: &DiffCard) -> Vec<(&DiffFile, Option<(u64, u64)>)> {
    let mut seen = HashSet::new();
    let files: Vec<&DiffFile> = diff.files.iter().filter(|file| seen.insert(file.path.as_str())).collect();
    // The producer counted the whole edit before it shortened the patch, so
    // its totals are the file's own when the edit has only one.
    let reported = match files.as_slice() {
        [_] => diff.additions.zip(diff.deletions),
        _ => None,
    };
    let previews = if diff.incomplete {
        Vec::new()
    } else {
        gpui_kit::component::diff::DiffFile::parse(&diff.patch).unwrap_or_default()
    };
    // One patch can change a file in several sections.
    let mut counts_by_path: HashMap<&str, (u64, u64)> = HashMap::new();
    for preview in &previews {
        let counts = counts_by_path.entry(preview.path().as_ref()).or_default();
        counts.0 = counts.0.saturating_add(preview.additions() as u64);
        counts.1 = counts.1.saturating_add(preview.deletions() as u64);
    }
    files
        .into_iter()
        .map(|file| {
            let counts = counts_by_path.get(file.path.as_str()).copied().or(reported);
            (file, counts)
        })
        .collect()
}

pub(super) fn summarize_turn_files<'a>(
    items: impl Iterator<Item = &'a TranscriptItem>,
    incomplete: bool,
) -> (Vec<TurnFile>, Option<(u64, u64)>, bool) {
    let mut files: Vec<TurnFile> = Vec::new();
    // A turn can touch many files across several edit rows; index by path so
    // deduplication stays O(n) instead of rescanning the accumulating vector.
    // Keys borrow from `items`, which outlive both maps.
    let mut file_indices: HashMap<&str, usize> = HashMap::new();
    let mut files_incomplete = incomplete;
    for item in items {
        if let Some(diff) = item.diff.as_ref().filter(|diff| !diff.failed) {
            files_incomplete |= diff.incomplete;
            for (file, counts) in edit_counts(diff) {
                match file_indices.entry(file.path.as_str()) {
                    // Counts are gross, like the activity digest: each edit
                    // adds its lines. One unknown edit makes the sum unknown.
                    Entry::Occupied(entry) => {
                        if let Some(existing) = files.get_mut(*entry.get()) {
                            existing.counts = existing.counts.zip(counts).and_then(|(total, edit)| {
                                Some((total.0.checked_add(edit.0)?, total.1.checked_add(edit.1)?))
                            });
                        }
                    }
                    Entry::Vacant(entry) => {
                        let _index = entry.insert(files.len());
                        files.push(TurnFile { file: file.clone(), counts });
                    }
                }
            }
        }
    }
    let totals = (!files.is_empty() && !files_incomplete)
        .then(|| {
            files.iter().try_fold((0_u64, 0_u64), |(added, deleted), file| {
                let (file_added, file_deleted) = file.counts?;
                Some((added.checked_add(file_added)?, deleted.checked_add(file_deleted)?))
            })
        })
        .flatten();
    (files, totals, files_incomplete)
}

/// Compact duration for the completion footer's elapsed stamp: seconds under
/// a minute, minutes and seconds under an hour, hours and minutes beyond.
///
/// Tier boundaries live in `vtcode-commons` so the CLI symbols and these
/// localized catalog entries cannot drift apart; this surface only maps each
/// shared unit to its translation key.
pub(in crate::desktop) fn humanize_elapsed(seconds: i64) -> String {
    let (value, unit, remainder) = elapsed_tiers(u64::try_from(seconds).unwrap_or(0));
    let primary = localized_elapsed(value, unit);
    match remainder {
        None => primary,
        Some((value, unit)) => format!("{primary} {}", localized_elapsed(value, unit)),
    }
}

fn localized_elapsed(value: u64, unit: ElapsedUnit) -> String {
    match unit {
        ElapsedUnit::Seconds => rust_i18n::t!("app.transcript.elapsed_seconds", n = value).to_string(),
        ElapsedUnit::Minutes => rust_i18n::t!("app.transcript.elapsed_minutes", n = value).to_string(),
        ElapsedUnit::Hours => rust_i18n::t!("app.transcript.elapsed_hours", n = value).to_string(),
        ElapsedUnit::Days => rust_i18n::t!("app.transcript.elapsed_days", n = value).to_string(),
    }
}
