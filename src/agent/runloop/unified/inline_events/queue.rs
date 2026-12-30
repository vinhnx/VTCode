//! Run-loop adapter over the shared queue core in
//! `vtcode_ui::tui::queue`.
//!
//! The queue implementation itself (entry type, cap, FIFO drain) lives in
//! `vtcode-ui` so the TUI mirror, this run loop, and the desktop service
//! share one implementation. This file keeps only the run-loop-specific
//! state: pause-after-interrupt, latest-promotion, dropped-input notices,
//! and merged publication with pending-steer rows.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

use vtcode_ui::tui::app::{InlineHandle, InlineMessageKind, InlineSegment, InlineTextStyle, SubmittedInput};

use crate::agent::runloop::unified::state::CtrlCState;

pub(crate) use vtcode_ui::tui::queue::{
    MAX_QUEUED_INPUTS, QueuedInput, pop_next_submission, push_capped, retag_pending_primary_agent,
};

pub(crate) struct InlineQueueState<'a> {
    handle: &'a InlineHandle,
    queued_inputs: &'a mut VecDeque<QueuedInput>,
    prefer_latest_once: &'a mut bool,
    /// Preserved-but-paused after an interrupt consumed a running turn:
    /// entries stay in the overlay but must not auto-dispatch until a fresh
    /// user submission resumes the queue (`resume`). Session-owned so the
    /// pause survives the per-poll rebuild of this state, like
    /// `prefer_latest_once`.
    paused: &'a mut bool,
    /// When true, the TUI overlay is stale relative to `queued_inputs` and
    /// needs `flush_sync`. Deferred so a drain of N QueueSubmit events does
    /// not publish N partial snapshots that make optimistic UI entries
    /// flicker out of existence between acknowledgements.
    sync_dirty: bool,
    /// Oldest inputs discarded by the soft cap since the last warning.
    /// Coalesced so a paste-storm emits one notice, not one per drop.
    dropped_since_notice: usize,
    /// Shared pending-steer registry, required at construction so no
    /// call site can silently fall back to queue-only publication (which
    /// would wipe visible steer rows). Unit constructions pass `None`
    /// explicitly when they exercise queue-only sync.
    steer_state: Option<Arc<CtrlCState>>,
}

impl<'a> InlineQueueState<'a> {
    pub(crate) fn new(
        handle: &'a InlineHandle,
        queued_inputs: &'a mut VecDeque<QueuedInput>,
        prefer_latest_once: &'a mut bool,
        paused: &'a mut bool,
        steer_state: Option<Arc<CtrlCState>>,
    ) -> Self {
        Self {
            handle,
            queued_inputs,
            prefer_latest_once,
            paused,
            sync_dirty: false,
            dropped_since_notice: 0,
            steer_state,
        }
    }

    pub(crate) fn push(&mut self, input: SubmittedInput, primary_agent: Option<String>) {
        self.dropped_since_notice += push_capped(self.queued_inputs, QueuedInput::new(input, primary_agent));
        self.mark_sync_dirty();
    }

    /// Pop the next queued submission for its own turn in FIFO order. See
    /// the shared queue core's `pop_next_submission` for the drain contract.
    pub(crate) fn take_next_submission(&mut self) -> Option<QueuedInput> {
        let result = pop_next_submission(self.queued_inputs, self.prefer_latest_once);
        self.mark_sync_dirty();
        result
    }

    pub(crate) fn prefer_latest_next(&mut self) {
        *self.prefer_latest_once = !self.queued_inputs.is_empty();
    }

    /// Newest enqueue instant in the queue, for routing a queue-edit
    /// gesture to the newest visible row (queued input vs pending steer).
    pub(crate) fn last_queued_at(&self) -> Option<Instant> {
        self.queued_inputs.iter().filter_map(|queued| queued.queued_at).max()
    }

    /// Remove the newest queued input matching the row text the UI popped
    /// for editing. A miss (optimistic row not yet drained, or the newest
    /// row is a pending steer the caller retires separately) leaves the
    /// queue untouched instead of popping an unrelated message, but still
    /// reconciles the mirror so an orphaned overlay row cannot linger.
    pub(crate) fn edit_queued_text(&mut self, text: &str) -> bool {
        let Some(position) = self
            .queued_inputs
            .iter()
            .rposition(|queued| queued.input.text == text || queued.display_label() == text)
        else {
            self.mark_sync_dirty();
            return false;
        };
        self.remove_queued_at(position);
        true
    }

