use crate::tui::config::constants::ui;
use crate::tui::core_tui::session::composer_stack::{StackAction, StackRow, StackTone};
use crate::tui::core_tui::session::cta::CtaCommand;
use crate::tui::core_tui::session::list_navigator::ListNavigator;
use crate::tui::core_tui::types::{BackgroundTarget, ExecSessionAction, LocalAgentEntry, LocalAgentKind};
use hashbrown::HashSet;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{AppSession, InlineEvent};

/// Widest label of one task in the composer stack row.
const STACK_LABEL_COLUMNS: usize = 32;

#[derive(Clone, Debug, Default)]
pub(super) struct LocalAgentsState {
    /// Whether the panel owns `Enter`. An auto-opened panel leaves the composer
    /// in charge until the user navigates it; typing gives the focus back.
    focused: bool,
    entries: Vec<LocalAgentEntry>,
    navigator: ListNavigator,
    active_ids: HashSet<String>,
    /// Outer inline panel rect from the last paint (mouse hit-testing).
    panel_area: Option<ratatui::layout::Rect>,
    expanded: bool,
    /// The row of a click that would end live work, until the user confirms it
    /// or does something else.
    stop_question: Option<BackgroundTarget>,
    /// Live rows that were asked to stop. Asking again forces them.
    stop_requested: HashSet<BackgroundTarget>,
    /// Finished rows from before the current turn. They stay in the panel but
    /// no longer count in the composer stack and the status line.
    dismissed: HashSet<BackgroundTarget>,
}

/// One line of the panel's list. Headings cannot be selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PanelRow {
    Heading {
        commands: bool,
    },
    /// Index into [`LocalAgentsState::entries`].
    Entry(usize),
}

/// What `Ctrl+X` does to the selected row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StopStep {
    Stop,
    /// The row was asked to stop and is still running.
    ForceStop,
    /// Finished work leaves the list.
    Remove,
}

