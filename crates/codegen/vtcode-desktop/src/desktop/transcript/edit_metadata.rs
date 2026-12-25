use super::recorded::RowTurn;
use super::*;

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

    /// Show a row as a plan card. Set right after the row is written, before
    /// it is first drawn.
    pub(in crate::desktop) fn mark_plan(&mut self, id: &str) {
        if let Some(index) = self.position_by_id(id)
            && let Some(item) = self.items.get_mut(index)
        {
            item.is_plan = true;
        }
    }

    /// Record the file a read row opened. Shown only in the row's details,
    /// which measure themselves when they expand.
    pub(in crate::desktop) fn set_read_path(&mut self, id: &str, path: String) {
        if let Some(index) = self.position_by_id(id)
            && let Some(item) = self.items.get_mut(index)
            && item.read_path.as_deref() != Some(path.as_str())
        {
            item.read_path = Some(path.into());
            self.bump_revision();
        }
    }

    /// Record the file an edit call names, for counting edited files.
    pub(in crate::desktop) fn set_edit_target(&mut self, id: &str, path: String) {
        if let Some(index) = self.position_by_id(id)
            && let Some(item) = self.items.get_mut(index)
            && item.edit_target.as_deref() != Some(path.as_str())
        {
            item.edit_target = Some(path.into());
            self.bump_revision();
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
    /// with that card stays visible, since a link opens one edit only. While its
    /// turn is `running`, a change waits for the card that sums up the turn.
    pub(in crate::desktop) fn set_change_linked(&mut self, id: &str, linked: bool, running: bool) {
        let Some(index) = self.position_by_id(id) else { return };
        let Some(row) = self.items.get(index).filter(|row| row.is_diff()) else {
            return;
        };
        let shows_shared_card = !row.turn_files.is_empty();
        let turn = RowTurn::of(row);
        let covered = ((linked || running) && !shows_shared_card)
            || self.has_request_card(row)
            || self
                .items
                .iter()
                .any(|item| !item.is_diff() && !item.turn_files.is_empty() && turn.contains(item));
        self.set_card_covered(index, covered);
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
            self.set_card_covered(index, true);
        }
    }

    pub(super) fn set_card_covered(&mut self, index: usize, covered: bool) {
        if let Some(item) = self.items.get_mut(index)
            && item.change_covered != covered
        {
            item.change_covered = covered;
            let regroups = item.is_diff() && item.is_applied_change();
            self.bump_revision();
            if regroups {
                self.regroup_activity();
            }
            self.layout_changes
                .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        }
    }

    pub fn set_subagent_ids(&mut self, id: &str, subagent_ids: &[String]) {
        if let Some(index) = self.position_by_id(id)
            && let Some(item) = self.items.get_mut(index)
            && item.subagent_ids != subagent_ids
        {
            item.subagent_ids = subagent_ids.to_vec();
            self.bump_revision();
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
