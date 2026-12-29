use vtcode_commons::tool_headlines::{strip_background_suffix, strip_line_count_suffix};

use super::*;

impl AppSession {
    pub(super) fn open_tool_output_viewer(&mut self, width: u16, height: u16, review_anchor: Option<ToolOutputId>) {
        // The review covers the whole viewport, not the transcript area. Lay it
        // out for the size it will be painted at, or the first frame would have
        // to measure everything again.
        let (width, height) = if self.review_viewport.is_empty() {
            (width, height)
        } else {
            let closed = ToolOutputViewerState::default();
            (
                tool_output_viewer::viewer_content_width(self.review_viewport),
                tool_output_viewer::viewer_content_height(self, &closed, self.review_viewport),
            )
        };
        let index = std::mem::take(&mut self.closed_review_index);
        self.tool_output_viewer_state =
            Some(ToolOutputViewerState::open_focused(self, width, height, review_anchor, index));
        self.show_transient_surface(TransientSurface::ToolOutputViewer);
        self.core.mark_dirty();
    }

    pub(crate) fn record_tool_output_block(&mut self, id: ToolOutputId, mut lines: Vec<String>) {
        if lines.is_empty() {
            return;
        }
        // Bound retained capture size so long-running floods cannot grow the
        // TUI heap without limit. Keep the tail — that is what review shows.
        let max_lines = ui::TUI_TOOL_OUTPUT_CAPTURE_MAX_LINES;
        if lines.len() > max_lines {
            let drop = lines.len() - max_lines;
            lines.drain(..drop);
        }

        // A non-PTY capture is recorded after the live PTY stream has rendered
        // its command header. Restrict the fallback search to the current
        // trailing PTY block so repeated commands cannot borrow an older
        // header from the conversation. The notice of a failed command is
        // saved before its output is, so it may already follow that block.
        let recorded_at_line = self.core.lines.len();
        let live_end = recorded_at_line - self.core.trailing_notice_count();
        let mut anchor_search_start = live_end;
        while anchor_search_start > 0
            && self
                .core
                .lines
                .get(anchor_search_start - 1)
                .is_some_and(|line| line.kind == InlineMessageKind::Pty)
        {
            anchor_search_start -= 1;
        }
        let anchor_line = self.find_live_pty_anchor(lines.first().map(String::as_str), anchor_search_start, live_end);

        self.tool_output_blocks.push(ToolOutputBlock {
            id,
            anchor_line,
            anchor_search_start,
            recorded_at_line: Some(recorded_at_line),
            lines,
        });
        self.trim_tool_output_blocks();
        self.tool_output_revision = self.tool_output_revision.wrapping_add(1);
        self.core.mark_dirty();
    }

    /// FIFO-bound capture blocks by count and by total lines. Blocks on screen
    /// in an open tool-output viewer are pinned so review does not lose content
    /// mid-read; the newest block is never dropped. Call again after the
    /// viewer closes to re-trim.
    fn trim_tool_output_blocks(&mut self) {
        let over_bounds = |blocks: usize, lines: usize| {
            blocks > ui::TUI_TOOL_OUTPUT_BLOCKS_MAX || lines > ui::TUI_TOOL_OUTPUT_TOTAL_MAX_LINES
        };
        let mut total_lines = self.tool_output_blocks.iter().map(|block| block.lines.len()).sum::<usize>();
        if !over_bounds(self.tool_output_blocks.len(), total_lines) {
            return;
        }
        let pinned = self
            .tool_output_viewer_state
            .as_ref()
            .map(|viewer| viewer.pinned_tool_ids())
            .unwrap_or_default();
        while over_bounds(self.tool_output_blocks.len(), total_lines) {
            let newest = self.tool_output_blocks.len().saturating_sub(1);
            let Some(pos) = self
                .tool_output_blocks
                .iter()
                .take(newest)
                .position(|block| !pinned.contains(&block.id))
            else {
                break;
            };
            total_lines -= self.tool_output_blocks.remove(pos).lines.len();
            self.tool_output_revision = self.tool_output_revision.wrapping_add(1);
        }
    }

