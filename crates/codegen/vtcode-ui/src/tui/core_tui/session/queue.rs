use super::text_utils::display_width;
use super::{Session, message::TranscriptLine};
use ratatui::prelude::*;
use vtcode_commons::preview;

pub(crate) struct QueueOverlay {
    width: u16,
    version: u64,
    lines: Vec<Line<'static>>,
}

use std::collections::VecDeque;

use crate::tui::queue::{QueueEntryKind, QueueEntrySnapshot, mint_entry_id, push_capped};

impl Session {
    /// One-line hint shown inside an active wizard when composer input is
    /// already queued behind the running turn. The queued text dispatches
    /// only after the turn ends, but the turn blocks in the wizard — without
    /// this line the queued answer looks ignored and the picker looks stuck.
    /// Typing in the wizard is the way to answer now; the queue is untouched.
    pub(crate) fn queued_hint_line(queued_inputs: &VecDeque<QueueEntrySnapshot>) -> Option<String> {
        const PREVIEW_WIDTH: usize = 72;
        let first = &queued_inputs.front()?.label;
        let flattened = first.replace(['\r', '\n'], " ⏎ ");
        // Queued entries can arrive over host sync (desktop/webmcp), not only
        // from local typing: neutralize terminal controls/bidi and bound the
        // preview before it reaches the modal's instruction lines.
        let preview = vtcode_commons::sanitizer::sanitize_terminal_text(&flattened, PREVIEW_WIDTH);
        if queued_inputs.front().is_some_and(|first| first.kind == QueueEntryKind::Steer) {
            let count = queued_inputs.len();
            return Some(if count == 1 {
                format!("↳ steering: {preview} — applies after the current tool call; type here to steer now")
            } else {
                format!(
                    "↳ {count} pending messages — first: {preview} — applies after the current tool call; type here to steer now"
                )
            });
        }
        let count = queued_inputs.len();
        if count == 1 {
            Some(format!("↳ queued: {preview} — runs after this turn; type here to answer now"))
        } else {
            Some(format!(
                "↳ {count} queued messages — first: {preview} — run after this turn; type here to answer now"
            ))
        }
    }

    fn sync_wizard_queued_hint(&mut self) {
        let hint = Self::queued_hint_line(&self.queued_inputs);
        if let Some(wizard) = self.wizard_overlay_mut() {
            wizard.queued_hint = hint;
        }
    }

    /// Visible row labels in FIFO order, for tests asserting on queue
    /// contents without caring about row identity.
    #[cfg(test)]
    pub(crate) fn queued_input_labels(&self) -> Vec<String> {
        self.queued_inputs.iter().map(|entry| entry.label.clone()).collect()
    }

    pub(crate) fn set_queued_inputs_entries(&mut self, entries: Vec<QueueEntrySnapshot>) {
        self.queued_inputs = entries.into();
        self.sync_wizard_queued_hint();
        self.invalidate_queue_overlay();
    }

    /// Optimistic local push for immediate overlay feedback. Uses the
    /// shared queue core's cap (`crate::tui::queue::push_capped`), the same
    /// implementation the run loop and desktop service run, so the overlay
    /// cannot grow without bound while the run loop is stalled between
    /// drains; both sides keep the newest entries and converge on the next
    /// authoritative snapshot (which owns the visible drop warning).
    pub(crate) fn push_queued_input(&mut self, entry: String) {
        self.push_queued_entry(entry, QueueEntryKind::Queued);
    }

    /// Optimistic push for a steer submission, labeled with the steer kind
    /// so the composer status and queue-edit fallback treat the row as the
    /// pending steer it is until the authoritative snapshot replaces it.
    pub(crate) fn push_queued_steer_input(&mut self, entry: String) {
        self.push_queued_entry(entry, QueueEntryKind::Steer);
    }

    fn push_queued_entry(&mut self, entry: String, kind: QueueEntryKind) {
        // Optimistic rows carry a local-only id until the authoritative
        // snapshot replaces them; queue-edit falls back to text matching
        // for these. Kind is corrected by the same snapshot.
        let snapshot = QueueEntrySnapshot {
            kind,
            id: format!("local-{}", mint_entry_id()),
            label: entry,
        };
        push_capped(&mut self.queued_inputs, snapshot);
        self.sync_wizard_queued_hint();
        self.invalidate_queue_overlay();
    }

    pub(crate) fn pop_latest_queued_input(&mut self) -> Option<QueueEntrySnapshot> {
        let result = self.queued_inputs.pop_back();
        if result.is_some() {
            self.sync_wizard_queued_hint();
            self.invalidate_queue_overlay();
        }
        result
    }

