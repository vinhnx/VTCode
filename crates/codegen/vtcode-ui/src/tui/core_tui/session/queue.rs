//! The TUI's mirror of the queued prompts, and their row in the composer stack.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};

use super::Session;
use super::action::Action;
use super::composer_stack::{StackAction, StackRow, StackTone};
use super::cta::CtaCommand;
use super::terminal_capabilities::queued_input_edit_hint;
use crate::tui::core_tui::types::InlineEvent;
use crate::tui::queue::{QueueEntryKind, QueueEntrySnapshot, mint_entry_id, push_capped};

/// Longest prompt text, in characters, that a one-line preview keeps.
const PREVIEW_MAX_CHARS: usize = 400;

/// Names a queued prompt in a click target. A row that moved up since the press
/// has another key, so a late release never hits the prompt that replaced it.
pub(crate) fn queue_entry_key(entry: &QueueEntrySnapshot) -> u64 {
    let mut hasher = DefaultHasher::new();
    entry.id.hash(&mut hasher);
    hasher.finish()
}

/// A queued prompt on one line. Entries can arrive over host sync, so terminal
/// controls and bidi marks are neutralized.
pub(crate) fn queue_entry_preview(entry: &QueueEntrySnapshot) -> String {
    let flattened = entry.label.replace(['\r', '\n'], " ⏎ ");
    vtcode_commons::sanitizer::sanitize_terminal_text(&flattened, PREVIEW_MAX_CHARS)
}

/// `2 queued`, `1 steering`, or `2 queued · 1 steering`.
pub(crate) fn queue_counts(entries: &VecDeque<QueueEntrySnapshot>) -> Vec<String> {
    let steering = entries.iter().filter(|entry| entry.kind == QueueEntryKind::Steer).count();
    [(entries.len() - steering, "queued"), (steering, "steering")]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, state)| format!("{count} {state}"))
        .collect()
}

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
        self.queue_changed();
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
        self.queue_changed();
    }

    fn queue_changed(&mut self) {
        self.sync_wizard_queued_hint();
        self.queued_inputs_preview_cache = None;
        self.mark_visual_dirty();
    }

    /// Take a queued prompt out of the queue and back into the composer. Text
    /// that it replaces there stays in the input history, one `Up` away.
    pub(crate) fn edit_queued_input(&mut self, index: usize) -> Option<InlineEvent> {
        let entry = self.queued_inputs.remove(index)?;
        self.queue_changed();
        self.clear_inline_prompt_suggestion();
        let replaced = self.input_manager.current_history_entry();
        self.input_manager.add_to_history(replaced);
        self.input_manager.set_content(entry.label.clone());
        self.input_compact_mode = self.input_compact_placeholder().is_some();
        self.scroll_manager.set_offset(0);
        self.sync_follow_state();
        self.mark_dirty();
        Some(retire_event(entry))
    }

    /// Drop a queued prompt without touching the composer.
    pub(crate) fn delete_queued_input(&mut self, index: usize) -> Option<InlineEvent> {
        let entry = self.queued_inputs.remove(index)?;
        self.queue_changed();
        Some(retire_event(entry))
    }

    /// Drop every queued prompt from the mirror; `false` when there was none.
    pub(crate) fn clear_queued_inputs(&mut self) -> bool {
        if self.queued_inputs.is_empty() {
            return false;
        }
        self.queued_inputs.clear();
        self.queue_changed();
        true
    }

    /// What the key that takes back the newest prompt reads as, if it is bound.
    fn queue_edit_hint(&self) -> Option<String> {
        let key = self.primary_binding_label(Action::EditQueue)?;
        Some(if self.rebindable_action_is_overridden(Action::EditQueue) {
            format!("{key} edit")
        } else {
            queued_input_edit_hint().to_string()
        })
    }

    pub(super) fn queue_stack_row(&self) -> Option<StackRow> {
        let next = self.queued_inputs.front()?;
        let mut counts = queue_counts(&self.queued_inputs).into_iter();
        let clear = StackAction {
            text: "clear".to_string(),
            command: CtaCommand::ClearQueue,
            mouse_only: true,
        };
        let edit = self.queue_edit_hint().map(|text| StackAction {
            text,
            command: CtaCommand::Action(Action::EditQueue),
            mouse_only: false,
        });
        Some(StackRow {
            label: "Queue",
            tone: StackTone::Active,
            live: false,
            status: counts.next().unwrap_or_default(),
            progress: counts.collect(),
            detail: format!("next: {}", queue_entry_preview(next)),
            command: CtaCommand::Action(Action::ToggleQueuePanel),
            actions: std::iter::once(clear)
                .chain(edit)
                .chain(self.toggle_key_action(Action::ToggleQueuePanel))
                .collect(),
        })
    }
}

/// Tells the host to drop the row that the mirror no longer has.
fn retire_event(entry: QueueEntrySnapshot) -> InlineEvent {
    InlineEvent::EditQueue {
        target_is_steer: entry.kind == QueueEntryKind::Steer,
        entry_id: Some(entry.id),
        text: entry.label,
    }
}
