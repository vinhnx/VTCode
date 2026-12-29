use crate::tui::core_tui::session::list_navigator::ListNavigator;
use crate::tui::core_tui::types::{ExecSessionAction, LocalAgentEntry, LocalAgentKind};
use hashbrown::HashSet;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{AppSession, InlineEvent};

#[derive(Clone, Debug, Default)]
pub(super) struct LocalAgentsState {
    /// Whether the panel owns `Enter`. An auto-opened panel leaves the composer
    /// in charge until the user navigates it; typing gives the focus back.
    focused: bool,
    entries: Vec<LocalAgentEntry>,
    navigator: ListNavigator,
    active_ids: HashSet<String>,
    /// List body rect from the last inline bottom-dock paint (mouse hit-testing).
    list_area: Option<ratatui::layout::Rect>,
    /// Outer inline panel rect from the last paint (mouse hit-testing).
    panel_area: Option<ratatui::layout::Rect>,
    expanded: bool,
    /// The row and key of a click that would end live work, until the user
    /// confirms it or does something else.
    stop_question: Option<(String, char)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct LocalAgentsUpdate {
    pub(super) has_new_delegated_entries: bool,
}

pub(super) enum LocalAgentsKeyResult {
    NotHandled,
    Handled,
    Emit(InlineEvent),
}

impl LocalAgentsState {
    pub(super) fn set_entries(&mut self, entries: Vec<LocalAgentEntry>) -> LocalAgentsUpdate {
        let previous_id = self.selected_entry().map(|entry| entry.id.clone());
        let next_active_ids = entries.iter().map(|entry| entry.id.clone()).collect::<HashSet<_>>();
        let has_new_delegated_entries = entries
            .iter()
            .any(|entry| entry.kind == LocalAgentKind::Delegated && !self.active_ids.contains(entry.id.as_str()));
        self.entries = entries;
        self.navigator.set_item_count(self.entries.len());
        self.active_ids = next_active_ids;

        if self.entries.is_empty() {
            return LocalAgentsUpdate { has_new_delegated_entries };
        }

        if let Some(previous_id) = previous_id
            && let Some(index) = self.entries.iter().position(|entry| entry.id == previous_id)
        {
            self.navigator.select_index(index);
            return LocalAgentsUpdate { has_new_delegated_entries };
        }

        self.navigator.select_first();
        LocalAgentsUpdate { has_new_delegated_entries }
    }

    pub(super) fn entries(&self) -> &[LocalAgentEntry] {
        &self.entries
    }

    /// Number of entries still in a loading state (running subagents,
    /// background subprocesses, or retained exec sessions). Single source for
    /// both the drawer shimmer and the global background loading signal.
    pub(super) fn loading_count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.is_loading()).count()
    }

    /// Whether a delegated subagent is still running: the attention signal
    /// that keeps an auto-opened panel up and retries a blocked auto-open.
    pub(super) fn has_live_delegated(&self) -> bool {
        self.live_delegated_count() > 0
    }

    pub(super) fn live_delegated_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.kind == LocalAgentKind::Delegated && entry.is_loading())
            .count()
    }

    /// Retained terminal rows (completed / failed / stopped / exited).
    pub(super) fn finished_count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.is_finished()).count()
    }

    pub(super) fn set_list_area(&mut self, area: Option<ratatui::layout::Rect>) {
        self.list_area = area;
    }

    pub(super) fn list_area(&self) -> Option<ratatui::layout::Rect> {
        self.list_area
    }

    pub(super) fn set_panel_area(&mut self, area: Option<ratatui::layout::Rect>) {
        self.panel_area = area;
    }

    pub(super) fn panel_area(&self) -> Option<ratatui::layout::Rect> {
        self.panel_area
    }

    pub(super) fn is_expanded(&self) -> bool {
        self.expanded
    }

    pub(super) fn toggle_expanded(&mut self) -> bool {
        self.expanded.toggle();
        self.expanded
    }

    fn has_entries(&self) -> bool {
        !self.entries.is_empty()
    }

    pub(super) fn selected(&self) -> Option<usize> {
        self.navigator.selected()
    }

    pub(super) fn select_index(&mut self, index: usize) -> bool {
        self.navigator.select_index(index)
    }

    pub(super) fn move_selection_up(&mut self) -> bool {
        self.navigator.move_up()
    }

    pub(super) fn move_selection_down(&mut self) -> bool {
        self.navigator.move_down()
    }

    fn page_up(&mut self, step: usize) -> bool {
        self.navigator.page_up(step)
    }

    fn page_down(&mut self, step: usize) -> bool {
        self.navigator.page_down(step)
    }

    pub(super) fn set_visible_rows(&mut self, rows: usize) {
        self.navigator.set_visible_rows(rows);
    }

    fn visible_rows(&self) -> usize {
        self.navigator.visible_rows()
    }

    pub(super) fn scroll_offset(&self) -> usize {
        self.navigator.scroll_offset()
    }

    pub(super) fn set_scroll_offset(&mut self, offset: usize) {
        self.navigator.set_scroll_offset(offset);
    }

    /// Whether a clicked hint has to be confirmed first. Only ending work that
    /// is still running does, because its progress is lost; the matching key
    /// acts at once. A second click for the same row and key is the answer.
    pub(super) fn asks_before_stop(&mut self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        let asked = self.stop_question.take();
        let KeyCode::Char(key @ ('k' | 'x')) = code else {
            // Esc answers the question instead of closing the drawer.
            return asked.is_some() && code == KeyCode::Esc;
        };
        let question = self
            .selected_entry()
            .filter(|entry| entry.is_loading() && modifiers == KeyModifiers::CONTROL)
            .map(|entry| (entry.id.clone(), key));
        if question.is_none() || question == asked {
            return false;
        }
        self.stop_question = question;
        true
    }

    pub(super) fn withdraw_stop_question(&mut self) {
        self.stop_question = None;
    }

    /// The hints that answer the open question, and the name of its row.
    pub(super) fn stop_question(&self) -> Option<(&'static str, &str)> {
        let (id, key) = self.stop_question.as_ref()?;
        let entry = self.selected_entry().filter(|entry| entry.id == *id && entry.is_loading())?;
        // These sit left of the hints they replace, so that the second half of
        // a double click misses them.
        let answers = if *key == 'k' {
            "Ctrl+K stop it · Esc keep it"
        } else {
            "Ctrl+X close it · Esc keep it"
        };
        Some((answers, &entry.display_label))
    }

    fn selected_entry(&self) -> Option<&LocalAgentEntry> {
        self.selected().and_then(|index| self.entries.get(index))
    }
}

