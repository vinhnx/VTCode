//! Row index: which blocks a review shows and how many rows each one takes.
//!
//! The index holds no text. Every row is read from the session when it is
//! painted, searched, or exported, so review memory stays proportional to the
//! number of blocks, plus one offset per source line of a wrapped capture.
//! Blocks are measured from the newest backwards, so opening costs about one
//! viewport however long the session is.

use super::*;

/// Split one ANSI-free line into rows of at most `width` columns.
///
/// Hard wrap, kept separate from `text_utils::wrap_line` (styled, word
/// boundary) on purpose: captures must keep their exact text. Rows are slices
/// of the line, so counting, painting, searching, and exporting share this one
/// definition without copying.
#[derive(Clone, Debug)]
pub(crate) struct WrappedRows<'a> {
    rest: Option<&'a str>,
    width: usize,
    one_cell_per_byte: bool,
}

pub(crate) fn wrap_rows(line: &str, width: usize) -> WrappedRows<'_> {
    WrappedRows {
        rest: Some(line),
        width: width.max(1),
        one_cell_per_byte: line.bytes().all(|byte| matches!(byte, b' '..=b'~')),
    }
}

impl<'a> WrappedRows<'a> {
    fn split_at(&mut self, end: usize) -> Option<&'a str> {
        let (row, rest) = self.rest?.split_at(end);
        self.rest = (!rest.is_empty()).then_some(rest);
        Some(row)
    }
}

impl<'a> Iterator for WrappedRows<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        let line = self.rest?;
        if self.one_cell_per_byte {
            return self.split_at(line.len().min(self.width));
        }
        let mut used = 0usize;
        for (at, ch) in line.char_indices() {
            let cells = crate::tui::core_tui::session::text_utils::char_display_width(ch);
            if at > 0 && used.saturating_add(cells) > self.width {
                return self.split_at(at);
            }
            used = used.saturating_add(cells);
        }
        self.split_at(line.len())
    }

    fn nth(&mut self, skipped: usize) -> Option<Self::Item> {
        if self.one_cell_per_byte && skipped > 0 {
            // An empty line still has one row, so skipping always ends it.
            let rest = self.rest?.get(skipped.saturating_mul(self.width)..);
            self.rest = rest.filter(|rest| !rest.is_empty());
            return self.next();
        }
        for _ in 0..skipped {
            self.next()?;
        }
        self.next()
    }

    fn count(self) -> usize {
        match self.rest {
            None => 0,
            Some(line) if self.one_cell_per_byte => line.len().div_ceil(self.width).max(1),
            Some(_) => self.fold(0, |rows, _| rows + 1),
        }
    }
}

/// One block of the review. `rows` stays `None` until the block is measured.
#[derive(Clone, Debug)]
pub(crate) struct ReviewEntry {
    pub(crate) source: ReviewSource,
    rows: Option<u32>,
    /// First row of each source line of a capture. `None` when no line wraps,
    /// so row and line numbers are the same.
    line_starts: Option<Box<[u32]>>,
}

impl ReviewEntry {
    pub(crate) fn row_count(&self) -> usize {
        self.rows.map_or(0, |rows| rows as usize)
    }

    /// Source line of a capture that owns `row`, and the row within that line.
    pub(crate) fn source_line(&self, row: usize) -> (usize, usize) {
        let Some(starts) = &self.line_starts else {
            return (row, 0);
        };
        let line = starts.partition_point(|&start| start as usize <= row).saturating_sub(1);
        (line, row - starts.get(line).map_or(0, |&start| start as usize))
    }

    pub(crate) fn first_row_of_line(&self, line: usize) -> usize {
        match &self.line_starts {
            Some(starts) => starts.get(line).map_or(0, |&start| start as usize),
            None => line,
        }
    }

    /// Lay the block out once to learn its height. Returns the source bytes
    /// read, which is what bounds a measuring batch.
    fn measure(&mut self, session: &Session, width: u16) -> usize {
        let index = match self.source.kind {
            ReviewSourceKind::Core(index) => {
                let body = build_core_body(session, index, self.source.stamp, width);
                self.rows = Some(saturating_row(body.text.len()));
                return body.text.iter().map(String::len).sum();
            }
            ReviewSourceKind::Tool(index) => index,
        };
        let lines = session
            .tool_output_blocks
            .get(index)
            .map_or(&[][..], |block| block.lines.as_slice());
        let mut starts = Vec::with_capacity(lines.len());
        let mut rows = 0usize;
        let mut bytes = 0usize;
        for line in lines {
            starts.push(saturating_row(rows));
            rows += wrap_rows(&strip_ansi_codes(line), usize::from(width)).count();
            bytes += line.len();
        }
        self.line_starts = (rows > lines.len()).then(|| starts.into_boxed_slice());
        self.rows = Some(saturating_row(rows.max(1)));
        bytes
    }
}

fn saturating_row(row: usize) -> u32 {
    u32::try_from(row).unwrap_or(u32::MAX)
}

