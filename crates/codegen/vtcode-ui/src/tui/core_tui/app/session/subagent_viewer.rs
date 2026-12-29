//! Subagent transcript viewer: a read-only panel over most of the transcript
//! area that shows one delegated child's conversation.
//!
//! The panel opens locally the moment the user asks for it, so it never waits
//! for the runloop. The host streams the child's rows through
//! `InlineCommand::SetSubagentTranscript`; they are the same styled rows the
//! main transcript receives, rendered by a nested core session with the main
//! session's theme and labels, so the child reads exactly like the main agent.

use std::hash::{Hash, Hasher};

use ratatui::crossterm::event::KeyModifiers;
use ratatui::widgets::{Block, Borders, Paragraph};

use super::*;
use crate::tui::core_tui::types::{InlineCommand as CoreCommand, InlineTranscriptLine, LocalAgentEntry};
use crate::tui::core_tui::widgets::TranscriptWidget;

/// Share of the transcript area the viewer covers on each axis.
const VIEWER_AREA_PERCENT: u16 = 90;

const VIEWER_HINT: &str = "Esc close · ↑/↓ scroll · PgUp/PgDn page · Home/End";

pub(super) struct SubagentViewerState {
    id: String,
    transcript: CoreSessionState,
    /// One fingerprint per applied row, so an update that only appends rows
    /// keeps the reader's scroll position instead of rebuilding the view.
    row_fingerprints: Vec<u64>,
    loaded: bool,
}

pub(super) enum SubagentViewerKeyResult {
    NotHandled,
    Handled,
    Emit(InlineEvent),
}

fn row_fingerprint(line: &InlineTranscriptLine) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(&line.kind).hash(&mut hasher);
    for segment in &line.segments {
        segment.text.hash(&mut hasher);
    }
    hasher.finish()
}

/// The viewer rectangle: `VIEWER_AREA_PERCENT` of `area`, centered.
pub(super) fn subagent_viewer_area(area: Rect) -> Rect {
    let width = (u32::from(area.width) * u32::from(VIEWER_AREA_PERCENT) / 100) as u16;
    let height = (u32::from(area.height) * u32::from(VIEWER_AREA_PERCENT) / 100) as u16;
    Rect::new(area.x + (area.width - width) / 2, area.y + (area.height - height) / 2, width, height)
}

impl SubagentViewerState {
    fn new(id: String, main: &CoreSessionState) -> Self {
        let mut transcript = CoreSessionState::new(main.theme.clone(), None, main.transcript_rows.max(1));
        transcript.handle_command(CoreCommand::SetAppearance { appearance: main.appearance.clone() });
        transcript.labels = main.labels.clone();
        Self {
            id,
            transcript,
            row_fingerprints: Vec::new(),
            loaded: false,
        }
    }

    /// Apply the child's full rendered transcript. Rows that extend the
    /// previous content are appended; any other change rebuilds the view.
    fn apply(&mut self, lines: Vec<InlineTranscriptLine>) {
        let fingerprints = lines.iter().map(row_fingerprint).collect::<Vec<_>>();
        let kept = self.row_fingerprints.len();
        let extends = fingerprints.len() >= kept && fingerprints[..kept] == self.row_fingerprints[..];
        let fresh = if extends {
            lines.into_iter().skip(kept).collect::<Vec<_>>()
        } else {
            self.transcript.handle_command(CoreCommand::ClearScreen);
            lines
        };
        if !fresh.is_empty() {
            self.transcript.handle_command(CoreCommand::AppendLines { lines: fresh });
        }
        self.row_fingerprints = fingerprints;
        self.loaded = true;
    }
}

impl AppSession {
    /// Test probe: the open viewer's child id, row count, and scroll offset.
    #[cfg(test)]
    pub(crate) fn subagent_viewer_probe(&self) -> Option<(String, usize, usize)> {
        self.subagent_viewer_state()
            .map(|viewer| (viewer.id.clone(), viewer.transcript.lines.len(), viewer.transcript.scroll_offset()))
    }

    pub(super) fn subagent_viewer_state(&self) -> Option<&SubagentViewerState> {
        self.transient_host
            .is_visible(TransientSurface::SubagentTranscript)
            .then_some(())
            .and(self.subagent_viewer.as_ref())
    }

    /// Open the viewer on a delegated child. Returns the event that asks the
    /// host to stream that child's transcript.
    pub(super) fn open_subagent_viewer(&mut self, entry: &LocalAgentEntry) -> InlineEvent {
        self.subagent_viewer = Some(SubagentViewerState::new(entry.id.clone(), &self.core));
        self.show_transient_surface(TransientSurface::SubagentTranscript);
        self.core.mark_dirty();
        InlineEvent::WatchSubagentTranscript(Some(entry.id.clone()))
    }

    /// Close the viewer, returning to the surface beneath it (the local
    /// agents panel when opened from there). Returns the event that stops
    /// the host stream; this is the only way the viewer closes, so the host
    /// always hears about it.
    fn close_subagent_viewer(&mut self) -> InlineEvent {
        self.subagent_viewer = None;
        self.close_transient_surface(TransientSurface::SubagentTranscript);
        self.core.mark_dirty();
        InlineEvent::WatchSubagentTranscript(None)
    }