impl AppSession {
    pub(crate) fn local_agents_is_expanded(&self) -> bool {
        self.local_agents_state.is_expanded()
    }

    pub(crate) fn local_agents_entry_count(&self) -> usize {
        self.local_agents_state.entries().len()
    }

    pub(super) fn should_open_local_agents_with_down(
        &self,
        key: &KeyEvent,
        has_control: bool,
        has_alt: bool,
        has_command: bool,
    ) -> bool {
        matches!(key.code, KeyCode::Down)
            && !has_control
            && !has_alt
            && !has_command
            && !self.local_agents_visible()
            && !self.has_active_overlay()
            && self.core.input_manager.content().trim().is_empty()
            && self.core.input_manager.history_index().is_none()
            && self.local_agents_state.has_entries()
    }

    pub(super) fn local_agents_focused(&self) -> bool {
        self.local_agents_state.focused
    }

    pub(super) fn set_local_agents_focus(&mut self, focused: bool) {
        if self.local_agents_state.focused != focused {
            self.local_agents_state.focused = focused;
            self.sync_transient_focus();
        }
    }

    /// Whether Enter, Ctrl and Alt shortcuts act on the selected row. A message
    /// typed while agents work belongs to the main agent, and so do the keys
    /// that edit it: Ctrl+K deletes text there, it does not stop an agent.
    pub(super) fn local_agents_own_shortcuts(&self) -> bool {
        self.local_agents_state.focused || self.core.input_manager.content().trim().is_empty()
    }

    pub(super) fn handle_local_agents_key(&mut self, key: &KeyEvent) -> LocalAgentsKeyResult {
        if !self.local_agents_visible() {
            return LocalAgentsKeyResult::NotHandled;
        }

        let owns_shortcuts = self.local_agents_own_shortcuts();
        let was_asked = self.local_agents_state.stop_question().is_some();
        self.local_agents_state.withdraw_stop_question();
        if was_asked {
            self.mark_dirty();
            if key.code == KeyCode::Esc {
                return LocalAgentsKeyResult::Handled;
            }
        }
        if !owns_shortcuts
            && matches!(key.code, KeyCode::Char(_))
            && key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return LocalAgentsKeyResult::NotHandled;
        }

        self.set_local_agents_focus(match key.code {
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown => true,
            KeyCode::Char('n' | 'p') if key.modifiers.contains(KeyModifiers::CONTROL) => true,
            KeyCode::Char(_) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => false,
            KeyCode::Backspace | KeyCode::Delete | KeyCode::Left | KeyCode::Right => false,
            _ => self.local_agents_state.focused,
        });

