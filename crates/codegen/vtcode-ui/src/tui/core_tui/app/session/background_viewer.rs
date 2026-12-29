//! Background viewer: the live transcript of a subagent, or the live output of
//! a command, in place of the main transcript.
//!
//! The viewer belongs to the background panel, which stays docked below it: the
//! selected row is the one shown. It opens locally the moment the user asks for
//! it, so it never waits for the runloop. The host streams rows through
//! `InlineCommand::SetBackgroundTranscript`; they are the same styled rows the
//! main transcript receives, rendered by a nested core session with the main
//! session's theme and labels, so a subagent reads exactly like the main agent.

use std::time::Duration;

use ratatui::crossterm::event::KeyModifiers;
use ratatui::widgets::Paragraph;
use vtcode_commons::formatting::truncate_within;
use vtcode_commons::message_timestamp::format_turn_elapsed;

use super::local_agents::LocalAgentsKeyResult;
use super::*;
use crate::tui::core_tui::types::{
    BackgroundTarget, InlineCommand as CoreCommand, InlineTranscriptLine, LocalAgentEntry,
};
use crate::tui::core_tui::widgets::TranscriptWidget;

const BACK_HINT: &str = "Esc back to main";

pub(super) struct BackgroundViewerState {
    target: BackgroundTarget,
    transcript: CoreSessionState,
    /// The rows applied last, so an update touches only what changed and the
    /// reader keeps their scroll position.
    rows: Vec<InlineTranscriptLine>,
    loaded: bool,
    /// Where the viewer was painted last (mouse hit-testing).
    area: Rect,
}

fn same_row(left: &InlineTranscriptLine, right: &InlineTranscriptLine) -> bool {
    left.kind == right.kind
        && left.segments.len() == right.segments.len()
        && left
            .segments
            .iter()
            .zip(&right.segments)
            .all(|(left, right)| left.text == right.text && left.style == right.style)
}

/// How long `entry` has run, or ran.
fn elapsed(entry: &LocalAgentEntry, now_millis: i64) -> Option<Duration> {
    let end = if entry.is_loading() {
        now_millis
    } else {
        entry.updated_at
    };
    u64::try_from(end.saturating_sub(entry.started_at?))
        .ok()
        .map(Duration::from_millis)
}

fn unix_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

impl BackgroundViewerState {
    fn new(target: BackgroundTarget, main: &CoreSessionState) -> Self {
        let mut transcript = CoreSessionState::new(main.theme.clone(), None, main.transcript_rows.max(1));
        transcript.handle_command(CoreCommand::SetAppearance { appearance: main.appearance.clone() });
        transcript.labels = main.labels.clone();
        Self {
            target,
            transcript,
            rows: Vec::new(),
            loaded: false,
            area: Rect::ZERO,
        }
    }

    /// Apply the full rendered transcript. Only rows after the last one that
    /// stayed the same are replaced, so a running tool at the end can change
    /// without moving a reader who scrolled up.
    fn apply(&mut self, mut lines: Vec<InlineTranscriptLine>) {
        let kept = self.rows.iter().zip(&lines).take_while(|(old, new)| same_row(old, new)).count();
        let stale = self.rows.len() - kept;
        self.rows.truncate(kept);
        let fresh = lines.split_off(kept);
        self.rows.extend(fresh.iter().cloned());
        if stale > 0 || !fresh.is_empty() {
            self.transcript.replace_tail(stale, fresh);
        }
        self.loaded = true;
    }
}

impl AppSession {
    /// Test probe: the open viewer's row id, line count, and scroll offset.
    #[cfg(test)]
    pub(crate) fn background_viewer_probe(&self) -> Option<(String, usize, usize)> {
        self.background_viewer
            .as_ref()
            .filter(|_| self.background_viewer_visible())
            .map(|viewer| (viewer.target.id.clone(), viewer.transcript.lines.len(), viewer.transcript.scroll_offset()))
    }

    /// Whether the viewer is on screen. A prompt over the panel hides both.
    pub(super) fn background_viewer_visible(&self) -> bool {
        self.background_viewer.is_some() && self.local_agents_visible()
    }

