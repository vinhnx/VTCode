//! Discarding queued work while a turn runs.
//!
//! The interaction loop applies queue edits between turns. Until then every
//! steer outcome republishes the cached queue snapshot, so a discarded row has
//! to leave the cache at send time or it comes back into view.

use std::sync::PoisonError;

use super::CtrlCState;

impl CtrlCState {
    /// Drop one queued row from the cached snapshot. The interaction loop still
    /// owns the queue and removes the entry itself.
    pub(crate) fn forget_queue_entry(&self, entry_id: &str) {
        self.last_queue_entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(_, entry)| entry.id != entry_id);
    }

    /// Cancel every visible steer and drop every queued row from the cached
    /// snapshot.
    pub(crate) fn discard_visible_queue(&self) {
        let steers: Vec<_> = self
            .pending_steers_lock()
            .iter()
            .filter(|entry| !entry.row_retired)
            .map(|entry| (entry.seq, entry.input.text.clone()))
            .collect();
        for (seq, text) in steers {
            self.cancel_pending_steer(seq, &text);
        }
        self.last_queue_entries.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}
