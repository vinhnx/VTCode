//! Transcript group/toggle/follow mutations extracted from the root module.

use super::*;

// Unknown identities may join a run, but cannot bridge conflicting known turns.
#[derive(Default)]
pub(super) struct ActivityGroupIdentity {
    turn_id: Option<SharedString>,
    canonical_turn_id: Option<SharedString>,
}

impl ActivityGroupIdentity {
    pub(super) fn accepts(&self, item: &TranscriptItem) -> bool {
        !matches!((&self.turn_id, &item.turn_id), (Some(a), Some(b)) if a != b)
            && !matches!((&self.canonical_turn_id, &item.canonical_turn_id), (Some(a), Some(b)) if a != b)
    }

    pub(super) fn include(&mut self, item: &TranscriptItem) {
        if self.turn_id.is_none() {
            self.turn_id.clone_from(&item.turn_id);
        }
        if self.canonical_turn_id.is_none() {
            self.canonical_turn_id.clone_from(&item.canonical_turn_id);
        }
    }

    pub(super) fn covers(&self, item: &TranscriptItem) -> bool {
        (item.turn_id.is_none() || self.turn_id.is_some())
            && (item.canonical_turn_id.is_none() || self.canonical_turn_id.is_some())
    }
}

impl Transcript {
    /// Prepend prepared archive rows without resetting the reader's scroll anchor.
    pub(in crate::desktop) fn prepend_prepared(&mut self, items: Vec<TranscriptItem>) -> usize {
        let count = items.len();
        if count == 0 || count > self.remaining_capacity() {
            return 0;
        }

        // A change whose edit is on an older page can lead the list.
        let first_tool = self.items.iter().position(|item| !item.is_hidden_change()).unwrap_or(0);
        let previous_first_tool_expanded = self
            .items
            .get(first_tool)
            .filter(|item| item.is_tool())
            .map(|item| item.activity_expanded || (!item.activity_grouped && item.expanded));
        let mut merged = VecDeque::with_capacity(self.items.len() + count);
        merged.extend(items);
        merged.append(&mut self.items);
        self.items = merged;
        self.rebuild_index();
        self.bump_revision();
        self.rebuild_activity_group_flags();
        self.refresh_trailing_tool_group_start();
        if let Some(expanded) = previous_first_tool_expanded
            && let Some(group) = self.activity_group(count + first_tool)
            && group.start < count
        {
            for item in self.items.range_mut(group) {
                item.activity_expanded = expanded;
            }
        }
        self.layout_changes.push(TranscriptLayoutChange::Prepend(count));
        let affected_end = self
            .items
            .iter()
            .enumerate()
            .skip(count)
            .find_map(|(index, item)| (!item.continues_activity_group()).then_some(index))
            .unwrap_or(self.items.len())
            .max(count.saturating_add(1).min(self.items.len()));
        if affected_end > 0 {
            self.layout_changes
                .push(TranscriptLayoutChange::RemeasureItems(0..affected_end));
        }
        count
    }

    /// Remove a local unsent echo together with its measured row.
    pub fn remove(&mut self, id: &str) {
        if let Some(index) = self.position_by_id(id) {
            let removed = self.items.remove(index);
            let _ = self.index_by_id.remove(id);
            for shifted in self.index_by_id.values_mut() {
                if *shifted > index {
                    *shifted -= 1;
                }
            }
            let removed_work_turn_id = removed.as_ref().and_then(|row| row.turn_id.clone());
            if removed.as_ref().is_some_and(|row| row.session_poll.is_some()) {
                self.coalesced_call_rows.retain(|_, survivor| survivor != id);
            }
            let removed_was_tool = removed.as_ref().is_some_and(TranscriptItem::continues_activity_group);
            if let Some(removed) = removed.as_ref().filter(|item| item.turn_group_head) {
                self.promote_turn_group_head(removed.turn_id.as_deref());
            }
            self.bump_revision();
            self.rebuild_activity_group_flags();
            self.refresh_trailing_tool_group_start();
            self.layout_changes
                .push(TranscriptLayoutChange::Splice { range: index..index + 1, count: 0 });
            let affected = index.saturating_sub(1)..(index + 1).min(self.items.len());
            if !affected.is_empty() {
                self.layout_changes.push(TranscriptLayoutChange::RemeasureItems(affected));
            }
            if removed_was_tool
                || index
                    .checked_sub(1)
                    .and_then(|i| self.items.get(i))
                    .is_some_and(TranscriptItem::continues_activity_group)
                || self.items.get(index).is_some_and(TranscriptItem::continues_activity_group)
            {
                let mut start = index;
                while start > 0 && self.items.get(start - 1).is_some_and(TranscriptItem::continues_activity_group) {
                    start -= 1;
                }
                let mut end = index;
                while self.items.get(end).is_some_and(TranscriptItem::continues_activity_group) {
                    end += 1;
                }
                if start < end {
                    self.layout_changes.push(TranscriptLayoutChange::RemeasureItems(start..end));
                }
            }
            if let Some(turn_id) = removed_work_turn_id.as_deref() {
                self.refresh_turn_work_summary(turn_id);
            }
        }
    }

