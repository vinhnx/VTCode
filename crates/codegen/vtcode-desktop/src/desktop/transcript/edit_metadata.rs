use super::recorded::RowTurn;
use super::turn::summarize_turn_files;
use super::*;
use std::collections::HashSet;

impl Transcript {
    /// Record per-call edit counts on an edit row without touching its title.
    /// Carries stamped totals across invocation re-projections (which rebuild
    /// the title from the gist); the projection arm suffixes the fresh title
    /// itself, so this stays a plain field set like the other setters.
    pub fn set_edit_totals(&mut self, id: &str, additions: u64, deletions: u64) {
        if let Some(index) = self.position_by_id(id) {
            if let Some(item) = self.items.get_mut(index) {
                let totals = EditTotals { additions, deletions };
                if item.edit_totals != Some(totals) {
                    item.edit_totals = Some(totals);
                    self.bump_revision();
                }
            }
        }
    }

    /// Stamp per-call edit counts onto the named tool row, suffixing its
    /// title once. No-ops for unknown ids, non-tool rows, and already-stamped
    /// rows, so duplicate FileChange events and sibling-less calls are safe.
    pub fn stamp_edit_totals(&mut self, id: &str, additions: u64, deletions: u64) {
        if let Some(index) = self.position_by_id(id) {
            if let Some(item) = self.items.get_mut(index) {
                if item.has_activity_status && item.edit_totals.is_none() {
                    item.edit_totals = Some(EditTotals { additions, deletions });
                    item.title = Self::title_with_edit_stats(item.title.as_str(), additions, deletions).into();
                    self.bump_revision();
                }
            }
        }
    }

    /// Row title with per-call edit counts appended (`Edited main.rs +22 −0`).
    /// Single format site for the stamp path and invocation re-projections;
    /// the minus is U+2212 to match the workspace-review summary. Numerals
    /// only, so no locale key is needed.
    pub(in crate::desktop) fn title_with_edit_stats(base: &str, additions: u64, deletions: u64) -> String {
        format!("{base} +{additions} \u{2212}{deletions}")
    }

    /// Record the raw invoking tool name for search keywords. Plain field set
    /// like the other setters; invocation re-projections repeat the same name.
    pub fn set_tool_name(&mut self, id: &str, tool_name: &str) {
        if let Some(index) = self.position_by_id(id) {
            if let Some(item) = self.items.get_mut(index) {
                if item.tool_name.as_deref() != Some(tool_name) {
                    item.tool_name = Some(tool_name.into());
                    self.bump_revision();
                }
            }
        }
    }

    pub fn set_edit_path(&mut self, id: &str, path: Option<&str>) {
        if let Some(index) = self.position_by_id(id)
            && let Some(item) = self.items.get_mut(index)
            && item.edit_path.as_deref() != path
        {
            item.edit_path = path.map(|value| value.to_owned().into());
            self.bump_revision();
            self.layout_changes
                .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        }
    }

    /// Record whether a tool row links to this change. A change whose turn has
    /// a summary stays covered without the link. A card shared by restored
    /// edits does not count: it lists only the edits it was made from. The row
    /// with that card stays visible, since a link opens one edit only.
    pub(in crate::desktop) fn set_change_linked(&mut self, id: &str, linked: bool) {
        let Some(index) = self.position_by_id(id) else { return };
        let shows_shared_card = self.items.get(index).is_some_and(|row| !row.turn_files.is_empty());
        let covered = (linked && !shows_shared_card)
            || self.items.get(index).is_some_and(|row| {
                let turn = RowTurn::of(row);
                self.items
                    .iter()
                    .any(|item| !item.is_diff() && !item.turn_files.is_empty() && turn.contains(item))
            });
        self.set_change_covered(index, covered);
    }

    /// The row at `index` now summarizes its turn, so the turn's changes no
    /// longer need cards of their own.
    pub(super) fn cover_summarized_changes(&mut self, index: usize) {
        let Some(summary) = self.items.get(index).filter(|item| !item.turn_files.is_empty()) else {
            return;
        };
        let turn = RowTurn::of(summary);
        let changes: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.is_diff() && turn.contains(item))
            .map(|(index, _)| index)
            .collect();
        for index in changes {
            self.set_change_covered(index, true);
        }
    }

    /// Give each restored turn without a summarized answer one card for its
    /// applied edits, on the last of them. Such turns were blocked, failed or
    /// interrupted, or their answer is on a history page not loaded yet. The
    /// turn that still runs, `running_turn`, waits for its answer.
    pub(in crate::desktop) fn share_unanswered_change_cards(&mut self, running_turn: Option<&str>, incomplete: bool) {
        let mut skipped: HashSet<&str> = HashSet::new();
        let mut changes_by_turn: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, item) in self.items.iter().enumerate() {
            let Some(turn) = item.canonical_turn_id.as_deref() else {
                continue;
            };
            if running_turn.is_some() && item.turn_id.as_deref() == running_turn {
                let _new = skipped.insert(turn);
            }
            if item.is_applied_change() {
                changes_by_turn.entry(turn).or_default().push(index);
            } else if !item.turn_files.is_empty() {
                let _new = skipped.insert(turn);
            }
        }
        let shared: Vec<_> = changes_by_turn
            .into_iter()
            .filter(|(turn, changes)| changes.len() > 1 && !skipped.contains(turn))
            .map(|(_, changes)| {
                let rows = changes.iter().filter_map(|index| self.items.get(*index));
                let summary = summarize_turn_files(rows, incomplete);
                (changes, summary)
            })
            .collect();
        for (mut changes, (files, totals, partial)) in shared {
            let Some(last) = changes.pop() else { continue };
            for index in changes {
                self.set_change_covered(index, true);
            }
            // Its tool row may link to this edit, but the card now shows them all.
            self.set_change_covered(last, false);
            if let Some(item) = self.items.get_mut(last) {
                item.turn_files = files;
                item.turn_file_totals = totals;
                item.turn_files_incomplete = partial;
            }
            self.bump_revision();
            self.layout_changes.push(TranscriptLayoutChange::RemeasureItems(last..last + 1));
        }
    }

    fn set_change_covered(&mut self, index: usize, covered: bool) {
        if let Some(item) = self.items.get_mut(index)
            && item.is_diff()
            && item.change_covered != covered
        {
            item.change_covered = covered;
            self.bump_revision();
            self.layout_changes
                .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        }
    }

    pub fn set_app_previews(&mut self, id: &str, app_previews: Vec<AppPreviewItem>) {
        if let Some(index) = self.position_by_id(id) {
            if let Some(item) = self.items.get_mut(index) {
                if item.app_previews != app_previews {
                    item.app_previews = app_previews;
                    self.bump_revision();
                }
            }
        }
    }
}
