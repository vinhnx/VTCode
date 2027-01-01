mod edit_metadata;
mod turn;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;

use gpui_kit::SharedString;
use vtcode_exec_events::AppPreviewItem;

mod activity;
mod activity_digest;
mod activity_verbs;
mod interaction;
use interaction::ActivityGroupIdentity;
mod item;
mod live_turn;
mod output;
mod recorded;
mod request_card;
mod session_poll;
mod tool_summary;
mod types;
mod user_attachments;
pub(super) use activity_digest::{ActivityDigest, ActivityDigestCache};
pub(super) use activity_verbs::{
    edit_target, read_file_path, split_tool_title_verb, title_in_state, tool_category, tool_row_gist,
};
pub(super) use item::{EditTotals, PendingToolOutput, SessionPollRun, TranscriptItem};
pub(super) use live_turn::LiveTurn;
pub(super) use output::{ToolTailCacheEntry, cached_tool_tail, resolve_tool_tail};
pub(super) use recorded::RecordedScope;
pub(super) use session_poll::{SessionPollKey, session_poll_key, title_with_poll_count};
pub(super) use tool_summary::{activity_details_summary, activity_output_text, activity_payload, activity_text};
pub(super) use turn::{TurnWorkSummary, humanize_elapsed};
pub(super) use types::{
    ActivityGroupSummary, ActivityState, ArchivedPhase, DiffCard, DiffFile, DiffFileKind, NoticePayload,
    NoticeSeverity, RunClock, TranscriptLayoutChange, TranscriptRole, TurnFile, status,
};
pub(super) use user_attachments::UserAttachment;
pub(super) use vtcode_commons::activity_summary::ToolCategory;
pub(super) use vtcode_commons::tool_headlines::harness_is_user_visible;

pub(super) const MAX_TRANSCRIPT_ITEMS: usize = 2_000;

/// Rows larger than this are re-parsed at most once per
/// `STREAMING_PREPARE_INTERVAL` while still growing; smaller rows always
/// parse immediately (their parse cost is negligible and tests/rendering
/// expect fresh projections every frame).
const STREAMING_PREPARE_MIN_BYTES: usize = 8 * 1024;
const STREAMING_PREPARE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// Owns transcript rows and queues the minimal layout changes for the view.
#[derive(Default)]
pub(super) struct Transcript {
    items: VecDeque<TranscriptItem>,
    /// Row id -> deque index, kept in sync by every structural mutation
    /// (push, evict, prepend, remove, clear). Turns `position_by_id` from a
    /// reverse linear scan over up to 2,000 rows into an O(1) lookup on the
    /// streaming hot path. Duplicate ids (should not occur) resolve to the
    /// newest row, matching the old reverse scan.
    index_by_id: HashMap<String, usize>,
    layout_changes: Vec<TranscriptLayoutChange>,
    layout_initialized: bool,
    /// Head index of the trailing consecutive tool group, including single-row groups.
    trailing_tool_group_start: Option<usize>,
    trailing_tool_group_identity: ActivityGroupIdentity,
    /// Bumped on every mutation of `items` so derived projections (palette
    /// search, output viewer) can memoize per revision instead of
    /// rescanning per frame. Layout-queue-only changes (`take_layout_changes`,
    /// `follow_latest`, `remeasure`) do not bump: they never alter rows.
    /// A spurious bump only costs one recompute; a missing bump is a
    /// stale-projection bug, so new `&mut self` methods that touch `items`
    /// must call `bump_revision`.
    revision: u64,
    /// Coarser sibling of `revision` that only changes when a row's activity
    /// meaning changes (title, status, category, output presence). Pure output
    /// text deltas bump `revision` but not this counter, so the Activity
    /// projection is not rebuilt for every PTY chunk of a streaming command.
    activity_revision: u64,
    /// Absorbed session-poll call ids → surviving row id, so a merged wait's
    /// later output still lands on the survivor.
    coalesced_call_rows: HashMap<String, String>,
    /// Inclusive range of deque indices that may contain a `render_dirty`
    /// row. `prepare_visible` scans only this window instead of all
    /// `MAX_TRANSCRIPT_ITEMS` rows every frame; structural mutations widen
    /// it conservatively (eviction shifts indices down by one, so the
    /// window starts at 0). `None` means no row is dirty.
    dirty_range: Option<Range<usize>>,
    /// Turn of the last applied edit that eviction removed. Rows leave oldest
    /// first, so no other turn on screen can have lost one.
    evicted_edit_turn: Option<recorded::RowTurn>,
    /// Request of the newest turn; turns the agent starts next belong to it.
    current_request: Option<SharedString>,
}

