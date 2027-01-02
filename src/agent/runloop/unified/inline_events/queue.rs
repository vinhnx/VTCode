//! The run loop's prompt queue, over the shared core in `vtcode_ui::tui::queue`.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

use vtcode_ui::tui::app::{InlineHandle, InlineMessageKind, InlineSegment, InlineTextStyle, SubmittedInput};
use vtcode_ui::tui::queue::{
    MAX_QUEUED_INPUTS, QueuedInput, pop_next_submission, push_capped, queue_snapshot, retag_pending_primary_agent,
};

use crate::agent::runloop::unified::state::CtrlCState;

/// Prompts that wait for their own turn, oldest first.
///
/// Changes reach the TUI with [`Self::flush`], so a batch of them publishes one
/// snapshot and not a row of partial ones that make optimistic rows flicker.
#[derive(Default)]
pub(crate) struct InputQueue {
    pub(in crate::agent::runloop::unified) entries: VecDeque<QueuedInput>,
    /// Run the newest entry next, once.
    prefer_latest: bool,
    /// An interrupt ended the turn these entries waited for. They stay visible
    /// and wait for the next submission of the user.
    paused: bool,
    unpublished: bool,
    /// Oldest entries the cap discarded since the last warning.
    dropped: usize,
}

impl InputQueue {
    pub(crate) fn push(&mut self, input: SubmittedInput, primary_agent: Option<String>) {
        self.dropped += push_capped(&mut self.entries, QueuedInput::new(input, primary_agent));
        self.unpublished = true;
    }

    pub(crate) fn take_next(&mut self) -> Option<QueuedInput> {
        self.unpublished = true;
        pop_next_submission(&mut self.entries, &mut self.prefer_latest)
    }

    pub(crate) fn prefer_latest_next(&mut self) {
        self.prefer_latest = !self.entries.is_empty();
    }

    /// When the newest entry was queued, to tell it from a newer pending steer.
    pub(crate) fn last_queued_at(&self) -> Option<Instant> {
        self.entries.iter().filter_map(|queued| queued.queued_at).max()
    }

    /// Remove the newest entry with this row text. A miss changes nothing but
    /// still publishes, so an orphaned row cannot linger on screen.
    pub(crate) fn remove_text(&mut self, text: &str) {
        self.unpublished = true;
        let position = self
            .entries
            .iter()
            .rposition(|queued| queued.input.text == text || queued.display_label() == text);
        if let Some(position) = position {
            self.remove_at(position);
        }
    }

    /// Remove the entry with this id. Returns whether there was one.
    pub(crate) fn remove_id(&mut self, entry_id: &str) -> bool {
        let position = self.entries.iter().position(|queued| queued.entry_id() == entry_id);
        if let Some(position) = position {
            self.remove_at(position);
        }
        position.is_some()
    }

    fn remove_at(&mut self, position: usize) {
        self.entries.remove(position);
        self.prefer_latest = false;
        self.paused &= !self.entries.is_empty();
        self.unpublished = true;
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.prefer_latest = false;
        self.paused = false;
        self.unpublished = true;
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.paused
    }

    pub(crate) fn resume(&mut self) {
        self.paused = false;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Keep the entries after an interrupt, paused. Returns how many there are.
    pub(crate) fn pause(&mut self) -> usize {
        self.prefer_latest = false;
        self.paused = !self.entries.is_empty();
        self.unpublished = true;
        self.entries.len()
    }

    /// Move entries tagged with the agent `previous` to `agent`.
    pub(crate) fn retag(&mut self, previous: &str, agent: &str) {
        self.unpublished |= retag_pending_primary_agent(&mut self.entries, previous, agent);
    }

    /// Show the queue, merged with the pending steers, if it changed.
    pub(crate) fn flush(&mut self, handle: &InlineHandle, steers: &CtrlCState) {
        let dropped = std::mem::take(&mut self.dropped);
        if dropped > 0 {
            let text = format!(
                "Queue full (cap {MAX_QUEUED_INPUTS}): dropped {dropped} older queued input(s); kept the newest {}.",
                self.entries.len()
            );
            let style = Arc::new(InlineTextStyle::default());
            handle.append_line(InlineMessageKind::Warning, vec![InlineSegment { text, style }]);
        }
        if std::mem::take(&mut self.unpublished) {
            steers.publish_merged_with_queue(handle, queue_snapshot(&self.entries));
        }
    }
}

#[cfg(test)]
mod tests;