    pub(super) fn background_viewer_contains(&self, position: Position) -> bool {
        self.background_viewer_visible()
            && self
                .background_viewer
                .as_ref()
                .is_some_and(|viewer| viewer.area.contains(position))
    }

    /// Show `target` in the viewer. Returns the event that asks the host to
    /// stream it.
    pub(super) fn open_background_viewer(&mut self, target: BackgroundTarget) -> InlineEvent {
        self.background_viewer = Some(BackgroundViewerState::new(target.clone(), &self.core));
        // The panel now holds something the user is reading: it no longer
        // closes by itself when the subagent finishes.
        self.local_agents_auto_opened = false;
        self.set_local_agents_focus(true);
        self.core.clear_mouse_selection();
        self.core.mark_dirty();
        InlineEvent::WatchBackgroundTranscript(Some(target))
    }

    /// Show the selected row if the open viewer shows another one.
    pub(super) fn follow_selected_background_row(&mut self) -> Option<InlineEvent> {
        let target = self.local_agents_state.selected_entry()?.target();
        let shown = self.background_viewer.as_ref().map(|viewer| &viewer.target);
        (shown != Some(&target)).then(|| self.open_background_viewer(target))
    }

    /// Close the viewer; the panel stays. Returns the event that stops the
    /// host's stream when a viewer was open.
    pub(super) fn close_background_viewer(&mut self) -> Option<InlineEvent> {
        self.background_viewer.take()?;
        self.core.clear_mouse_selection();
        self.core.mark_dirty();
        Some(InlineEvent::WatchBackgroundTranscript(None))
    }

    /// Close a viewer whose row left the list. No event can be sent from here;
    /// the host stops reading a removed agent by itself.
    pub(super) fn close_viewer_of_removed_entry(&mut self) {
        if self
            .background_viewer
            .as_ref()
            .is_some_and(|viewer| self.local_agents_state.entry(&viewer.target).is_none())
        {
            self.close_background_viewer();
        }
    }

    /// Apply streamed rows when they belong to the open viewer; stale rows for
    /// a row no longer shown are dropped.
    pub(super) fn apply_background_transcript(&mut self, target: &BackgroundTarget, lines: Vec<InlineTranscriptLine>) {
        if let Some(viewer) = self.background_viewer.as_mut().filter(|viewer| viewer.target == *target) {
            viewer.apply(lines);
            self.core.mark_dirty();
        }
    }