impl Transcript {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn remaining_capacity(&self) -> usize {
        MAX_TRANSCRIPT_ITEMS.saturating_sub(self.items.len())
    }

    /// Current mutation generation of `items`; see the `revision` field docs.
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn activity_revision(&self) -> u64 {
        self.activity_revision
    }

    fn bump_revision(&mut self) {
        // Wrapping is deliberate: the counter is a cache key, not a count.
        // A collision needs 2^64 mutations without an intervening cache read.
        self.revision = self.revision.wrapping_add(1);
        self.activity_revision = self.activity_revision.wrapping_add(1);
    }

    /// Bump only the general revision for output-text changes. Activity rows
    /// read output *presence*, which this mutation does not change; callers
    /// that cross the none↔some boundary must use `bump_revision` instead.
    fn bump_output_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn get(&self, index: usize) -> Option<&TranscriptItem> {
        self.items.get(index)
    }

    pub(super) fn position_by_id(&self, id: &str) -> Option<usize> {
        if let Some(&index) = self.index_by_id.get(id)
            && self.items.get(index).is_some_and(|item| item.id == id)
        {
            return Some(index);
        }
        // Index miss (or stale entry after a missed structural update):
        // fall back to the reverse scan so behavior never regresses.
        self.items.iter().rposition(|item| item.id == id)
    }

    /// Rebuild `index_by_id` from scratch. Used after bulk structural
    /// changes (prepend) where per-row shifts would cost more than a rebuild.
    fn rebuild_index(&mut self) {
        self.index_by_id.clear();
        for (index, item) in self.items.iter().enumerate() {
            let _ = self.index_by_id.insert(item.id.clone(), index);
        }
    }

    /// Prepare render projections for every row whose text changed since
    /// the last preparation. Streaming appends only set `render_dirty`;
    /// the render path calls this once per frame so N deltas in one tick
    /// cost one Markdown parse instead of N.
    ///
    /// Returns how long until a throttled row may be prepared. The caller must
    /// draw again then: the stream may have ended, so no event will ask for it.
    pub fn prepare_visible(&mut self) -> Option<std::time::Duration> {
        let range = self.dirty_range.take()?;
        let end = range.end.min(self.items.len());
        let start = range.start.min(end);
        let mut remaining: Option<Range<usize>> = None;
        let mut retry_after: Option<std::time::Duration> = None;
        for index in start..end {
            let Some(item) = self.items.get_mut(index) else {
                continue;
            };
            if !item.render_dirty {
                continue;
            }
            // Throttle: a large row that is still streaming is re-parsed at
            // most once per `STREAMING_PREPARE_INTERVAL` instead of every
            // frame.
            let wait = item
                .prepared_at
                .and_then(|at| STREAMING_PREPARE_INTERVAL.checked_sub(at.elapsed()))
                .filter(|_| {
                    item.text.len() > STREAMING_PREPARE_MIN_BYTES && item.prepared_len > STREAMING_PREPARE_MIN_BYTES
                });
            if let Some(wait) = wait {
                retry_after = Some(retry_after.map_or(wait, |earlier| earlier.min(wait)));
                remaining = Some(match remaining {
                    Some(r) => r.start..index + 1,
                    None => index..index + 1,
                });
                continue;
            }
            item.prepare_render_content();
        }
        if let Some(r) = remaining {
            // Keep throttled rows (and anything after them) for a later
            // frame; rows before `r.start` were fully prepared.
            self.dirty_range = Some(r.start..end);
        }
        retry_after
    }

    /// Record that the row at `index` may need (re)preparation.
    fn mark_dirty(&mut self, index: usize) {
        self.dirty_range = Some(match self.dirty_range.take() {
            Some(r) => r.start.min(index)..(r.end.max(index + 1)),
            None => index..index + 1,
        });
    }

    /// Widen the dirty window to cover every row (used after structural
    /// shifts such as eviction, where indices move).
    fn mark_all_dirty(&mut self) {
        if !self.items.is_empty() {
            self.dirty_range = Some(0..self.items.len());
        }
    }