    /// Consecutive, turn-compatible tool rows form a presentation group.
    /// Changes that draw nothing sit between them without ending it.
    pub fn activity_group(&self, index: usize) -> Option<Range<usize>> {
        if !self.items.get(index).is_some_and(|item| item.activity_grouped) {
            return None;
        }
        let start = self.activity_group_start_for(index)?;
        let span = self.items.get(start)?.activity_group_summary.span;
        Some(start..start.saturating_add(usize::from(span)).min(self.items.len()))
    }

    pub(super) fn activity_group_start_for(&self, index: usize) -> Option<usize> {
        if !self.items.get(index).is_some_and(|item| item.is_tool()) {
            return None;
        }
        if let Some(start) = self.trailing_tool_group_start
            && index >= start
        {
            return Some(start);
        }
        let mut start = index;
        while start > 0
            && self
                .items
                .get(start)
                .is_some_and(|item| item.activity_grouped && !item.activity_group_head)
        {
            start -= 1;
        }
        Some(start)
    }

    /// Partition the groups again after a change row starts or stops drawing
    /// its own card.
    pub(super) fn regroup_activity(&mut self) {
        self.rebuild_activity_group_flags();
        self.refresh_trailing_tool_group_start();
        self.remeasure();
    }

    pub(super) fn rebuild_activity_group_flags(&mut self) {
        let mut start = 0;
        while start < self.items.len() {
            if !self.items.get(start).is_some_and(|item| item.is_tool()) {
                if let Some(item) = self.items.get_mut(start) {
                    item.activity_grouped = false;
                    item.activity_group_head = false;
                    item.activity_expanded = false;
                    item.activity_group_summary = ActivityGroupSummary::default();
                }
                start += 1;
                continue;
            }

            let mut identity = ActivityGroupIdentity::default();
            if let Some(item) = self.items.get(start) {
                identity.include(item);
            }
            let mut end = start + 1;
            let mut tools = 1;
            for (index, item) in self.items.iter().enumerate().skip(end) {
                if item.is_tool() && identity.accepts(item) {
                    identity.include(item);
                    tools += 1;
                    end = index + 1;
                } else if !item.is_hidden_change() {
                    break;
                }
            }
            // A reader-opened row carries into the group disclosure when it
            // was standalone or is alone now; singleton command rows are
            // grouped from birth, so their own `expanded` must count too.
            let expanded = self.items.get(start).is_some_and(|item| {
                item.activity_expanded || (item.expanded && (!item.activity_grouped || tools == 1))
            });
            let summary = ActivityGroupSummary {
                span: u16::try_from(end - start).unwrap_or(u16::MAX),
                total: u16::try_from(tools).unwrap_or(u16::MAX),
            };
            // Command rows are grouped from birth, even alone, so joining
            // rows never flip the head's presentation and shift layout.
            let grouped = tools > 1 || self.items.get(start).is_some_and(TranscriptItem::is_command_run_row);
            for index in start..end {
                if let Some(item) = self.items.get_mut(index) {
                    item.activity_grouped = grouped;
                    item.activity_group_head = grouped && index == start;
                    item.activity_expanded = grouped && expanded;
                    item.activity_group_summary = if index == start {
                        summary
                    } else {
                        ActivityGroupSummary::default()
                    };
                }
            }
            start = end;
        }
    }

    pub(super) fn refresh_trailing_tool_group_start(&mut self) {
        let last = self.items.iter().rposition(|item| !item.is_hidden_change());
        let Some(mut start) = last.filter(|index| self.items.get(*index).is_some_and(TranscriptItem::is_tool)) else {
            self.trailing_tool_group_start = None;
            self.trailing_tool_group_identity = ActivityGroupIdentity::default();
            return;
        };
        while start > 0
            && self
                .items
                .get(start)
                .is_some_and(|item| item.activity_grouped && !item.activity_group_head)
        {
            start -= 1;
        }
        self.trailing_tool_group_start = Some(start);
        self.trailing_tool_group_identity = ActivityGroupIdentity::default();
        for item in self.items.range(start..).filter(|item| item.is_tool()) {
            self.trailing_tool_group_identity.include(item);
        }
    }