impl StopStep {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::ForceStop => "force stop",
            Self::Remove => "remove",
        }
    }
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
    /// Take a new snapshot, grouped into subagents then commands with live work
    /// first in each group. The selection follows its row.
    pub(super) fn set_entries(&mut self, mut entries: Vec<LocalAgentEntry>) -> LocalAgentsUpdate {
        entries.sort_by_key(|entry| (entry.kind.is_command(), !entry.is_loading()));
        let previous = self.selected().zip(self.selected_entry().map(LocalAgentEntry::target));
        let next_active_ids = entries.iter().map(|entry| entry.id.clone()).collect::<HashSet<_>>();
        let has_new_delegated_entries = entries
            .iter()
            .any(|entry| entry.kind == LocalAgentKind::Delegated && !self.active_ids.contains(entry.id.as_str()));
        self.entries = entries;
        self.navigator.set_item_count(self.entries.len());
        self.active_ids = next_active_ids;
        self.stop_requested
            .retain(|target| self.entries.iter().any(|entry| entry.is_loading() && entry.target() == *target));
        self.dismissed.retain(|target| {
            self.entries
                .iter()
                .any(|entry| entry.is_finished() && entry.target() == *target)
        });

        if let Some(last) = self.entries.len().checked_sub(1) {
            let index = previous.map_or(0, |(index, target)| {
                // A removed row hands the selection to the row that took its place.
                self.position(&target).unwrap_or(index.min(last))
            });
            self.navigator.select_index(index);
        }
        LocalAgentsUpdate { has_new_delegated_entries }
    }

    fn position(&self, target: &BackgroundTarget) -> Option<usize> {
        self.entries.iter().position(|entry| entry.target() == *target)
    }

    pub(super) fn entry(&self, target: &BackgroundTarget) -> Option<&LocalAgentEntry> {
        self.position(target).and_then(|index| self.entries.get(index))
    }

    /// The list as painted: each group with entries under its heading. The one
    /// mapping between entries and lines, for painting, height, and clicks.
    pub(super) fn panel_rows(&self) -> Vec<PanelRow> {
        let mut rows = Vec::with_capacity(self.entries.len() + 2);
        let mut group = None;
        for (index, entry) in self.entries.iter().enumerate() {
            let commands = entry.kind.is_command();
            if group != Some(commands) {
                group = Some(commands);
                rows.push(PanelRow::Heading { commands });
            }
            rows.push(PanelRow::Entry(index));
        }
        rows
    }

    fn stop_requested(&self, entry: &LocalAgentEntry) -> bool {
        self.stop_requested.contains(&entry.target())
    }

    /// A row's status as shown: a stop on its way counts as its own state.
    pub(super) fn status_text(&self, entry: &LocalAgentEntry) -> String {
        if entry.is_loading() && self.stop_requested(entry) {
            "stopping".to_string()
        } else {
            entry.status.to_string()
        }
    }

    /// What `Ctrl+X` does to the selected row now, if anything.
    pub(super) fn stop_step(&self) -> Option<StopStep> {
        let entry = self.selected_entry()?;
        match (entry.kind, entry.is_loading()) {
            (LocalAgentKind::Background | LocalAgentKind::ExecSession, true) if self.stop_requested(entry) => {
                Some(StopStep::ForceStop)
            }
            // Closing a subagent is final: there is no harder way to end it.
            (_, true) => Some(StopStep::Stop),
            (LocalAgentKind::Delegated | LocalAgentKind::ExecSession, false) => Some(StopStep::Remove),
            // Finished subprocesses have no dismissed state to move to.
            (LocalAgentKind::Background, false) => None,
        }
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

    /// Live rows, and rows that finished since the last turn began.
    fn current_entries(&self) -> impl Iterator<Item = &LocalAgentEntry> {
        self.entries.iter().filter(|entry| !self.dismissed.contains(&entry.target()))
    }

    /// Terminal rows (completed / failed / stopped / exited) not yet dismissed.
    pub(super) fn finished_count(&self) -> usize {
        self.current_entries().filter(|entry| entry.is_finished()).count()
    }

    fn dismiss_finished(&mut self) {
        let finished = self
            .entries
            .iter()
            .filter(|entry| entry.is_finished())
            .map(LocalAgentEntry::target);
        self.dismissed.extend(finished);
    }

    /// The composer stack row: how many tasks are in which state, then each
    /// task with its own status, live ones first.
    pub(super) fn stack_row(&self) -> Option<StackRow> {
        let mut entries: Vec<_> = self.current_entries().collect();
        entries.sort_by_key(|entry| !entry.is_loading());
        let live = self.loading_count();
        let failed = entries.iter().filter(|entry| entry.status.is_failure()).count();
        let finished = entries.len() - live - failed;
        let mut counts = [(live, "running"), (failed, "failed"), (finished, "finished")]
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, state)| format!("{count} {state}"));
        let status = counts.next()?;
        let only_commands = entries.iter().all(|entry| entry.kind.is_command());
        Some(StackRow {
            label: if only_commands { "Commands" } else { "Agents" },
            tone: if live > 0 {
                StackTone::Active
            } else if failed > 0 {
                StackTone::Error
            } else {
                StackTone::Done
            },
            live: live > 0,
            status,
            progress: counts.collect(),
            detail: entries
                .iter()
                .map(|entry| format!("{} {}", stack_label(&entry.display_label), self.status_text(entry)))
                .collect::<Vec<_>>()
                .join(", "),
            command: CtaCommand::ToggleLocalAgents,
            actions: vec![StackAction {
                text: "Alt+S".to_string(),
                command: CtaCommand::ToggleLocalAgents,
                mouse_only: false,
            }],
        })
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

    /// Whether a clicked hint has to be confirmed first. Only ending work that
    /// is still running does, because its progress is lost; the matching key
    /// acts at once. A second click for the same row is the answer.
    pub(super) fn asks_before_stop(&mut self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        let asked = self.stop_question.take();
        if code != KeyCode::Char('x') || modifiers != KeyModifiers::CONTROL {
            // Esc answers the question instead of closing the panel.
            return asked.is_some() && code == KeyCode::Esc;
        }
        // Forcing work that was already asked to stop loses nothing new.
        let question = self
            .selected_entry()
            .filter(|_| self.stop_step() == Some(StopStep::Stop))
            .map(LocalAgentEntry::target)
            .filter(|target| !self.stop_requested.contains(target));
        if question.is_none() || question == asked {
            return false;
        }
        self.stop_question = question;
        true
    }

    /// Ask whether to stop the selected row. Unlike the hint, a row's own stop
    /// button stays where it is while the question is open, so clicking it again
    /// is no answer. Returns `false` when there is nothing to ask: the row was
    /// already told to stop.
    pub(super) fn ask_to_stop(&mut self) -> bool {
        self.stop_question = self
            .selected_entry()
            .filter(|_| self.stop_step() == Some(StopStep::Stop))
            .map(LocalAgentEntry::target);
        self.stop_question.is_some()
    }

    pub(super) fn withdraw_stop_question(&mut self) {
        self.stop_question = None;
    }

    /// The hints that answer the open question, and the name of its row.
    pub(super) fn stop_question(&self) -> Option<(&'static str, &str)> {
        let target = self.stop_question.as_ref()?;
        let entry = self
            .selected_entry()
            .filter(|entry| entry.target() == *target && entry.is_loading())?;
        // These sit left of the hint they replace, so that the second half of
        // a double click misses them.
        Some(("Ctrl+X stop it · Esc keep", &entry.display_label))
    }

    pub(super) fn selected_entry(&self) -> Option<&LocalAgentEntry> {
        self.selected().and_then(|index| self.entries.get(index))
    }
}

/// A task's label, short enough for several to share a row. An agent chooses
/// its own label, so terminal controls are neutralized.
fn stack_label(label: &str) -> String {
    let flattened = label.split_whitespace().collect::<Vec<_>>().join(" ");
    let safe = vtcode_commons::sanitizer::sanitize_terminal_text(&flattened, flattened.chars().count());
    vtcode_commons::preview::truncate_with_ellipsis(&safe, STACK_LABEL_COLUMNS, "…")
}