    /// Rows in chronological order.
    pub fn items(&self) -> impl DoubleEndedIterator<Item = &TranscriptItem> {
        self.items.iter()
    }

    /// Rows newest first, for reverse projections such as palette search.
    pub fn items_newest_first(&self) -> impl Iterator<Item = &TranscriptItem> {
        self.items().rev()
    }

    pub fn take_layout_changes(&mut self) -> Vec<TranscriptLayoutChange> {
        if !self.layout_initialized {
            self.layout_initialized = true;
            self.layout_changes.clear();
            return vec![TranscriptLayoutChange::Reset(self.items.len())];
        }
        if self
            .layout_changes
            .iter()
            .any(|change| matches!(change, TranscriptLayoutChange::Reset(_)))
        {
            self.layout_changes.clear();
            return vec![TranscriptLayoutChange::Reset(self.items.len())];
        }
        std::mem::take(&mut self.layout_changes)
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.index_by_id.clear();
        self.dirty_range = None;
        self.evicted_edit_turn = None;
        self.layout_changes.clear();
        self.trailing_tool_group_start = None;
        self.trailing_tool_group_identity = ActivityGroupIdentity::default();
        self.coalesced_call_rows.clear();
        self.layout_changes.push(TranscriptLayoutChange::Reset(0));
        self.bump_revision();
    }

    pub fn push(&mut self, item: TranscriptItem) {
        self.push_inner(item, true);
    }

    /// Replace the transcript with items whose render projections were prepared off the UI thread.
    pub(super) fn replace_prepared(&mut self, items: Vec<TranscriptItem>) {
        self.clear();
        for item in items {
            self.push_inner(item, false);
        }
    }