    fn find_live_pty_anchor(&self, header: Option<&str>, search_start: usize, end: usize) -> Option<usize> {
        let header = header.map(normalize_tool_output_header)?;
        let mut index = end;
        while index > search_start {
            let line_index = index - 1;
            let line = self.core.lines.get(line_index)?;
            if line.kind != InlineMessageKind::Pty {
                break;
            }
            let live_header = folded_pty_header(&self.core, line_index);
            // The live row ends with its line count and background status.
            let shown = strip_line_count_suffix(strip_background_suffix(&live_header));
            if shows_command_header(shown.trim_end(), header.trim_end()) {
                return Some(line_index);
            }
            index = line_index;
        }
        None
    }

    pub(super) fn handle_core_command(&mut self, command: crate::tui::core_tui::types::InlineCommand) {
        let evicted_before = self.core.evicted_message_count;
        self.core.handle_command(command);
        let evicted = self.core.evicted_message_count.saturating_sub(evicted_before);
        if evicted == 0 {
            return;
        }

        self.compact_activity_entries.retain_mut(|entry| {
            if entry.line_index < evicted {
                return false;
            }
            entry.line_index -= evicted;
            true
        });
        for block in &mut self.tool_output_blocks {
            block.anchor_line = block.anchor_line.filter(|&line| line >= evicted).map(|line| line - evicted);
            block.anchor_search_start = block.anchor_search_start.saturating_sub(evicted);
            block.recorded_at_line = block.recorded_at_line.map(|line| line.saturating_sub(evicted));
        }
        self.tool_output_revision = self.tool_output_revision.wrapping_add(1);
    }

    pub(super) fn append_tool_output_line(
        &mut self,
        id: ToolOutputId,
        kind: InlineMessageKind,
        segments: Vec<InlineSegment>,
    ) {
        self.handle_core_command(crate::tui::core_tui::types::InlineCommand::AppendLine { kind, segments });
        let line_index = self.core.lines.len().saturating_sub(1);
        // An expand notice must win over an earlier live-PTY header anchor:
        // the notice is the row the user clicks to open this capture.
        let is_expand_notice = self.line_offers_expansion(line_index);
        if let Some(block) = self.tool_output_blocks.iter_mut().find(|block| block.id == id)
            && (block.anchor_line.is_none() || is_expand_notice)
        {
            block.anchor_line = Some(line_index);
            self.tool_output_revision = self.tool_output_revision.wrapping_add(1);
            self.core.mark_dirty();
        }
    }

    fn update_tool_output_anchors(&mut self, metadata: &CompactActivityMetadata, line_index: usize) {
        let mut ids = metadata.review_anchors.clone();
        if ids.is_empty()
            && let Some(review_anchor) = metadata.review_anchor
        {
            ids.push(review_anchor);
        }
        for id in ids {
            if let Some(block) = self.tool_output_blocks.iter_mut().find(|block| block.id == id) {
                block.anchor_line = Some(line_index);
            }
        }
    }

    pub(super) fn refresh_compact_activity_presentations(&mut self) {
        let entries = self.compact_activity_entries.clone();
        for entry in entries {
            let is_compact_line = self
                .core
                .lines
                .get(entry.line_index)
                .is_some_and(|line| line.kind == InlineMessageKind::Info);
            if !is_compact_line {
                continue;
            }

            let segments = tool_output_viewer::compact_activity_segments(self, &entry.metadata);
            let revision = self.core.next_revision();
            if let Some(line) = self.core.lines.get_mut(entry.line_index) {
                line.segments = segments;
                line.link_ranges.clear();
                line.revision = revision;
                self.core.mark_line_dirty(entry.line_index);
            }
        }
        self.core.invalidate_scroll_metrics();
    }

    /// Visual-only redraw (cursor, scroll, hover). Does not drop header/sidebar caches.
    pub(crate) fn mark_visual_dirty(&mut self) {
        self.core.mark_visual_dirty();
    }

    pub(super) fn append_compact_activity(&mut self, metadata: CompactActivityMetadata) {
        let segments = tool_output_viewer::compact_activity_segments(self, &metadata);
        self.handle_core_command(crate::tui::core_tui::types::InlineCommand::AppendLine {
            kind: InlineMessageKind::Info,
            segments,
        });
        let line_index = self.core.lines.len().saturating_sub(1);
        self.compact_activity_entries
            .push(CompactActivityEntry { line_index, metadata: metadata.clone() });
        let max_entries = ui::TUI_COMPACT_ACTIVITY_MAX_ENTRIES;
        if self.compact_activity_entries.len() > max_entries {
            let drop = self.compact_activity_entries.len() - max_entries;
            self.compact_activity_entries.drain(..drop);
        }
        self.update_tool_output_anchors(&metadata, line_index);
    }