    /// Keys while the viewer is visible. It scrolls, and the panel below keeps
    /// its own keys. Nothing else gets through, except Ctrl+C (interrupt).
    pub(super) fn handle_background_viewer_key(&mut self, key: &KeyEvent) -> LocalAgentsKeyResult {
        if !self.background_viewer_visible() {
            return LocalAgentsKeyResult::NotHandled;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('c' | 'C') if control => return LocalAgentsKeyResult::NotHandled,
            KeyCode::Up | KeyCode::Down => return self.switch_background_row(key),
            KeyCode::Char('n' | 'p') if control => return self.switch_background_row(key),
            KeyCode::Char('x' | 'X' | 'k' | 'K' | 'e' | 'E') if control => return self.handle_local_agents_key(key),
            KeyCode::Char('o' | 'O') if alt => return self.handle_local_agents_key(key),
            // Esc keeps the work running when a stop question is open.
            KeyCode::Esc if self.local_agents_state.stop_question().is_some() => {
                return self.handle_local_agents_key(key);
            }
            _ => {}
        }
        self.local_agents_state.withdraw_stop_question();
        self.core.mark_dirty();
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q' | 'Q')) && !control && !alt {
            return self
                .close_background_viewer()
                .map_or(LocalAgentsKeyResult::Handled, LocalAgentsKeyResult::Emit);
        }
        let Some(viewer) = self.background_viewer.as_mut() else {
            return LocalAgentsKeyResult::Handled;
        };
        let transcript = &mut viewer.transcript;
        match key.code {
            // Paging chords match Transcript Review.
            KeyCode::Char('u' | 'U' | 'b' | 'B') if control => transcript.scroll_page_up(),
            KeyCode::Char('d' | 'D' | 'f' | 'F') if control => transcript.scroll_page_down(),
            KeyCode::Char(_) if control || alt => {}
            KeyCode::Char('k') => transcript.scroll_line_up(),
            KeyCode::Char('j') => transcript.scroll_line_down(),
            KeyCode::PageUp | KeyCode::Char('b') => transcript.scroll_page_up(),
            KeyCode::PageDown | KeyCode::Char(' ' | 'f') => transcript.scroll_page_down(),
            KeyCode::Home | KeyCode::Char('g') => transcript.scroll_to_top(),
            KeyCode::End | KeyCode::Char('G') => transcript.scroll_to_bottom(),
            _ => {}
        }
        LocalAgentsKeyResult::Handled
    }

    /// Move the panel's selection and show the row it lands on.
    fn switch_background_row(&mut self, key: &KeyEvent) -> LocalAgentsKeyResult {
        match self.handle_local_agents_key(key) {
            LocalAgentsKeyResult::Handled => self
                .follow_selected_background_row()
                .map_or(LocalAgentsKeyResult::Handled, LocalAgentsKeyResult::Emit),
            result => result,
        }
    }

    /// The wheel scrolls the viewer; the main transcript underneath never
    /// scrolls while it is open.
    pub(super) fn scroll_background_viewer(&mut self, down: bool) -> bool {
        if !self.background_viewer_visible() {
            return false;
        }
        if let Some(viewer) = self.background_viewer.as_mut() {
            if down {
                viewer.transcript.scroll_line_down();
            } else {
                viewer.transcript.scroll_line_up();
            }
        }
        self.core.mark_dirty();
        true
    }

    /// Paint the viewer over the whole transcript area: one header line, then
    /// the rows.
    pub(super) fn render_background_viewer(&mut self, frame: &mut Frame<'_>, area: Rect) {
        let Some(mut viewer) = self.background_viewer.take() else {
            return;
        };
        viewer.area = area;
        if !area.is_empty() {
            frame.render_widget(Clear, area);
            let header = Rect { height: 1, ..area };
            let body = Rect { y: area.y + 1, height: area.height - 1, ..area };
            self.render_background_viewer_header(frame, header, &viewer.target);
            let muted = self.core.styles.muted_text_style();
            if !viewer.loaded {
                frame.render_widget(Paragraph::new(Line::styled("Loading…", muted)), body);
            } else if viewer.rows.is_empty() {
                frame.render_widget(Paragraph::new(Line::styled("Nothing to show yet.", muted)), body);
            } else if !body.is_empty() {
                TranscriptWidget::new(&mut viewer.transcript).render(body, frame.buffer_mut());
            }
        }
        self.background_viewer = Some(viewer);
    }

    fn render_background_viewer_header(&mut self, frame: &mut Frame<'_>, row: Rect, target: &BackgroundTarget) {
        let muted = self.core.styles.muted_text_style();
        let entry = self.local_agents_state.entry(target);
        let label = entry.map_or(target.id.as_str(), |entry| entry.display_label.as_str());
        let mut facts = String::new();
        if let Some(entry) = entry {
            facts = format!(" · {}", self.local_agents_state.status_text(entry));
            if let Some(elapsed) = elapsed(entry, unix_millis()) {
                facts.push_str(&format!(" · {}", format_turn_elapsed(elapsed)));
            }
        }
        let hint_width = BACK_HINT.len() as u16;
        let shows_hint = row.width >= hint_width.saturating_mul(2);
        let title_width = row.width - if shows_hint { hint_width + 1 } else { 0 };
        // The label gives way first: a long command must not hide its status.
        let label_width = usize::from(title_width).saturating_sub(facts.chars().count()).max(1);
        let title = Line::from(vec![
            Span::styled(
                truncate_within(label, label_width, "…"),
                self.core.styles.accent_style().add_modifier(Modifier::BOLD),
            ),
            Span::styled(facts, muted),
        ]);
        frame.render_widget(Paragraph::new(title), Rect { width: title_width, ..row });
        if shows_hint {
            let hint = Rect::new(row.right() - hint_width, row.y, hint_width, 1);
            frame.render_widget(Paragraph::new(Line::styled(BACK_HINT, muted)), hint);
            self.core.cta.register_key_hints(hint, BACK_HINT);
        }
    }
}