    fn push_inner(&mut self, mut item: TranscriptItem, prepare_render_content: bool) {
        if prepare_render_content {
            item.prepare_render_content();
        }
        // Consecutive ephemeral notices collapse into one announcement. The
        // head keeps its own body behind a Details CTA; folded entries surface
        // through a count CTA, so a blocked turn reads as one callout instead
        // of a wall of near-identical rows.
        if item.can_fold_notice() {
            let head_index = self.items.len().checked_sub(1);
            let foldable = head_index
                .and_then(|index| self.items.get(index))
                .is_some_and(TranscriptItem::can_fold_notice);
            if let Some(index) = head_index.filter(|_| foldable)
                && let Some(head) = self.items.get_mut(index)
            {
                let payload = NoticePayload {
                    id: item.id,
                    title: item.title.clone(),
                    text: item.text.clone().into(),
                    severity: item.notice_severity,
                    markdown: item.notice_markdown,
                    is_compaction: item.is_compaction,
                };
                // A folded notice has no row of its own to update by id.
                match head.notice_stack.iter_mut().find(|folded| folded.id == payload.id) {
                    Some(folded) => *folded = payload,
                    None => head.notice_stack.push(payload),
                }
                head.notice_severity = head.notice_severity.max(item.notice_severity);
                self.bump_revision();
                self.layout_changes
                    .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
                return;
            }
        }
        let item_is_tool = item.is_tool();
        // Restored rows arrive prepared; their start was never observed.
        if prepare_render_content && item.is_running_tool() {
            item.run_clock = Some(RunClock::start());
        }
        if item_is_tool {
            item.activity_group_summary = ActivityGroupSummary::ONE;
        } else {
            item.activity_group_summary = ActivityGroupSummary::default();
        }
        let evict_oldest = self.items.len() == MAX_TRANSCRIPT_ITEMS;
        let mut promoted_group_head = false;
        let mut rebuild_after_eviction = false;
        let mut evicted_work_turn_id = None;
        if evict_oldest {
            if let Some(removed) = self.items.pop_front() {
                let _ = self.index_by_id.remove(&removed.id);
                for index in self.index_by_id.values_mut() {
                    *index = index.saturating_sub(1);
                }
                // Every remaining row shifted down by one index; the dirty
                // window's indices are stale, so widen to cover all rows.
                self.mark_all_dirty();
                evicted_work_turn_id = removed.turn_id.clone();
                if recorded::applied_diff(&removed).is_some() {
                    self.evicted_edit_turn = Some(recorded::RowTurn::of(&removed));
                }
                if removed.session_poll.is_some() {
                    self.coalesced_call_rows.retain(|_, survivor| survivor != &removed.id);
                }
                if removed.turn_group_head {
                    self.promote_turn_group_head(removed.turn_id.as_deref());
                }
                if removed.activity_group_head {
                    let mut remaining_identity = ActivityGroupIdentity::default();
                    let members = usize::from(removed.activity_group_summary.span) - 1;
                    for member in self.items.iter().take(members).filter(|item| item.is_tool()) {
                        remaining_identity.include(member);
                        if remaining_identity.covers(&removed) {
                            break;
                        }
                    }
                    rebuild_after_eviction = !remaining_identity.covers(&removed);
                    let summary = ActivityGroupSummary {
                        span: removed.activity_group_summary.span - 1,
                        total: removed.activity_group_summary.total - 1,
                    };
                    if summary.total == 0 {
                        // The evicted head was a singleton group; a rebuild
                        // recomputes the following run's flags and summary.
                        rebuild_after_eviction = true;
                    } else if let Some(head) = self.items.front_mut().filter(|item| item.is_tool()) {
                        let grouped = summary.total > 1 || head.is_command_run_row();
                        head.activity_group_summary = summary;
                        head.activity_grouped = grouped;
                        head.activity_group_head = grouped;
                        head.activity_expanded = grouped && removed.activity_expanded;
                        promoted_group_head = true;
                    } else {
                        // The change of the evicted edit leads now; the group
                        // starts at the tool row after it.
                        rebuild_after_eviction = true;
                    }
                }
            }
            self.layout_changes
                .push(TranscriptLayoutChange::Splice { range: 0..1, count: 0 });
            if let Some(start) = self.trailing_tool_group_start {
                self.trailing_tool_group_start = Some(start.saturating_sub(1));
            }
        }
        if rebuild_after_eviction {
            self.rebuild_activity_group_flags();
            self.refresh_trailing_tool_group_start();
            self.remeasure();
        }
        if let Some(turn_id) = evicted_work_turn_id.as_deref() {
            self.refresh_turn_work_summary(turn_id);
        }
        let index = self.items.len();
        let extends_tool_group = item_is_tool
            && self.trailing_tool_group_start.is_some()
            && self.trailing_tool_group_identity.accepts(&item);
        let group_head = self.trailing_tool_group_start.filter(|_| extends_tool_group);
        if let Some(head_index) = group_head
            && let Some(head) = self.items.get_mut(head_index)
        {
            // A reader-opened singleton head stays visible as its group
            // forms; longer groups keep their explicit disclosure state.
            let head_was_singleton = head.activity_group_summary.total == 1;
            head.activity_group_summary.total += 1;
            head.activity_group_summary.span = u16::try_from(index + 1 - head_index).unwrap_or(u16::MAX);
            if head_was_singleton && head.expanded {
                head.activity_expanded = true;
            }
            head.activity_grouped = true;
            head.activity_group_head = true;
            item.activity_grouped = true;
            item.activity_expanded = head.activity_expanded;
            item.activity_group_summary = ActivityGroupSummary::default();
            // Hidden changes since the last tool row are inside the group now.
            for change in self.items.iter_mut().rev().take_while(|row| !row.is_tool()) {
                change.activity_grouped = true;
                change.activity_expanded = item.activity_expanded;
            }
        } else if item_is_tool && item.is_command_run_row() {
            // Command rows are grouped from birth, even alone, so the next
            // tool row only updates the shared header instead of flipping
            // this row's presentation and shifting layout. A row pushed
            // already reader-expanded stays visible inside its group.
            item.activity_grouped = true;
            item.activity_group_head = true;
            item.activity_expanded = item.expanded;
        }
        // A hidden change draws nothing, so the run before it stays open.
        let keeps_group = extends_tool_group || item.is_hidden_change();
        if item_is_tool {
            self.trailing_tool_group_start = Some(group_head.unwrap_or(index));
        } else if !keeps_group {
            self.trailing_tool_group_start = None;
        }
        if !keeps_group {
            self.trailing_tool_group_identity = ActivityGroupIdentity::default();
        }
        if item_is_tool {
            self.trailing_tool_group_identity.include(&item);
        }
        let pushed_turn_id = item.turn_id.clone();
        let _ = self.index_by_id.insert(item.id.clone(), index);
        if item.render_dirty {
            self.mark_dirty(index);
        }
        self.items.push_back(item);
        self.bump_revision();
        self.layout_changes
            .push(TranscriptLayoutChange::Splice { range: index..index, count: 1 });
        if promoted_group_head {
            self.layout_changes.push(TranscriptLayoutChange::RemeasureItems(0..1));
        }
        if let Some(head) = group_head {
            // A new tool row changes the shared group header and inserts only
            // one new row. Existing tool rows keep their measured geometry.
            if !promoted_group_head || head != 0 {
                self.layout_changes.push(TranscriptLayoutChange::RemeasureItems(head..head + 1));
            }
        }
        if let Some(turn_id) = pushed_turn_id.as_deref() {
            self.refresh_turn_work_summary(turn_id);
        }
    }