    pub fn toggle_tool(&mut self, id: &str) {
        let last_index = self.items.len().checked_sub(1);
        let index = last_index
            .filter(|index| self.items.get(*index).is_some_and(|item| item.id == id && item.is_tool()))
            .or_else(|| self.items.iter().rposition(|item| item.id == id && item.is_tool()));
        if let Some(index) = index {
            let group = self.activity_group(index);
            let opened = if let Some(item) = self.items.get_mut(index) {
                item.expanded.toggle();
                item.expanded
            } else {
                false
            };
            // Opening a grouped member reveals its group too; otherwise a
            // grouped-from-birth singleton would toggle invisibly.
            let remeasure = if opened && let Some(range) = group {
                for group_index in range.clone() {
                    if let Some(item) = self.items.get_mut(group_index) {
                        item.activity_expanded = true;
                    }
                }
                range
            } else {
                index..index + 1
            };
            self.bump_revision();
            self.layout_changes.push(TranscriptLayoutChange::PauseFollowingTail);
            self.layout_changes.push(TranscriptLayoutChange::RemeasureItems(remeasure));
        }
    }

    /// Reveal the full shell command behind a tool row's short command preview.
    /// The row stays expanded: only the command's own height changes, so the
    /// following transcript still needs a remeasure and tail follow pause.
    pub fn toggle_tool_command(&mut self, id: &str) {
        if let Some(index) = self.items.iter().rposition(|item| item.id == id && item.is_tool()) {
            if let Some(item) = self.items.get_mut(index) {
                item.command_expanded.toggle();
            }
            self.bump_revision();
            self.layout_changes.push(TranscriptLayoutChange::PauseFollowingTail);
            self.layout_changes
                .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        }
    }

    /// Expand one tool row's inline output tail into a wrapped, vertically
    /// scrollable code view so long single-line output can be read in place.
    pub fn toggle_tool_output(&mut self, id: &str) {
        if let Some(index) = self.items.iter().rposition(|item| item.id == id && item.is_tool()) {
            if let Some(item) = self.items.get_mut(index) {
                item.output_expanded.toggle();
            }
            self.bump_revision();
            self.layout_changes.push(TranscriptLayoutChange::PauseFollowingTail);
            self.layout_changes
                .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        }
    }

    pub fn toggle_notice(&mut self, id: &str) {
        let last_index = self.items.len().checked_sub(1);
        let index = last_index
            .filter(|index| {
                self.items
                    .get(*index)
                    .is_some_and(|item| item.id == id && item.is_notice() && item.collapsible_details)
            })
            .or_else(|| {
                self.items
                    .iter()
                    .rposition(|item| item.id == id && item.is_notice() && item.collapsible_details)
            });
        if let Some(index) = index {
            if let Some(item) = self.items.get_mut(index) {
                item.expanded.toggle();
            }
            self.bump_revision();
            self.layout_changes.push(TranscriptLayoutChange::PauseFollowingTail);
            self.layout_changes
                .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        }
    }

    /// Expand or collapse the folded notices of a stacked callout. Folding is
    /// identity-free (members are immutable), so the head owns the state.
    pub fn toggle_notice_stack(&mut self, id: &str) {
        let index = self
            .items
            .iter()
            .rposition(|item| item.id == id && item.is_notice() && !item.notice_stack.is_empty());
        if let Some(index) = index {
            if let Some(item) = self.items.get_mut(index) {
                item.notice_stack_expanded.toggle();
            }
            self.bump_revision();
            self.layout_changes.push(TranscriptLayoutChange::PauseFollowingTail);
            self.layout_changes
                .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
        }
    }

    pub fn follow_latest(&mut self) {
        self.layout_changes.push(TranscriptLayoutChange::FollowLatest);
    }

    pub fn remeasure(&mut self) {
        // Consecutive full remeasures are redundant by construction: nothing
        // changed between them, so measuring twice yields the same layout.
        // Theme browsing, contrast drags, and font stepping enqueue bursts
        // while the transcript is unmounted (routes), and the consumer
        // applies every entry; collapsing the burst here keeps one probe per
        // drain instead of one per click.
        if !matches!(self.layout_changes.last(), Some(TranscriptLayoutChange::Remeasure)) {
            self.layout_changes.push(TranscriptLayoutChange::Remeasure);
        }
    }
}
