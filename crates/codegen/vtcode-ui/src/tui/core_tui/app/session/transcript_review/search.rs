//! Viewer in-place search and match navigation.

use super::*;

impl ToolOutputViewerState {
    pub(crate) fn start_search(&mut self, session: &Session) {
        if self.search.active {
            return;
        }
        self.measure_all(session);
        self.search.active = true;
        self.search.pending_query = self.search.query.clone();
        self.search.restore_scroll_top = self.scroll_top;
        self.search.restore_query = self.search.query.clone();
        self.search.restore_match = self.search.current_match;
    }
    pub(crate) fn search_active(&self) -> bool {
        self.search.active
    }
    pub(crate) fn search_query(&self) -> &str {
        if self.search.active {
            &self.search.pending_query
        } else {
            &self.search.query
        }
    }
    pub(crate) fn insert_search_text(&mut self, text: &str) {
        self.search.pending_query.push_str(text);
    }
    pub(crate) fn backspace_search(&mut self) {
        self.search.pending_query.pop();
    }
    pub(crate) fn cancel_search(&mut self) {
        self.search.active = false;
        self.scroll_top = self.search.restore_scroll_top;
        self.search.query = self.search.restore_query.clone();
        self.search.current_match = self.search.restore_match;
        self.search.pending_query.clear();
        // No rescan: typing only touched `pending_query`, so the committed
        // query is unchanged and `matches` is already current (streaming
        // refreshes kept it updated incrementally). The next `refresh`
        // reconciles any transcript change that landed after the last frame.
    }
    pub(crate) fn commit_search(&mut self, session: &Session, height: u16) {
        self.search.active = false;
        self.search.query = std::mem::take(&mut self.search.pending_query);
        self.recompute_matches(session);
        if !self.search.matches.is_empty() {
            self.search.current_match = Some(0);
            self.jump_to_current_match(height);
        } else {
            self.search.current_match = None;
        }
    }
    pub(crate) fn jump_next_match(&mut self, height: u16) {
        if let Some(next) = next_match_index(self.search.current_match, self.search.matches.len(), true) {
            self.search.current_match = Some(next);
            self.jump_to_current_match(height);
        }
    }
    pub(crate) fn jump_previous_match(&mut self, height: u16) {
        if let Some(next) = next_match_index(self.search.current_match, self.search.matches.len(), false) {
            self.search.current_match = Some(next);
            self.jump_to_current_match(height);
        }
    }
    pub(crate) fn status_label(&self) -> String {
        let total = self.line_count();
        let line = (self.scroll_top + 1).min(total);
        // Older blocks are still being measured, so the total is a lower bound.
        let more = if self.index.fully_measured() { "" } else { "+" };
        let match_status = if self.search.query.is_empty() {
            "search off".to_string()
        } else if self.search.matches.is_empty() {
            format!("search '{}' (0 matches)", self.search.query)
        } else {
            let current = self.search.current_match.unwrap_or(0) + 1;
            format!("search '{}' ({}/{})", self.search.query, current, self.search.matches.len())
        };
        format!("line {line}/{total}{more} • {} • {match_status}", self.mode.label())
    }
    pub(crate) fn current_match_line(&self) -> Option<usize> {
        self.search
            .current_match
            .and_then(|index| self.search.matches.get(index).copied())
    }
    pub(crate) fn jump_to_current_match(&mut self, height: u16) {
        let Some(line) = self.current_match_line() else {
            return;
        };
        self.scroll_top = line.min(self.max_scroll(height));
        self.arm_flash(line);
    }
    /// Whether stored rows must cover the whole review: matches and the scroll
    /// position to restore are absolute rows.
    pub(crate) fn search_needs_every_row(&self) -> bool {
        self.search.active || !self.search.query.is_empty()
    }

    /// Rescan everything for the committed query.
    pub(crate) fn recompute_matches(&mut self, session: &Session) {
        // A full rescan rebuilds match identity; the jump that follows re-arms
        // the tint, while mode toggles and 0-match commits correctly clear it.
        self.flash = None;
        self.scan_from(session, 0);
        self.select_match(None);
    }

    /// Incremental rescan after a transcript refresh. The committed query is
    /// unchanged on this path (only `commit_search` changes it, via a full
    /// rescan), so matches before `first_changed` stay valid and streaming
    /// appends cost O(tail) instead of O(transcript). `current_row` is where
    /// the selected match sits now, which moves when older blocks are evicted.
    pub(crate) fn recompute_matches_after_refresh(
        &mut self,
        session: &Session,
        first_changed: usize,
        current_row: Option<usize>,
    ) {
        self.scan_from(session, first_changed);
        self.select_match(current_row);
    }

    fn select_match(&mut self, row: Option<usize>) {
        let Some(last) = self.search.matches.len().checked_sub(1) else {
            self.search.current_match = None;
            return;
        };
        let wanted = match row {
            Some(row) => self.search.matches.partition_point(|&found| found < row).min(last),
            None => self.search.current_match.filter(|&current| current <= last).unwrap_or(0),
        };
        self.search.current_match = Some(wanted);
    }

    fn scan_from(&mut self, session: &Session, first: usize) {
        if self.search.query.is_empty() {
            self.search.matches.clear();
            return;
        }
        // `matches` is built in row order, so a sorted truncate keeps the prefix.
        let mut row = self.index.first_row(first);
        let keep = self.search.matches.partition_point(|&found| found < row);
        self.search.matches.truncate(keep);

        let needle = self.search.query.to_ascii_lowercase();
        for entry in self.index.entries.iter().skip(first) {
            let start = row;
            for_each_matching_row(session, entry, self.index.width, self.mode, &needle, |local_row| {
                self.search.matches.push(start + local_row);
            });
            row += entry.row_count();
        }
    }
}

pub(crate) fn next_match_index(current: Option<usize>, len: usize, forward: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if forward {
        Some(match current {
            Some(index) => (index + 1) % len,
            None => 0,
        })
    } else {
        Some(match current {
            Some(0) | None => len.saturating_sub(1),
            Some(index) => index.saturating_sub(1),
        })
    }
}