/// A row named by its block, so it survives eviction, appends, and resizing.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RowAnchor {
    entry: usize,
    row: usize,
    local_row: usize,
    source_line: usize,
}

/// What an anchor needs to know about a block after the list was replaced.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PreviousBlock {
    key: ReviewBlockKey,
    content: u64,
    first_row: usize,
}

/// Where an anchored row is after the block list changed.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Landing {
    /// Its block is still there.
    Block(RowAnchor),
    /// Its block was replaced or removed. Blocks `from..to` took the place of
    /// everything between the nearest unchanged neighbours, and the row was
    /// `offset` rows into that stretch.
    Gap { from: usize, to: usize, offset: usize },
}

impl Landing {
    /// First block that must be measured before the row is known.
    pub(crate) fn first_entry(self) -> usize {
        match self {
            Self::Block(anchor) => anchor.entry,
            Self::Gap { from, .. } => from,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ReviewIndex {
    pub(crate) width: u16,
    pub(crate) revision: ReviewRevision,
    pub(crate) entries: Vec<ReviewEntry>,
    /// First row of each block. Blocks before `measured_from` hold zero.
    row_offsets: Vec<usize>,
    total_rows: usize,
    /// Every block from here to the end has a known height.
    measured_from: usize,
    #[cfg(test)]
    pub(crate) measured_blocks: usize,
}

impl ReviewIndex {
    pub(crate) fn total_rows(&self) -> usize {
        self.total_rows
    }

    pub(crate) fn fully_measured(&self) -> bool {
        self.measured_from == 0
    }

    pub(crate) fn first_row(&self, entry: usize) -> usize {
        self.row_offsets.get(entry).copied().unwrap_or(self.total_rows)
    }

    /// The block that owns `row`, and the row within it.
    pub(crate) fn locate(&self, row: usize) -> Option<(usize, usize)> {
        if row >= self.total_rows {
            return None;
        }
        let entry = self.row_offsets.partition_point(|&offset| offset <= row).checked_sub(1)?;
        Some((entry, row - self.first_row(entry)))
    }

    pub(crate) fn position(&self, key: ReviewBlockKey) -> Option<usize> {
        self.entries.iter().position(|entry| entry.source.key == key)
    }

    pub(crate) fn anchor(&self, row: usize) -> Option<RowAnchor> {
        let (entry, local_row) = self.locate(row)?;
        let (source_line, _) = self.entries.get(entry)?.source_line(local_row);
        Some(RowAnchor { entry, row, local_row, source_line })
    }

    /// The block list as anchors see it, taken before it is replaced.
    pub(crate) fn snapshot(&self) -> Vec<PreviousBlock> {
        self.entries
            .iter()
            .zip(&self.row_offsets)
            .map(|(entry, &first_row)| PreviousBlock {
                key: entry.source.key,
                content: entry.source.stamp.own,
                first_row,
            })
            .collect()
    }

    /// Find an anchor taken from `previous` in the current list.
    ///
    /// A finished command swaps its live rows for one capture, and the next
    /// message then reuses the position of a removed row. So a key alone does
    /// not prove that a changed block is the same one: every block between it
    /// and the nearest unchanged neighbour above must still be there too.
    pub(crate) fn resolve(&self, previous: &[PreviousBlock], anchor: RowAnchor) -> Option<Landing> {
        let block = previous.get(anchor.entry)?;
        if let Some(entry) = self.position(block.key)
            && self.entries.get(entry)?.source.stamp.own == block.content
        {
            return Some(Landing::Block(RowAnchor { entry, ..anchor }));
        }

        let current = self
            .entries
            .iter()
            .enumerate()
            .map(|(entry, block)| ((block.source.key, block.source.stamp.own), entry))
            .collect::<HashMap<_, _>>();
        let unchanged = |block: &PreviousBlock| current.get(&(block.key, block.content)).copied();

        let above = previous.get(..anchor.entry)?.iter().enumerate().rev();
        let (old_from, from) = above
            .filter_map(|(old, block)| Some((old + 1, unchanged(block)? + 1)))
            .next()
            .unwrap_or_default();
        let stretch = previous.get(old_from..=anchor.entry)?;
        let kept_in_place = self
            .entries
            .get(from..from + stretch.len())
            .is_some_and(|entries| entries.iter().zip(stretch).all(|(entry, block)| entry.source.key == block.key));
        if kept_in_place {
            return Some(Landing::Block(RowAnchor { entry: from + stretch.len() - 1, ..anchor }));
        }
        let to = previous
            .get(anchor.entry + 1..)?
            .iter()
            .find_map(unchanged)
            .unwrap_or(self.entries.len());
        Some(Landing::Gap {
            from,
            to: to.max(from),
            offset: anchor.row - stretch.first()?.first_row,
        })
    }

    /// Row of a resolved anchor. After a resize the capture line is what
    /// stays in place, because its row number no longer means the same text.
    pub(crate) fn row_of(&self, landing: Landing, rewrapped: bool) -> usize {
        match landing {
            Landing::Block(anchor) => {
                let Some(entry) = self.entries.get(anchor.entry) else {
                    return self.total_rows;
                };
                let local = if rewrapped && matches!(entry.source.kind, ReviewSourceKind::Tool(_)) {
                    entry.first_row_of_line(anchor.source_line)
                } else {
                    anchor.local_row
                };
                self.first_row(anchor.entry) + local.min(entry.row_count().saturating_sub(1))
            }
            Landing::Gap { from, to, offset } => {
                let first = self.first_row(from);
                let last = self.first_row(to).saturating_sub(1).max(first);
                (first + offset).min(last)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn keys(&self) -> Vec<ReviewBlockKey> {
        self.entries.iter().map(|entry| entry.source.key).collect()
    }

    /// Adopt a new source list, keeping the height of every unchanged block.
    /// Returns the first block whose rows may differ from before.
    pub(crate) fn reconcile(&mut self, sources: Vec<ReviewSource>, keep_heights: bool) -> usize {
        let mut previous = std::mem::take(&mut self.entries);
        if !keep_heights {
            previous.clear();
        }
        let mut lookup: Option<HashMap<ReviewBlockKey, usize>> = None;
        let mut cursor = 0usize;
        let mut first_changed = None;
        self.entries.reserve(sources.len());
        for (position, source) in sources.into_iter().enumerate() {
            // Sources almost always continue where the last match ended; the
            // map is only built when the lists diverge.
            let old = if previous.get(cursor).is_some_and(|entry| entry.source.key == source.key) {
                Some(cursor)
            } else if cursor < previous.len() {
                lookup
                    .get_or_insert_with(|| {
                        previous
                            .iter()
                            .enumerate()
                            .map(|(index, entry)| (entry.source.key, index))
                            .collect()
                    })
                    .get(&source.key)
                    .copied()
            } else {
                None
            };
            let mut entry = ReviewEntry { source, rows: None, line_starts: None };
            if let Some(old) = old {
                cursor = old + 1;
                let old_entry = &mut previous[old];
                if old_entry.source.stamp == entry.source.stamp {
                    entry.rows = old_entry.rows.take();
                    entry.line_starts = old_entry.line_starts.take();
                }
            }
            if first_changed.is_none() && (entry.rows.is_none() || old != Some(position)) {
                first_changed = Some(position);
            }
            self.entries.push(entry);
        }
        self.measured_from = self.entries.len();
        self.skip_measured();
        self.update_offsets();
        first_changed.unwrap_or(self.entries.len())
    }

    /// Measure blocks from the newest backwards until `entry` is included and
    /// at least `rows` rows are known. Returns how many rows that added above.
    pub(crate) fn measure_back(&mut self, session: &Session, entry: usize, rows: usize) -> usize {
        self.measure_while(session, |from, _, _, known| from > entry || known < rows)
    }

    /// Measure one bounded batch of older blocks. Returns the rows added above.
    pub(crate) fn measure_batch(&mut self, session: &Session) -> usize {
        self.measure_while(session, |_, blocks, bytes, _| {
            blocks < ui::TUI_REVIEW_MEASURE_BATCH_BLOCKS && bytes < ui::TUI_REVIEW_MEASURE_BATCH_BYTES
        })
    }

    pub(crate) fn measure_all(&mut self, session: &Session) -> usize {
        self.measure_while(session, |_, _, _, _| true)
    }

    /// `proceed(first measured block, blocks read, bytes read, rows known)`.
    fn measure_while(
        &mut self,
        session: &Session,
        mut proceed: impl FnMut(usize, usize, usize, usize) -> bool,
    ) -> usize {
        let before = self.total_rows;
        let (mut blocks, mut bytes, mut known) = (0usize, 0usize, before);
        while self.measured_from > 0 && proceed(self.measured_from, blocks, bytes, known) {
            self.measured_from -= 1;
            let entry = &mut self.entries[self.measured_from];
            bytes += entry.measure(session, self.width);
            blocks += 1;
            known += entry.row_count();
            known += self.skip_measured();
        }
        if blocks > 0 {
            #[cfg(test)]
            {
                self.measured_blocks += blocks;
            }
            self.update_offsets();
        }
        self.total_rows - before
    }

    /// Step over blocks whose height was kept, returning the rows they add.
    fn skip_measured(&mut self) -> usize {
        let mut rows = 0;
        while let Some(previous) = self.measured_from.checked_sub(1)
            && self.entries[previous].rows.is_some()
        {
            rows += self.entries[previous].row_count();
            self.measured_from = previous;
        }
        rows
    }

    fn update_offsets(&mut self) {
        self.row_offsets.clear();
        self.row_offsets.reserve(self.entries.len());
        let mut total = 0usize;
        for (position, entry) in self.entries.iter().enumerate() {
            self.row_offsets.push(total);
            if position >= self.measured_from {
                total += entry.row_count();
            }
        }
        self.total_rows = total;
    }
}
