//! Viewer state lifecycle: open, refresh, and measuring.

use super::*;

impl ToolOutputViewerState {
    #[cfg(test)]
    pub(crate) fn open(session: &Session, width: u16, height: u16) -> Self {
        Self::open_focused(session, width, height, None, ReviewIndex::default())
    }

    /// Open the review. `index` is the one kept from the last review: heights
    /// of unchanged blocks are reused, everything else is measured on demand.
    pub(crate) fn open_focused(
        session: &Session,
        width: u16,
        height: u16,
        focus_target: Option<u64>,
        index: ReviewIndex,
    ) -> Self {
        let mode = if session.core.appearance.screen_reader_mode {
            TranscriptRenderMode::Raw
        } else {
            TranscriptRenderMode::Rich
        };
        // Start at the end of the kept index. From any other row the refresh
        // would hold that row in place and measure everything below it.
        let scroll_top = index.total_rows();
        let mut state = Self {
            focus_target,
            mode,
            index,
            scroll_top,
            ..Self::default()
        };
        state.refresh(session, width, height);
        state
    }

    /// Keep only the block heights, which make the next open cheap.
    pub(crate) fn into_index(self) -> ReviewIndex {
        self.index
    }

    /// Captures on screen, plus one still waiting to be focused. They are
    /// pinned against FIFO eviction so the reader does not lose them; captures
    /// out of view stay evictable, or an open review would defeat the bound.
    pub(crate) fn pinned_tool_ids(&self) -> HashSet<u64> {
        let first = self.index.locate(self.scroll_top).map_or(0, |(entry, _)| entry);
        let end = self.scroll_top.saturating_add(usize::from(self.height.max(1)));
        self.index
            .entries
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(entry, _)| self.index.first_row(*entry) < end)
            .filter_map(|(_, entry)| match entry.source.key {
                ReviewBlockKey::Tool(id) => Some(id),
                ReviewBlockKey::Core(_) => None,
            })
            .chain(self.focus_target)
            .collect()
    }

    /// Tint `row` briefly so the eye finds the landing row after a jump.
    /// Every jump re-arms, superseding any live tint.
    pub(crate) fn arm_flash(&mut self, row: usize) {
        self.flash = Some(ReviewFlash {
            row,
            expires_at: Instant::now() + REVIEW_FLASH_DURATION,
        });
    }

    fn flash_expired(&self) -> bool {
        self.flash.as_ref().is_some_and(|flash| Instant::now() >= flash.expires_at)
    }

    /// Drop the landing tint once its deadline passes. Runs every frame via
    /// `refresh`, so an idle viewer still clears on the next tick.
    pub(crate) fn expire_flash(&mut self) {
        if self.flash_expired() {
            self.flash = None;
        }
    }

    /// Whether the review needs future ticks: a tint to clear (gated on
    /// arming, not the deadline, mirroring core expiries) or older blocks
    /// still to measure.
    pub(crate) fn needs_tick(&self) -> bool {
        self.flash.is_some() || !self.index.fully_measured()
    }

    /// Whether the next frame would differ, so a tick must request it.
    pub(crate) fn needs_frame(&self) -> bool {
        self.flash_expired() || !self.index.fully_measured()
    }

    /// Adopt the session's current content and viewport. Cheap when nothing
    /// changed; otherwise only changed blocks near the reader are measured.
    pub(crate) fn refresh(&mut self, session: &Session, width: u16, height: u16) {
        self.expire_flash();
        let width = width.max(1);
        let height = height.max(1);
        let revision = ReviewRevision {
            transcript: session.core.current_transcript_revision(),
            tool_output: session.tool_output_revision,
            presentation: session.core.transcript_presentation_revision,
        };
        let was_at_bottom = self.is_at_bottom(self.height);
        if self.index.width != width || self.index.revision != revision {
            self.adopt_sources(session, width, revision, was_at_bottom);
        }
        self.height = height;
        self.fill_viewport(session, height);

        if self.focus_pending_target(session, height) {
            return;
        }
        if was_at_bottom {
            self.scroll_to_bottom(height);
        } else {
            self.clamp_scroll(height);
        }
    }

    /// Adopt transcript changes at the size already laid out.
    pub(crate) fn sync(&mut self, session: &Session) {
        self.refresh(session, self.index.width, self.height);
    }

    fn adopt_sources(&mut self, session: &Session, width: u16, revision: ReviewRevision, was_at_bottom: bool) {
        let rewrapped = self.index.width != width;
        let keep_heights = !rewrapped && self.index.revision.presentation == revision.presentation;
        if !keep_heights {
            // Reflowed rows invalidate the stored index; a rebuilt layout tints nothing.
            self.flash = None;
            self.bodies.clear();
        }
        self.window = None;

        // Rows move when blocks above them change, so remember positions by block.
        let anchors = [
            (!was_at_bottom).then_some(self.scroll_top),
            self.flash.as_ref().map(|flash| flash.row),
            self.search.active.then_some(self.search.restore_scroll_top),
            self.current_match_line(),
        ]
        .map(|row| row.and_then(|row| self.index.anchor(row)));
        let anchored = anchors.iter().any(Option::is_some);
        let previous = if anchored { self.index.snapshot() } else { Vec::new() };

        self.index.width = width;
        self.index.revision = revision;
        let first_changed = self.index.reconcile(collect_review_sources(session), keep_heights);
        if self.search_needs_every_row() {
            self.index.measure_all(session);
        }
        let anchors = anchors.map(|anchor| anchor.and_then(|anchor| self.index.resolve(&previous, anchor)));
        for landing in anchors.iter().flatten() {
            self.index.measure_back(session, landing.first_entry(), 0);
        }
        let [top, flash, restore, current] =
            anchors.map(|landing| landing.map(|landing| self.index.row_of(landing, rewrapped)));
        if !was_at_bottom {
            self.scroll_top = top.unwrap_or_default();
        }
        if let Some(live) = self.flash.as_mut() {
            match flash {
                Some(row) => live.row = row,
                None => self.flash = None,
            }
        }
        if let Some(row) = restore {
            self.search.restore_scroll_top = row;
        }
        self.recompute_matches_after_refresh(session, first_changed, current);
    }

    /// Measure enough blocks to fill the viewport.
    fn fill_viewport(&mut self, session: &Session, height: u16) {
        let added = self.index.measure_back(session, self.index.entries.len(), usize::from(height));
        self.rows_added_above(added);
    }

    /// Measure one more batch of older blocks. Called once per frame, so a
    /// long session finishes over several frames instead of stalling one.
    pub(crate) fn advance_measuring(&mut self, session: &Session) {
        let added = self.index.measure_batch(session);
        self.rows_added_above(added);
    }

    pub(crate) fn measure_all(&mut self, session: &Session) {
        let added = self.index.measure_all(session);
        self.rows_added_above(added);
    }

    /// Newly measured blocks sit above everything known so far. Shift stored
    /// rows with them so the text on screen does not move.
    pub(crate) fn rows_added_above(&mut self, added: usize) {
        if added == 0 {
            return;
        }
        self.scroll_top += added;
        if let Some(flash) = self.flash.as_mut() {
            flash.row += added;
        }
        if let Some(window) = self.window.as_mut() {
            window.first_row += added;
        }
    }

    pub(crate) fn focus_pending_target(&mut self, session: &Session, height: u16) -> bool {
        let Some(entry) = self
            .focus_target
            .and_then(|target| self.index.position(ReviewBlockKey::Tool(target)))
        else {
            return false;
        };
        let added = self.index.measure_back(session, entry, 0);
        self.rows_added_above(added);
        // The tint keys on the logical row: the clamped scroll position can sit
        // above the block when the viewport fits everything.
        let landed = self.index.first_row(entry);
        self.scroll_top = landed.min(self.max_scroll(height));
        self.arm_flash(landed);
        self.focus_target = None;
        true
    }
}