    fn queue_input_lines(&self, width: u16) -> Vec<Line<'static>> {
        if width == 0 || self.queued_inputs.is_empty() {
            return Vec::new();
        }

        const VISIBLE_ITEMS: usize = 5;

        let max_width = width as usize;
        let mut lines = Vec::new();
        let mut prefix_style = self.styles.accent_style();
        prefix_style = prefix_style.add_modifier(Modifier::BOLD);
        let message_style = self.styles.default_style();

        let prefix = "↳ ";
        let prefix_width = display_width(prefix);
        let available = max_width.saturating_sub(prefix_width);

        // The queue is strict FIFO (first queued = first dispatched), so the
        // overlay renders in insertion order: oldest on top, newest directly
        // above the input field. The oldest will be sent first. Multi-line
        // items must be flattened so a raw newline/carriage-return cannot
        // break the layout. Number each entry `[i/n]` so the dispatch order
        // is explicit and a "last-only" drain is immediately visible.
        let total = self.queued_inputs.len();
        for (idx, entry) in self.queued_inputs.iter().take(VISIBLE_ITEMS).enumerate() {
            let flattened = entry.label.replace(['\r', '\n'], " ⏎ ");
            let flattened = vtcode_commons::sanitizer::sanitize_terminal_text(&flattened, flattened.chars().count());
            let numbered = format!("[{}/{total}] {flattened}", idx + 1);
            let trimmed = truncate_to_width(&numbered, available);
            let mut spans = Vec::with_capacity(2);
            // Skip the prefix when it does not fit (tiny terminal width).
            if available > 0 {
                spans.push(Span::styled(prefix.to_owned(), prefix_style));
            }
            spans.push(Span::styled(trimmed, message_style));
            lines.push(Line::from(spans));
        }

        let muted_style = self.styles.default_style().add_modifier(Modifier::DIM);
        let hidden = self.queued_inputs.len().saturating_sub(VISIBLE_ITEMS);
        if hidden > 0 {
            lines.push(Line::from(vec![Span::styled(
                format!("+{hidden} more queued ({} total)", self.queued_inputs.len()),
                muted_style,
            )]));
        }
        lines.push(Line::from(vec![Span::styled(
            super::terminal_capabilities::queued_input_edit_hint().to_string(),
            muted_style,
        )]));

        lines
    }

    fn invalidate_queue_overlay(&mut self) {
        self.queue_overlay_version = self.queue_overlay_version.wrapping_add(1);
        self.queue_overlay_cache = None;
        self.request_transcript_clear();
    }

    fn queue_overlay_lines(&mut self, width: u16) -> Option<&[Line<'static>]> {
        if width == 0 || self.queued_inputs.is_empty() {
            self.queue_overlay_cache = None;
            return None;
        }

        let version = self.queue_overlay_version;
        let needs_rebuild = match &self.queue_overlay_cache {
            Some(cache) => cache.width != width || cache.version != version,
            None => true,
        };

        if needs_rebuild {
            let lines = self.reflow_queue_lines(width);
            self.queue_overlay_cache = Some(QueueOverlay { width, version, lines });
        }

        self.queue_overlay_cache.as_ref().and_then(|cache| {
            if cache.lines.is_empty() {
                None
            } else {
                Some(cache.lines.as_slice())
            }
        })
    }

    pub(crate) fn overlay_queue_lines(&mut self, visible_lines: &mut [TranscriptLine], content_width: u16) {
        if visible_lines.is_empty() || content_width == 0 {
            return;
        }

        if let Some(queue_lines) = self.queue_overlay_lines(content_width) {
            let queue_visible = queue_lines.len().min(visible_lines.len());
            let start = visible_lines.len().saturating_sub(queue_visible);
            let slice_start = queue_lines.len().saturating_sub(queue_visible);
            let overlay = &queue_lines[slice_start..];
            for (target, source) in visible_lines[start..].iter_mut().zip(overlay.iter()) {
                *target = TranscriptLine { line: source.clone(), explicit_links: Vec::new() };
            }
        }
    }

    /// Rows that the queue overlay paints at the bottom of a `rows`-high
    /// transcript. The last one is the edit hint.
    pub(crate) fn queue_overlay_rows(&mut self, width: u16, rows: u16) -> u16 {
        self.queue_overlay_lines(width)
            .map_or(0, |lines| u16::try_from(lines.len()).unwrap_or(u16::MAX).min(rows))
    }

    fn reflow_queue_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.queue_input_lines(width)
    }
}

fn truncate_to_width(text: &str, max_width: usize) -> String {
    preview::truncate_with_ellipsis(text, max_width, "…")
}
