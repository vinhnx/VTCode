use std::collections::HashMap;

use super::*;

impl Transcript {
    pub(in crate::desktop) fn set_pending_tool_output(&mut self, id: &str, pending: Option<PendingToolOutput>) {
        if let Some(index) = self.position_by_id(id)
            && let Some(item) = self.items.get_mut(index)
        {
            item.pending_tool_output = pending;
        }
    }

    pub(in crate::desktop) fn set_output_identity(&mut self, id: &str, output_id: Option<&str>) {
        if let Some(index) = self.position_by_id(id)
            && let Some(item) = self.items.get_mut(index)
            && item.output_item_id.as_deref() != output_id
        {
            // The identity says whether the command went to the background,
            // which the Activity projection reads.
            item.output_item_id = output_id.map(str::to_owned);
            self.bump_revision();
        }
    }
    /// Attach or replace human-projected output and remeasure an expanded transcript row.
    pub fn set_output(&mut self, id: &str, output: Option<SharedString>) {
        if let Some(index) = self.position_by_id(id) {
            if let Some(item) = self.items.get_mut(index) {
                if item.output != output {
                    // Activity rows read `has_output`, so only the none↔some
                    // boundary matters to them. Streaming text deltas keep
                    // the Activity projection cache warm.
                    let activity_affecting = item.output.is_none() != output.is_none();
                    item.output = output;
                    let expanded = item.expanded;
                    if activity_affecting {
                        self.bump_revision();
                    } else {
                        self.bump_output_revision();
                    }
                    if expanded {
                        self.layout_changes
                            .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
                    }
                }
            }
        }
    }

    pub fn set_output_truncated(&mut self, id: &str, truncated: bool) {
        if let Some(index) = self.position_by_id(id)
            && let Some(item) = self.items.get_mut(index)
            && item.output_truncated != truncated
        {
            item.output_truncated = truncated;
            let expanded = item.expanded;
            self.bump_output_revision();
            if expanded {
                self.layout_changes
                    .push(TranscriptLayoutChange::RemeasureItems(index..index + 1));
            }
        }
    }

    pub fn set_tool_call_id(&mut self, id: &str, tool_call_id: &str) {
        if let Some(index) = self.position_by_id(id)
            && let Some(item) = self.items.get_mut(index)
        {
            item.tool_call_id = Some(tool_call_id.to_owned());
        }
    }

    /// Follow the user's approval of one call. Its run time counts from the
    /// decision, not from when the call was proposed.
    pub fn set_awaiting_approval(&mut self, tool_call_id: &str, awaiting: bool) {
        let Some(item) = self
            .items
            .iter_mut()
            .rev()
            .find(|item| item.tool_call_id.as_deref() == Some(tool_call_id))
        else {
            return;
        };
        if item.awaiting_approval == awaiting || !item.is_running_tool() {
            return;
        }
        item.awaiting_approval = awaiting;
        item.run_clock = (!awaiting).then(RunClock::start);
        self.bump_revision();
    }
}

/// One memoized output tail for an expanded transcript tool row.
///
/// Stored in a row-id-keyed map on the view; the entry is valid only at
/// `transcript_revision`, and the resolver prunes stale entries on every
/// miss so the map only ever holds current-revision tails.
#[derive(Clone, Debug)]
pub(crate) struct ToolTailCacheEntry {
    pub(super) transcript_revision: u64,
    pub(super) tail: SharedString,
}

/// Current-revision memoized tail without touching the output text, so a
/// cache hit never clones the (potentially large) source output.
pub(crate) fn cached_tool_tail(
    cache: &HashMap<String, ToolTailCacheEntry>,
    id: &str,
    revision: u64,
) -> Option<SharedString> {
    cache
        .get(id)
        .filter(|entry| entry.transcript_revision == revision)
        .map(|entry| entry.tail.clone())
}

/// Memoized output tail for one expanded transcript tool row. Pure in its
/// inputs so unit tests can pin the hit/miss/prune contract without a
/// window; entries from older revisions are pruned on every miss so the
/// map only holds tails for currently expanded rows.
pub(crate) fn resolve_tool_tail(
    id: &str,
    output: &SharedString,
    revision: u64,
    command: bool,
    cache: &mut HashMap<String, ToolTailCacheEntry>,
) -> SharedString {
    use crate::desktop::output_tail::{compact_output_tail, display_output_tail};

    if let Some(tail) = cached_tool_tail(cache, id, revision) {
        return tail;
    }
    let tail = if command {
        display_output_tail(output)
    } else {
        compact_output_tail(output)
    };
    cache.retain(|_, entry| entry.transcript_revision == revision);
    let _previous =
        cache.insert(id.to_string(), ToolTailCacheEntry { transcript_revision: revision, tail: tail.clone() });
    tail
}