impl AppSession {
    /// Pass the counts and the stack row for background work to the core, which
    /// paints them.
    pub(super) fn sync_background_summary(&mut self) {
        let state = &self.local_agents_state;
        self.core.set_background_activity_count(state.loading_count());
        self.core.set_awaited_agent_count(state.live_delegated_count());
        self.core.set_background_finished_count(state.finished_count());
        self.core.set_agents_stack_row(state.stack_row());
    }

    /// A new turn began, so results of the earlier ones are old news.
    pub(super) fn dismiss_finished_agents(&mut self) {
        self.local_agents_state.dismiss_finished();
        self.sync_background_summary();
    }

    pub(crate) fn local_agents_is_expanded(&self) -> bool {
        self.local_agents_state.is_expanded()
    }

    /// Lines the compact list asks for: its headings and a bounded number of
    /// entries, or one line for the empty state.
    pub(crate) fn local_agents_list_rows(&self) -> usize {
        let entries = self.local_agents_state.entries().len();
        let headings = self.local_agents_state.panel_rows().len() - entries;
        entries.clamp(1, ui::INLINE_LIST_MAX_ROWS) + headings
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
                self.local_agents_state.move_selection_up();
                self.mark_dirty();
                LocalAgentsKeyResult::Handled
            }
            KeyCode::Char('r') | KeyCode::Char('R') if key.modifiers.contains(KeyModifiers::CONTROL) => self
                .selected_command_input_event()
                .map_or(LocalAgentsKeyResult::NotHandled, LocalAgentsKeyResult::Emit),
            KeyCode::Char('o') | KeyCode::Char('O') if key.modifiers.contains(KeyModifiers::ALT) => self
                .selected_local_agent_transcript_event()
                .map_or(LocalAgentsKeyResult::Handled, LocalAgentsKeyResult::Emit),
            // Ctrl+K is the former stop key. It still works, unadvertised.
            KeyCode::Char('x' | 'X' | 'k' | 'K') if key.modifiers.contains(KeyModifiers::CONTROL) => self
                .stop_selected_event()
                .map_or(LocalAgentsKeyResult::Handled, LocalAgentsKeyResult::Emit),
            KeyCode::Char('e') | KeyCode::Char('E') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.local_agents_state.toggle_expanded();
                self.mark_dirty();
                LocalAgentsKeyResult::Handled
            }
            KeyCode::Enter if owns_shortcuts => self
                .open_selected_background_row()
                .map_or(LocalAgentsKeyResult::Handled, LocalAgentsKeyResult::Emit),
            KeyCode::Esc => {
                let stop_stream = self.close_local_agents_drawer(true);
                self.mark_dirty();
                stop_stream.map_or(LocalAgentsKeyResult::Handled, LocalAgentsKeyResult::Emit)
            }
            _ => LocalAgentsKeyResult::NotHandled,
        }
    }

    /// Enter on a row shows its live transcript or output right here: a
    /// submitted command would wait in the input queue until the turn ends.
    pub(super) fn open_selected_background_row(&mut self) -> Option<InlineEvent> {
        let target = self.local_agents_state.selected_entry()?.target();
        Some(self.open_background_viewer(target))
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

    /// Stop, force, or remove the selected row, whichever it is due.
    fn stop_selected_event(&mut self) -> Option<InlineEvent> {
        let step = self.local_agents_state.stop_step()?;
        let entry = self.local_agents_state.selected_entry()?;
        let (kind, target) = (entry.kind, entry.target());
        let id = target.id.clone();
        if step == StopStep::Stop {
            self.local_agents_state.stop_requested.insert(target);
            self.sync_background_summary();
        }
        self.mark_dirty();
        let command = match kind {
            LocalAgentKind::Delegated => format!("/agent close {id}"),
            LocalAgentKind::Background if step == StopStep::ForceStop => format!("/subprocesses cancel {id}"),
            LocalAgentKind::Background => format!("/subprocesses stop {id}"),
            LocalAgentKind::ExecSession => {
                let action = if step == StopStep::Stop {
                    ExecSessionAction::GracefulTerminate
                } else {
                    ExecSessionAction::ForceTerminateOrClose
                };
                return Some(InlineEvent::ExecSessionAction { id, action });
            }
        };
        Some(InlineEvent::Submit(command.into()))
    }

    /// Send submitted lines to the selected command's stdin, or stop doing so.
    fn selected_command_input_event(&mut self) -> Option<InlineEvent> {
        let entry = self
            .local_agents_state
            .selected_entry()
            .filter(|entry| entry.kind.is_command())?;
        let id = entry.id.clone();
        self.mark_dirty();
        Some(InlineEvent::ExecSessionAction { id, action: ExecSessionAction::Focus })
    }
}