        match key.code {
            KeyCode::Up => {
                self.local_agents_state.move_selection_up();
                self.mark_dirty();
                LocalAgentsKeyResult::Handled
            }
            KeyCode::Down => {
                self.local_agents_state.move_selection_down();
                self.mark_dirty();
                LocalAgentsKeyResult::Handled
            }
            KeyCode::PageUp => {
                let step = self.local_agents_state.visible_rows().max(1);
                self.local_agents_state.page_up(step);
                self.mark_dirty();
                LocalAgentsKeyResult::Handled
            }
            KeyCode::PageDown => {
                let step = self.local_agents_state.visible_rows().max(1);
                self.local_agents_state.page_down(step);
                self.mark_dirty();
                LocalAgentsKeyResult::Handled
            }
            KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.local_agents_state.move_selection_down();
                self.mark_dirty();
                LocalAgentsKeyResult::Handled
            }
            KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(event) = self.selected_exec_session_action_event(ExecSessionAction::Preview) {
                    LocalAgentsKeyResult::Emit(event)
                } else {
                    self.local_agents_state.move_selection_up();
                    self.mark_dirty();
                    LocalAgentsKeyResult::Handled
                }
            }
            KeyCode::Char('r') | KeyCode::Char('R') if key.modifiers.contains(KeyModifiers::CONTROL) => self
                .selected_exec_session_action_event(ExecSessionAction::Focus)
                .map_or(LocalAgentsKeyResult::NotHandled, LocalAgentsKeyResult::Emit),
            KeyCode::Char('o') | KeyCode::Char('O') if key.modifiers.contains(KeyModifiers::ALT) => self
                .selected_local_agent_transcript_event()
                .map_or(LocalAgentsKeyResult::Handled, LocalAgentsKeyResult::Emit),
            KeyCode::Char('k') | KeyCode::Char('K') if key.modifiers.contains(KeyModifiers::CONTROL) => self
                .selected_local_agent_stop_event()
                .map_or(LocalAgentsKeyResult::Handled, LocalAgentsKeyResult::Emit),
            KeyCode::Char('x') | KeyCode::Char('X') if key.modifiers.contains(KeyModifiers::CONTROL) => self
                .selected_local_agent_force_cancel_event()
                .map_or(LocalAgentsKeyResult::Handled, LocalAgentsKeyResult::Emit),
            KeyCode::Char('e') | KeyCode::Char('E') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.local_agents_state.toggle_expanded();
                self.mark_dirty();
                LocalAgentsKeyResult::Handled
            }
            KeyCode::Enter if owns_shortcuts => self
                .selected_local_agent_inspect_event()
                .map_or(LocalAgentsKeyResult::Handled, LocalAgentsKeyResult::Emit),
            KeyCode::Esc => {
                self.close_local_agents_drawer(true);
                self.mark_dirty();
                LocalAgentsKeyResult::Handled
            }
            _ => LocalAgentsKeyResult::NotHandled,
        }
    }

    /// Enter on a row. A delegated child opens its transcript viewer right
    /// here: routing it through a submitted `/agent inspect` would wait in
    /// the input queue until the running turn ends.
    fn selected_local_agent_inspect_event(&mut self) -> Option<InlineEvent> {
        let entry = self.local_agents_state.selected_entry()?.clone();
        self.mark_dirty();
        Some(InlineEvent::Submit(
            match entry.kind {
                LocalAgentKind::Delegated => return Some(self.open_subagent_viewer(&entry)),
                LocalAgentKind::Background => {
                    format!("/subprocesses inspect {}", entry.id)
                }
                LocalAgentKind::ExecSession => {
                    return Some(InlineEvent::ExecSessionAction { id: entry.id, action: ExecSessionAction::Inspect });
                }
            }
            .into(),
        ))
    }

    fn selected_local_agent_transcript_event(&mut self) -> Option<InlineEvent> {
        let path = self
            .local_agents_state
            .selected_entry()?
            .transcript_path
            .as_ref()?
            .display()
            .to_string();
        self.mark_dirty();
        Some(InlineEvent::OpenFileInEditor(path))
    }

    fn selected_local_agent_stop_event(&mut self) -> Option<InlineEvent> {
        let entry = self.local_agents_state.selected_entry()?.clone();
        self.mark_dirty();
        Some(InlineEvent::Submit(
            match entry.kind {
                LocalAgentKind::Delegated => {
                    format!("/agent close {}", entry.id)
                }
                LocalAgentKind::Background => {
                    format!("/subprocesses stop {}", entry.id)
                }
                LocalAgentKind::ExecSession => {
                    return Some(InlineEvent::ExecSessionAction {
                        id: entry.id,
                        action: ExecSessionAction::GracefulTerminate,
                    });
                }
            }
            .into(),
        ))
    }

    fn selected_local_agent_force_cancel_event(&mut self) -> Option<InlineEvent> {
        let entry = self.local_agents_state.selected_entry()?.clone();
        self.mark_dirty();
        Some(InlineEvent::Submit(
            match entry.kind {
                LocalAgentKind::Delegated => {
                    format!("/agent close {}", entry.id)
                }
                LocalAgentKind::Background => {
                    format!("/subprocesses cancel {}", entry.id)
                }
                LocalAgentKind::ExecSession => {
                    return Some(InlineEvent::ExecSessionAction {
                        id: entry.id,
                        action: ExecSessionAction::ForceTerminateOrClose,
                    });
                }
            }
            .into(),
        ))
    }

    fn selected_exec_session_action_event(&mut self, action: ExecSessionAction) -> Option<InlineEvent> {
        let entry = self.local_agents_state.selected_entry()?.clone();
        if entry.kind != LocalAgentKind::ExecSession {
            return None;
        }
        self.mark_dirty();
        Some(InlineEvent::ExecSessionAction { id: entry.id, action })
    }
}
