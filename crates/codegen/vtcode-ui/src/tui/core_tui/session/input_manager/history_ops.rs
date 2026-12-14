//! Input-history navigation and persistence methods for `InputManager`.

use super::*;

impl InputManager {
    /// Drop the oldest entries once the trail exceeds [`MAX_INPUT_HISTORY_ENTRIES`].
    ///
    /// Archived prompts live at the front, so they are evicted before prompts
    /// submitted in this session. Callers reset navigation first, so no live
    /// `history_index` can be invalidated by the removed prefix.
    fn trim_history_to_limit(&mut self) {
        let excess = self.history.len().saturating_sub(MAX_INPUT_HISTORY_ENTRIES);
        if excess == 0 {
            return;
        }
        self.history.drain(..excess);
        self.archived_count = self.archived_count.saturating_sub(excess);
    }

    pub fn add_to_history(&mut self, entry: InputHistoryEntry) {
        if !entry.is_empty() {
            if let Some(last) = self.history.last()
                && last.content == entry.content
                && last.elements == entry.elements
            {
                self.reset_history_navigation();
                return;
            }
            self.history.push(entry);
        }
        self.reset_history_navigation();
        self.trim_history_to_limit();
    }

    /// Prepend archived history entries from previous sessions.
    ///
    /// Entries are inserted at the front of the history vector so that Up-arrow
    /// navigation surfaces the current session's most recent prompts first,
    /// followed by archived prompts (newest archived first).  The caller should
    /// provide entries in reverse-chronological order (newest first).
    /// Duplicates (by content) against existing history or among the archived
    /// entries themselves are skipped.
    pub fn prepend_archived_history(&mut self, entries: Vec<InputHistoryEntry>) {
        let mut seen: HashSet<String> = self.history.iter().map(|e| e.content.clone()).collect();
        let mut to_prepend = Vec::new();
        for entry in entries {
            if entry.is_empty() || !seen.insert(entry.content.clone()) {
                continue;
            }
            to_prepend.push(entry);
        }
        if to_prepend.is_empty() {
            return;
        }
        // Caller provides newest-first; repeated `insert(0)` used to reverse
        // the batch into [oldest_archived, ..., newest_archived, session...],
        // so up-arrow (walking from the tail) hits session entries first, then
        // the most recent archived entry. Splice the batch once, reversed, to
        // keep that order in O(n) instead of O(n^2).
        let count = to_prepend.len();
        self.history.splice(0..0, to_prepend.into_iter().rev());
        self.archived_count += count;
        self.reset_history_navigation();
        self.trim_history_to_limit();
    }

    pub fn go_to_next_history(&mut self) -> Option<InputHistoryEntry> {
        match self.history_index {
            None => None,
            Some(i) if i < self.archived_count => {
                // In the archived range — restore the user's preserved draft
                // immediately instead of cycling through archived items.
                self.history_index = None;
                self.history_draft.take()
            }
            Some(0) => {
                self.history_index = None;
                self.history_draft.take()
            }
            Some(i) => {
                self.history_index = Some(i - 1);
                self.history.get(i - 1).cloned()
            }
        }
    }

    pub fn go_to_previous_history(&mut self) -> Option<InputHistoryEntry> {
        let current_index = match self.history_index {
            None => {
                self.history_draft = Some(self.current_history_entry());
                self.history.len().saturating_sub(1)
            }
            Some(i) => {
                if i == 0 {
                    return None;
                }
                i - 1
            }
        };

        if current_index < self.history.len() {
            self.history_index = Some(current_index);
            self.history.get(current_index).cloned()
        } else {
            None
        }
    }

    pub fn reset_history_navigation(&mut self) {
        self.history_index = None;
        self.history_draft = None;
    }

    #[cfg(test)]
    pub(crate) fn history(&self) -> &[InputHistoryEntry] {
        &self.history
    }

    /// Live session entries, excluding the prepended archived prefix. The
    /// history picker filters archived prompts from its own scoped list, so
    /// feeding it the merged history would bypass scope filtering.
    pub fn live_history(&self) -> &[InputHistoryEntry] {
        self.history.get(self.archived_count.min(self.history.len())..).unwrap_or(&[])
    }

    pub fn history_index(&self) -> Option<usize> {
        self.history_index
    }
}