    pub(super) fn replace_compact_activity(&mut self, metadata: CompactActivityMetadata) {
        let can_replace = self
            .compact_activity_entries
            .last()
            .is_some_and(|entry| entry.line_index + 1 == self.core.lines.len());
        if !can_replace {
            self.append_compact_activity(metadata);
            return;
        }

        let segments = tool_output_viewer::compact_activity_segments(self, &metadata);
        self.handle_core_command(crate::tui::core_tui::types::InlineCommand::ReplaceLast {
            count: 1,
            kind: InlineMessageKind::Info,
            lines: vec![segments],
            link_ranges: None,
        });
        if let Some(entry) = self.compact_activity_entries.last_mut() {
            entry.metadata = metadata.clone();
            entry.line_index = self.core.lines.len().saturating_sub(1);
        }
        let line_index = self.core.lines.len().saturating_sub(1);
        self.update_tool_output_anchors(&metadata, line_index);
    }

    pub(super) fn collapse_pty_block(&mut self, metadata: CompactActivityMetadata) {
        // The notice of a failed command already follows its live block. Look
        // past it only for the block that this capture is anchored to, so the
        // kept output of another command is never replaced.
        let notices = self.core.trailing_notice_count();
        let live_end = self.core.lines.len() - notices;
        let owns_block = notices > 0
            && metadata.review_anchor.is_some_and(|id| {
                self.tool_output_blocks
                    .iter()
                    .any(|block| block.id == id && block.anchor_line.is_some_and(|line| line < live_end))
            });
        let (tail, live_end) = if owns_block {
            (notices, live_end)
        } else {
            (0, self.core.lines.len())
        };
        let pty_count = self
            .core
            .lines
            .iter()
            .take(live_end)
            .rev()
            .take_while(|line| line.kind == InlineMessageKind::Pty)
            .count();
        if pty_count == 0 {
            // No live block to replace: only a coalesced same-group row may
            // replace the trailing activity row. A fresh group (e.g. a PTY
            // failure finalized after a flush) must append its own row
            // instead of clobbering the previous group's row.
            let same_group_at_tail = self.compact_activity_entries.last().is_some_and(|entry| {
                entry.metadata.group_id == metadata.group_id && entry.line_index + 1 == self.core.lines.len()
            });
            if same_group_at_tail {
                self.replace_compact_activity(metadata);
            } else {
                self.append_compact_activity(metadata);
            }
            return;
        }

        let old_first_removed = live_end.saturating_sub(pty_count);
        let preceding_activity = self.compact_activity_entries.last().is_some_and(|entry| {
            entry.line_index + 1 == old_first_removed && entry.metadata.group_id == metadata.group_id
        });
        let remove_count = pty_count + usize::from(preceding_activity);
        let line_index = live_end.saturating_sub(remove_count);
        let segments = tool_output_viewer::compact_activity_segments(self, &metadata);
        self.core
            .replace_before_tail(tail, remove_count, InlineMessageKind::Info, vec![segments], None);
        self.core.request_transcript_clear();
        self.compact_activity_entries.retain(|entry| entry.line_index < line_index);
        self.compact_activity_entries
            .push(CompactActivityEntry { line_index, metadata: metadata.clone() });
        self.update_tool_output_anchors(&metadata, line_index);
    }

    pub(crate) fn compact_activity_for_line(&self, line_index: usize) -> Option<&CompactActivityMetadata> {
        self.compact_activity_entries
            .iter()
            .find(|entry| entry.line_index == line_index)
            .map(|entry| &entry.metadata)
    }

    pub(super) fn close_tool_output_viewer(&mut self) {
        let Some(viewer) = self.tool_output_viewer_state.take() else {
            return;
        };
        self.closed_review_index = viewer.into_index();
        self.close_transient_surface(TransientSurface::ToolOutputViewer);
        // Unpin and drop any over-cap blocks that were held for the viewer.
        self.trim_tool_output_blocks();
        self.core.mark_dirty();
    }
}

/// Whether the live header `shown` is `header`, which a narrow terminal may
/// have shortened in the middle.
fn shows_command_header(shown: &str, header: &str) -> bool {
    shown == header
        || shown.split_once('…').is_some_and(|(head, tail)| {
            header
                .strip_prefix(head)
                .is_some_and(|rest| rest.len() >= tail.len() && rest.ends_with(tail))
        })
}