    fn promote_turn_group_head(&mut self, turn_id: Option<&str>) {
        let Some(turn_id) = turn_id else { return };
        if let Some(item) = self
            .items
            .iter_mut()
            .find(|item| item.turn_grouped && item.turn_id.as_deref() == Some(turn_id))
        {
            item.turn_group_head = true;
            self.layout_changes.push(TranscriptLayoutChange::Reset(self.items.len()));
        }
        self.refresh_turn_work_summary(turn_id);
    }

    /// Append streamed text to an existing row that holds exactly `offset`
    /// bytes, and return whether it did. A row that missed earlier text stays
    /// as it is until the next snapshot.
    pub fn extend_text(&mut self, id: &str, offset: usize, delta: &str) -> bool {
        let Some(index) = self.position_by_id(id) else {
            return false;
        };
        if delta.is_empty()
            || self
                .items
                .get(index)
                .is_none_or(|row| row.is_tool() || row.text.len() != offset)
        {
            return false;
        }
        self.append_in_place(index, delta);
        true
    }

    fn append_in_place(&mut self, index: usize, delta: &str) {
        let Some(row) = self.items.get_mut(index) else {
            return;
        };
        // `text` is a plain `String`: append in place (amortized
        // O(delta)) instead of copying the whole body per delta.
        row.text.push_str(delta);
        // Defer the Markdown parse to render (`prepare_visible`):
        // coalesced ticks can carry many deltas for this row, and only
        // the last one's projection is ever drawn.
        row.render_dirty = true;
        self.mark_dirty(index);
        self.bump_revision();
        self.layout_changes
            .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
    }

    /// Append an incremental text chunk to the row with this stable identity.
    pub fn append_text(&mut self, id: String, role: &str, title: SharedString, delta: &str) {
        if delta.is_empty() {
            return;
        }
        // Fast path for streaming: when the row already exists with the same
        // role and title, extend it in place instead of rebuilding a full item
        // and round-tripping through the upsert comparison. Tool rows keep the
        // general path so group summaries still update; new rows and role or
        // title changes do the same.
        let existing = self.position_by_id(&id);
        let same_row = existing
            .and_then(|index| self.items.get(index).map(|row| (index, row)))
            .filter(|(_, row)| !row.is_tool() && row.role == role && row.title == title)
            .map(|(index, _)| index);
        if let Some(index) = same_row {
            self.append_in_place(index, delta);
            return;
        }
        let mut text = existing
            .and_then(|index| self.items.get(index))
            .map_or_else(String::new, |item| item.text.clone());
        text.push_str(delta);
        self.upsert(TranscriptItem::new(id, role.to_string(), title, text));
    }

