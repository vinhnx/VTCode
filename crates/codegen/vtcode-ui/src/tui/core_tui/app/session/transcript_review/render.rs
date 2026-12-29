//! Viewer rendering, hit-testing, and export.

use std::ops::ControlFlow;

use super::*;

/// The rows on screen before match and landing highlights. Repainting an
/// unchanged viewport must not wrap or style anything again.
#[derive(Clone, Debug)]
pub(crate) struct ReviewWindow {
    pub(crate) first_row: usize,
    height: usize,
    mode: TranscriptRenderMode,
    lines: Vec<Line<'static>>,
}

impl ToolOutputViewerState {
    pub(crate) fn evidence_at(&self, session: &Session, column: u16, row: u16) -> Option<std::sync::Arc<str>> {
        if !self.body_contains(column, row) || self.content_area.height == 0 {
            return None;
        }
        let logical_row = self
            .scroll_top
            .saturating_add(usize::from(row.saturating_sub(self.content_area.y)));
        let (entry, local_row) = self.index.locate(logical_row)?;
        let entry = self.index.entries.get(entry)?;
        let ReviewSourceKind::Tool(index) = entry.source.kind else {
            return None;
        };
        let (line, _) = entry.source_line(local_row);
        evidence_target(&strip_ansi_codes(session.tool_output_blocks.get(index)?.lines.get(line)?))
    }
    pub(crate) fn toggle_render_mode(&mut self, session: &Session) {
        self.set_render_mode(session, self.mode.toggle());
    }
    /// Switch between rich and raw rows. Both have the same number of rows, so
    /// scrolling is unaffected, but the searched text differs.
    pub(crate) fn set_render_mode(&mut self, session: &Session, mode: TranscriptRenderMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.recompute_matches(session);
        self.search.restore_match = self.search.current_match;
    }
    pub(crate) fn set_viewer_area(&mut self, area: Rect) {
        self.viewer_area = area;
    }
    pub(crate) fn viewer_contains(&self, column: u16, row: u16) -> bool {
        rect_contains_or_empty(self.viewer_area, column, row)
    }
    pub(crate) fn body_contains(&self, column: u16, row: u16) -> bool {
        rect_contains_or_empty(self.content_area, column, row)
    }
    pub(crate) fn content_height_or(&self, fallback: u16) -> u16 {
        if self.content_area.height == 0 {
            fallback.max(1)
        } else {
            self.content_area.height
        }
    }
    #[cfg(test)]
    pub(crate) fn render_mode(&self) -> TranscriptRenderMode {
        self.mode
    }

    /// The whole review as plain text, wrapped as shown. Built on demand and
    /// not kept: a copy of the session is too large to hold for a second use.
    pub(crate) fn export_text(&self, session: &Session) -> String {
        let mut export = String::new();
        let mut wrote_line = false;
        for entry in &self.index.entries {
            for_each_row_text(session, entry, self.index.width, TranscriptRenderMode::Raw, |row| {
                if wrote_line {
                    export.push('\n');
                }
                export.push_str(row);
                wrote_line = true;
            });
        }
        export
    }

    /// Whether this logical row carries the transient landing tint: the most
    /// recent search jump or focused open, still within its deadline.
    /// Named predicate shared by the painter and its tests.
    pub(crate) fn row_flashed(&self, row: usize) -> bool {
        self.flash
            .as_ref()
            .is_some_and(|flash| flash.row == row && Instant::now() < flash.expires_at)
    }

    pub(crate) fn visible_lines(&mut self, session: &Session, height: usize) -> Vec<Line<'static>> {
        let height = height.max(1);
        let current = self.window.as_ref().is_some_and(|window| {
            window.first_row == self.scroll_top && window.height == height && window.mode == self.mode
        });
        if !current {
            let lines = self.build_window(session, height);
            self.window = Some(ReviewWindow {
                first_row: self.scroll_top,
                height,
                mode: self.mode,
                lines,
            });
        }
        let mut visible = self.window.as_ref().map(|window| window.lines.clone()).unwrap_or_default();

        let current_match_line = self.current_match_line();
        for (row, line) in (self.scroll_top..).zip(visible.iter_mut()) {
            let current = current_match_line == Some(row);
            let flashed = self.row_flashed(row);
            // A focused-open landing has no current match; it still tints.
            if current || flashed {
                line.style = line.style.add_modifier(Modifier::REVERSED);
                if current && flashed {
                    line.style = line.style.add_modifier(Modifier::BOLD);
                }
            }
        }
        visible.resize(height, Line::default());
        visible
    }

    fn build_window(&mut self, session: &Session, height: usize) -> Vec<Line<'static>> {
        let end = self.scroll_top.saturating_add(height).min(self.index.total_rows());
        let mut lines = Vec::with_capacity(height);
        while let row = self.scroll_top + lines.len()
            && row < end
            && let Some((position, local_row)) = self.index.locate(row)
        {
            let block_rows = self.index.first_row(position + 1).min(end) - row;
            let filled = lines.len() + block_rows;
            let entry = &self.index.entries[position];
            match entry.source.kind {
                ReviewSourceKind::Core(index) => {
                    let body = self
                        .bodies
                        .entry(entry.source.key)
                        .and_modify(|body| {
                            if body.stamp != entry.source.stamp {
                                *body = build_core_body(session, index, entry.source.stamp, self.index.width);
                            }
                        })
                        .or_insert_with(|| build_core_body(session, index, entry.source.stamp, self.index.width));
                    match self.mode {
                        TranscriptRenderMode::Rich => {
                            lines.extend(body.rich.iter().skip(local_row).take(block_rows).cloned());
                        }
                        TranscriptRenderMode::Raw => {
                            let rows = body.text.iter().skip(local_row).take(block_rows);
                            lines.extend(rows.map(|row| Line::raw(row.clone())));
                        }
                    }
                }
                ReviewSourceKind::Tool(index) => {
                    let mut at = local_row;
                    let (line, line_row) = entry.source_line(local_row);
                    for_each_capture_row(session, index, self.index.width, (line, line_row), |text| {
                        lines.push(match self.mode {
                            TranscriptRenderMode::Rich => rich_capture_row(session, text, at == 0),
                            TranscriptRenderMode::Raw => Line::raw(text.to_owned()),
                        });
                        at += 1;
                        if lines.len() < filled {
                            ControlFlow::Continue(())
                        } else {
                            ControlFlow::Break(())
                        }
                    });
                }
            }
            // The index decides where the next block starts.
            lines.resize(filled, Line::default());
        }
        self.drop_distant_bodies(height);
        lines
    }

    /// Keep laid-out messages for one viewport around the screen, so scrolling
    /// by a row lays out nothing and memory does not follow the reader.
    fn drop_distant_bodies(&mut self, height: usize) {
        let entry_at = |row: usize| self.index.locate(row).map(|(entry, _)| entry);
        let first = entry_at(self.scroll_top.saturating_sub(height)).unwrap_or(0);
        let last = entry_at(self.scroll_top.saturating_add(height * 2))
            .unwrap_or_else(|| self.index.entries.len().saturating_sub(1));
        let near = self
            .index
            .entries
            .get(first..=last)
            .unwrap_or_default()
            .iter()
            .map(|entry| entry.source.key)
            .collect::<HashSet<_>>();
        self.bodies.retain(|key, _| near.contains(key));
    }
}