    /// Remove the queued input carrying this stable entry id, for
    /// queue-edit gestures that popped an acknowledged snapshot row. A
    /// miss (optimistic local id, already dispatched) leaves the queue
    /// untouched and reports `false` so the caller can fall back to text
    /// routing.
    pub(crate) fn edit_entry_id(&mut self, entry_id: &str) -> bool {
        let Some(position) = self.queued_inputs.iter().position(|queued| queued.entry_id() == entry_id) else {
            return false;
        };
        self.remove_queued_at(position);
        true
    }

    fn remove_queued_at(&mut self, position: usize) {
        self.queued_inputs.remove(position);
        *self.prefer_latest_once = false;
        if self.queued_inputs.is_empty() {
            *self.paused = false;
        }
        self.mark_sync_dirty();
    }

    /// Drop every queued input at the user's request.
    pub(crate) fn clear(&mut self) {
        self.queued_inputs.clear();
        *self.prefer_latest_once = false;
        *self.paused = false;
        self.mark_sync_dirty();
    }

    /// Whether the preserved queue is paused after an interrupt. While
    /// paused, entries stay visible in the overlay but the driver must not
    /// auto-dispatch them; a fresh submission resumes via [`Self::resume`].
    pub(crate) fn is_paused(&self) -> bool {
        *self.paused
    }

    /// Resume auto-dispatch of an interrupt-preserved queue. Called when a
    /// fresh user submission (direct plain text or Ctrl+Enter-on-empty)
    /// takes ownership of the next turn boundary again.
    pub(crate) fn resume(&mut self) {
        *self.paused = false;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.queued_inputs.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.queued_inputs.len()
    }

    /// Preserve queued inputs across an interrupt and pause auto-dispatch:
    /// reset any one-shot latest-promotion without dropping user-queued
    /// work, and keep the entries visible-but-idle until the next user
    /// submission resumes them. Returns the preserved count so the
    /// interrupt notice can report it instead of silently clearing (or
    /// silently running) the queue.
    pub(crate) fn preserve_on_interrupt(&mut self) -> usize {
        *self.prefer_latest_once = false;
        *self.paused = !self.queued_inputs.is_empty();
        self.mark_sync_dirty();
        self.queued_inputs.len()
    }

    /// Publish the authoritative FIFO to the TUI overlay if it is stale.
    ///
    /// Call this once after a drain batch (and before dispatching a queued
    /// submission) so the overlay sees one consistent snapshot instead of
    /// N partial ones that race against optimistic UI entries. Also emits one
    /// coalesced warning when the soft cap discarded older inputs.
    pub(crate) fn flush_sync(&mut self) {
        self.notice_dropped_inputs();
        if !self.sync_dirty {
            return;
        }
        self.sync_dirty = false;
        self.sync_handle_queue();
    }

    fn notice_dropped_inputs(&mut self) {
        if self.dropped_since_notice == 0 {
            return;
        }
        let dropped = self.dropped_since_notice;
        self.dropped_since_notice = 0;
        let message = format!(
            "Queue full (cap {MAX_QUEUED_INPUTS}): dropped {dropped} older queued input(s); kept the newest {kept}.",
            kept = self.queued_inputs.len()
        );
        self.handle.append_line(
            InlineMessageKind::Warning,
            vec![InlineSegment {
                text: message,
                style: Arc::new(InlineTextStyle::default()),
            }],
        );
    }

    fn mark_sync_dirty(&mut self) {
        self.sync_dirty = true;
    }

    fn sync_handle_queue(&self) {
        if let Some(steer_state) = &self.steer_state {
            steer_state
                .publish_merged_with_queue(self.handle, vtcode_ui::tui::queue::queue_snapshot(self.queued_inputs));
        } else {
            self.handle.set_queued_inputs(
                vtcode_ui::tui::queue::queue_snapshot(self.queued_inputs)
                    .into_iter()
                    .map(|(_, entry)| entry)
                    .collect(),
            );
        }
    }
}

#[cfg(test)]
mod tests;