    pub fn upsert(&mut self, mut item: TranscriptItem) {
        if let Some(index) = self.position_by_id(&item.id) {
            let Some(existing) = self.items.get(index) else {
                return;
            };
            let role_changed = existing.role != item.role;
            let updated_is_tool = item.is_tool();
            let title_changed = existing.title != item.title;
            let text_changed = existing.text != item.text;
            let is_tool_update = updated_is_tool && existing.is_tool();
            let activity_status_changed = is_tool_update && existing.text.lines().next() != item.text.lines().next();
            let has_activity_status_changed = existing.has_activity_status != item.has_activity_status;
            let diff_changed = existing.diff != item.diff;
            let severity_changed = existing.notice_severity != item.notice_severity;
            let identity_changed = (existing.turn_id.is_none() && item.turn_id.is_some())
                || (existing.canonical_turn_id.is_none() && item.canonical_turn_id.is_some());
            let content_changed = role_changed
                || title_changed
                || text_changed
                || has_activity_status_changed
                || diff_changed
                || severity_changed
                || identity_changed;
            if !content_changed {
                // Merge in a scoped borrow; revision bumps and any group
                // repartition run after it ends.
                #[derive(Clone, Copy, PartialEq, Eq)]
                enum OutputMerge {
                    None,
                    BecamePresent,
                    Changed,
                }
                let (output_merge, metadata_changed, became_command_run, was_expanded) = {
                    let Some(existing) = self.items.get_mut(index) else {
                        return;
                    };
                    // Activity reads output *presence*, not its bytes. Mirroring
                    // `set_output`, only the none→some boundary invalidates the
                    // Activity projection; text deltas keep its cache warm.
                    let output_merge = if item.output.is_some() && existing.output != item.output {
                        let became_present = existing.output.is_none();
                        existing.output.clone_from(&item.output);
                        if became_present {
                            OutputMerge::BecamePresent
                        } else {
                            OutputMerge::Changed
                        }
                    } else {
                        OutputMerge::None
                    };
                    // Category/command may first appear on a later re-projection
                    // whose text is unchanged; merge them here so the stamp
                    // survives even when no content change remeasures the row.
                    let metadata_changed = (item.activity_category.is_some()
                        && existing.activity_category != item.activity_category)
                        || (item.command.is_some() && existing.command != item.command);
                    let became_command_run = metadata_changed
                        && !existing.is_command_run_row()
                        && (item.activity_category == Some(ToolCategory::Run) || item.command.is_some());
                    if item.activity_category.is_some() {
                        existing.activity_category = item.activity_category;
                    }
                    if item.command.is_some() {
                        existing.command.clone_from(&item.command);
                    }
                    (output_merge, metadata_changed, became_command_run, existing.expanded)
                };
                match output_merge {
                    OutputMerge::BecamePresent => self.bump_revision(),
                    OutputMerge::Changed => self.bump_output_revision(),
                    OutputMerge::None => {}
                }
                if metadata_changed {
                    self.bump_revision();
                    if was_expanded {
                        self.layout_changes
                            .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
                    }
                }
                if became_command_run {
                    // Late-stamped command identity can change the row's
                    // birth grouping; repartition once so flags agree.
                    self.rebuild_activity_group_flags();
                    self.refresh_trailing_tool_group_start();
                    self.layout_changes.push(TranscriptLayoutChange::Remeasure);
                }
                return;
            }

            self.bump_revision();
            let Some(existing) = self.items.get(index) else {
                return;
            };
            let group_head = activity_status_changed.then(|| self.activity_group_start_for(index)).flatten();
            // A first projection can arrive before invocation details (an
            // output delta ahead of its arguments); when this re-projection
            // first stamps command identity, birth grouping must re-decide.
            let became_command_run = updated_is_tool && !existing.is_command_run_row() && item.is_command_run_row();
            let was_hidden_change = existing.is_hidden_change();
            if text_changed || role_changed {
                // Defer the Markdown parse to render (`prepare_visible`),
                // matching `append_text`: snapshot updates arrive per tick
                // during streaming, but only the last projection before a
                // frame is ever drawn. Role changes must also re-derive the
                // projections, so they take the same deferred path.
                item.render_dirty = true;
            } else if !role_changed {
                item.markdown.clone_from(&existing.markdown);
                item.accessibility_text.clone_from(&existing.accessibility_text);
                item.has_list = existing.has_list;
                // The cloned projections may themselves be stale (the
                // existing row was dirtied by `append_text` and not yet
                // prepared); carry the flag so `prepare_visible` re-derives
                // them instead of rendering the stale clone forever.
                item.render_dirty = existing.render_dirty;
            }
            let running = item.is_running_tool();
            item.run_clock = match existing.run_clock {
                Some(clock) => Some(clock.observe(running)),
                None => (running && !existing.is_running_tool()).then(RunClock::start),
            };
            item.tool_call_id.clone_from(&existing.tool_call_id);
            item.awaiting_approval = running && existing.awaiting_approval;
            item.expanded = existing.expanded;
            // Per-surface disclosures are reader state, not projected content:
            // a streaming status/output update must not collapse a command or
            // output the reader deliberately opened.
            item.command_expanded = existing.command_expanded;
            item.output_expanded = existing.output_expanded;
            if item.is_notice() && existing.is_notice() {
                item.notice_is_diagnostic = existing.notice_is_diagnostic;
                item.is_compaction = existing.is_compaction;
                item.notice_stack.clone_from(&existing.notice_stack);
                item.notice_stack_expanded = existing.notice_stack_expanded;
            }
            item.completed_at.clone_from(&existing.completed_at);
            item.completed_elapsed.clone_from(&existing.completed_elapsed);
            if existing.turn_id.is_some() {
                item.turn_id.clone_from(&existing.turn_id);
            }
            if existing.canonical_turn_id.is_some() {
                item.canonical_turn_id.clone_from(&existing.canonical_turn_id);
            }
            item.canonical_item_id.clone_from(&existing.canonical_item_id);
            item.archived_final = existing.archived_final;
            item.archived_phase.clone_from(&existing.archived_phase);
            item.turn_group_head = existing.turn_group_head;
            item.turn_grouped = existing.turn_grouped;
            item.turn_group_expanded = existing.turn_group_expanded;
            item.turn_work.clone_from(&existing.turn_work);
            item.turn_files.clone_from(&existing.turn_files);
            item.turn_file_totals = existing.turn_file_totals;
            item.turn_files_incomplete = existing.turn_files_incomplete;
            item.request_id.clone_from(&existing.request_id);
            item.request_files.clone_from(&existing.request_files);
            item.changed_files_offset = existing.changed_files_offset;
            item.change_covered = existing.change_covered;
            item.activity_expanded = existing.activity_expanded;
            item.activity_grouped = existing.activity_grouped;
            item.activity_group_head = existing.activity_group_head;
            item.activity_group_summary = existing.activity_group_summary;
            item.output_truncated = existing.output_truncated;
            item.output_item_id.clone_from(&existing.output_item_id);
            item.pending_tool_output.clone_from(&existing.pending_tool_output);
            if item.output.is_none() {
                item.output.clone_from(&existing.output);
            }
            if item.activity_category.is_none() {
                item.activity_category = existing.activity_category;
            }
            if item.session_poll.is_none() {
                item.session_poll.clone_from(&existing.session_poll);
            }
            if item.session_poll.is_some() && item.app_previews.is_empty() {
                item.app_previews.clone_from(&existing.app_previews);
            }
            if item.tool_name.is_none() {
                item.tool_name.clone_from(&existing.tool_name);
            }
            if item.command.is_none() {
                item.command.clone_from(&existing.command);
            }
            if item.edit_path.is_none() {
                item.edit_path.clone_from(&existing.edit_path);
            }
            if item.subagent_ids.is_empty() {
                item.subagent_ids.clone_from(&existing.subagent_ids);
            }
            item.is_plan |= existing.is_plan;
            if item.read_path.is_none() {
                item.read_path.clone_from(&existing.read_path);
            }
            if item.edit_target.is_none() {
                item.edit_target.clone_from(&existing.edit_target);
            }
            let remeasure_row = role_changed
                || title_changed
                || has_activity_status_changed
                || diff_changed
                || severity_changed
                || if updated_is_tool {
                    activity_status_changed || (existing.expanded && text_changed)
                } else {
                    text_changed
                };
            let visibility_changed = was_hidden_change != item.is_hidden_change();
            let work_turn_id = item.turn_id.clone();
            // The replacement above may have cloned projections from a
            // still-dirty existing row; check the flag before replacing so
            // the dirty window covers it either way.
            let replacement_dirty = self.items.get(index).is_some_and(|row| row.render_dirty) || item.render_dirty;
            if let Some(existing) = self.items.get_mut(index) {
                *existing = item;
            }
            if replacement_dirty {
                self.mark_dirty(index);
            }
            if role_changed || (identity_changed && updated_is_tool) || became_command_run || visibility_changed {
                self.rebuild_activity_group_flags();
                self.refresh_trailing_tool_group_start();
                self.layout_changes.push(TranscriptLayoutChange::Remeasure);
            } else {
                if remeasure_row {
                    self.layout_changes
                        .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
                }
                if activity_status_changed
                    && let Some(head_index) = group_head
                    && head_index != index
                    && self.items.get(head_index).is_some_and(|head| head.activity_grouped)
                {
                    self.layout_changes
                        .push(TranscriptLayoutChange::RemeasureItems(head_index..head_index + 1));
                }
            }
            // A late tool row or file row can join an already grouped turn;
            // keep the header snapshot in step with its source rows.
            if let Some(turn_id) = work_turn_id.as_deref() {
                self.refresh_turn_work_summary(turn_id);
            }
        } else {
            self.push(item);
        }
    }
}

#[cfg(test)]
mod tests;