    /// Apply streamed rows when they belong to the open viewer; stale rows
    /// for a child no longer shown are dropped.
    pub(super) fn apply_subagent_transcript(&mut self, id: &str, lines: Vec<InlineTranscriptLine>) {
        if let Some(viewer) = self.subagent_viewer.as_mut().filter(|viewer| viewer.id == id) {
            viewer.apply(lines);
            self.core.mark_dirty();
        }
    }

    /// Keys while the viewer is the visible surface. It is modal: every key
    /// except Ctrl+C (interrupt) stays inside the viewer.
    pub(super) fn handle_subagent_viewer_key(&mut self, key: &KeyEvent) -> SubagentViewerKeyResult {
        if self.subagent_viewer_state().is_none() {
            return SubagentViewerKeyResult::NotHandled;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C')) {
            return SubagentViewerKeyResult::NotHandled;
        }
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q')) {
            return SubagentViewerKeyResult::Emit(self.close_subagent_viewer());
        }
        let Some(viewer) = self.subagent_viewer.as_mut() else {
            return SubagentViewerKeyResult::Handled;
        };
        let transcript = &mut viewer.transcript;
        match key.code {
            // Paging chords match Transcript Review.
            KeyCode::Char('u' | 'U' | 'b' | 'B') if control => transcript.scroll_page_up(),
            KeyCode::Char('d' | 'D' | 'f' | 'F') if control => transcript.scroll_page_down(),
            KeyCode::Char(_) if control => return SubagentViewerKeyResult::Handled,
            KeyCode::Char('b') => transcript.scroll_page_up(),
            KeyCode::Up | KeyCode::Char('k') => transcript.scroll_line_up(),
            KeyCode::Down | KeyCode::Char('j') => transcript.scroll_line_down(),
            KeyCode::PageUp => transcript.scroll_page_up(),
            KeyCode::PageDown | KeyCode::Char(' ' | 'f') => transcript.scroll_page_down(),
            KeyCode::Home | KeyCode::Char('g') => transcript.scroll_to_top(),
            KeyCode::End | KeyCode::Char('G') => transcript.scroll_to_bottom(),
            _ => return SubagentViewerKeyResult::Handled,
        }
        self.core.mark_dirty();
        SubagentViewerKeyResult::Handled
    }

    /// Mouse wheel over the viewer scrolls the child transcript; the main
    /// transcript underneath never scrolls while the viewer is open.
    pub(super) fn scroll_subagent_viewer(&mut self, down: bool) -> bool {
        if self.subagent_viewer_state().is_none() {
            return false;
        }
        if let Some(viewer) = self.subagent_viewer.as_mut() {
            if down {
                viewer.transcript.scroll_line_down();
            } else {
                viewer.transcript.scroll_line_up();
            }
        }
        self.core.mark_dirty();
        true
    }

    pub(super) fn render_subagent_viewer(&mut self, frame: &mut Frame<'_>, transcript_area: Rect) {
        let area = subagent_viewer_area(transcript_area);
        if area.width < 4 || area.height < 4 {
            return;
        }
        let Some(mut viewer) = self.subagent_viewer.take() else {
            return;
        };
        let entry = self.local_agents_state.entries().iter().find(|entry| entry.id == viewer.id);
        let label = entry.map_or(viewer.id.as_str(), |entry| entry.display_label.as_str());
        let mut title = vec![
            Span::styled(" Subagent ", self.core.section_title_style().add_modifier(Modifier::BOLD)),
            Span::styled(format!("{label} "), self.core.styles.accent_style().add_modifier(Modifier::BOLD)),
        ];
        if let Some(entry) = entry {
            title.push(Span::styled(format!("· {} ", entry.status), self.core.header_secondary_style()));
        }
        let block = Block::default().borders(Borders::ALL).title(Line::from(title));
        frame.render_widget(Clear, area);
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let hint_height = u16::from(inner.height >= 3);
        let body = Rect::new(inner.x, inner.y, inner.width, inner.height - hint_height);
        let muted = self.core.styles.muted_text_style();
        if !viewer.loaded {
            frame.render_widget(Paragraph::new(Line::styled("Loading transcript…", muted)), body);
        } else if viewer.row_fingerprints.is_empty() {
            frame.render_widget(Paragraph::new(Line::styled("No messages yet.", muted)), body);
        } else {
            TranscriptWidget::new(&mut viewer.transcript).render(body, frame.buffer_mut());
        }
        if hint_height > 0 {
            let hint_area = Rect::new(inner.x, inner.bottom() - 1, inner.width, 1);
            frame.render_widget(Paragraph::new(Line::styled(VIEWER_HINT, muted)), hint_area);
            self.core.cta.register_key_hints(hint_area, VIEWER_HINT);
        }
        self.subagent_viewer = Some(viewer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_viewer_covers_ninety_percent_of_the_transcript_centered() {
        assert_eq!(subagent_viewer_area(Rect::new(0, 2, 100, 40)), Rect::new(5, 4, 90, 36));
        assert_eq!(subagent_viewer_area(Rect::new(3, 0, 41, 11)), Rect::new(5, 1, 36, 9));
        assert_eq!(subagent_viewer_area(Rect::new(0, 0, 0, 0)), Rect::new(0, 0, 0, 0));
    }
}
