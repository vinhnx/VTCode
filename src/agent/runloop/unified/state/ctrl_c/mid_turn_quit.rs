//! Input ownership while a turn runs. The interaction loop is parked then, so
//! a quit or link confirmation is shown by the settings task instead. This
//! tracks who owns the input surface, so that dialog and a turn prompt (an
//! approval, a question) never overlap.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;

use super::CtrlCState;

#[derive(Default)]
pub(super) struct MidTurnQuit {
    surface: Mutex<Surface>,
    changed: Notify,
}

#[derive(Default)]
struct Surface {
    /// Work that parks the interaction loop. Counted, because a turn can hand
    /// over to the next one without waking the loop.
    turns: usize,
    prompts: usize,
    dialog: bool,
    /// The settings task shows a picker or a goal confirmation. A prompt may
    /// replace it, which ends it.
    settings_dialog: bool,
    /// Stay was chosen. `Exit` events queued before that choice are stale
    /// until a new quit intent is recorded.
    quit_answered: bool,
}

impl Surface {
    fn is_free(&self) -> bool {
        self.turns > 0 && self.prompts == 0 && !self.dialog
    }
}

impl MidTurnQuit {
    fn lock(&self) -> MutexGuard<'_, Surface> {
        self.surface.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut Surface)) {
        change(&mut self.lock());
        self.changed.notify_waiters();
    }

    pub(super) fn clear_answered_quit(&self) {
        self.lock().quit_answered = false;
    }

    pub(super) fn wake(&self) {
        self.changed.notify_waiters();
    }
}

/// Held while the interaction loop is parked.
pub(crate) struct ActiveTurn(Arc<CtrlCState>);

impl Drop for ActiveTurn {
    fn drop(&mut self) {
        self.0
            .mid_turn_quit
            .update(|surface| surface.turns = surface.turns.saturating_sub(1));
    }
}

/// Held while a blocking prompt owns the input surface.
pub(crate) struct PromptOwner(Arc<CtrlCState>);

impl Drop for PromptOwner {
    fn drop(&mut self) {
        self.0
            .mid_turn_quit
            .update(|surface| surface.prompts = surface.prompts.saturating_sub(1));
    }
}

/// Held while a dialog that the settings task opened owns the input surface.
pub(crate) struct MidTurnDialog(Arc<CtrlCState>);

impl Drop for MidTurnDialog {
    fn drop(&mut self) {
        self.0.set_quit_dialog_open(false);
        self.0.mid_turn_quit.update(|surface| surface.dialog = false);
    }
}

impl CtrlCState {
    pub(crate) fn begin_turn(self: &Arc<Self>) -> ActiveTurn {
        self.mid_turn_quit.update(|surface| surface.turns += 1);
        ActiveTurn(Arc::clone(self))
    }

    /// Take the input surface for a blocking prompt, waiting out an open
    /// mid-turn quit dialog. Nested calls by one prompt do not wait.
    pub(crate) async fn begin_prompt(self: &Arc<Self>) -> PromptOwner {
        loop {
            let changed = self.mid_turn_quit.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let mut surface = self.mid_turn_quit.lock();
                if !surface.dialog || self.is_quit_confirmed() {
                    surface.prompts += 1;
                    surface.settings_dialog = false;
                    return PromptOwner(Arc::clone(self));
                }
            }
            changed.await;
        }
    }

    /// Whether the interaction loop is parked because a turn owns the session.
    pub(crate) fn is_turn_active(&self) -> bool {
        self.mid_turn_quit.lock().turns > 0
    }

    /// Claim the input surface for a dialog. `None` when no turn runs (the
    /// interaction loop asks then) or a prompt owns the input.
    pub(crate) fn open_mid_turn_dialog(self: &Arc<Self>) -> Option<MidTurnDialog> {
        let mut surface = self.mid_turn_quit.lock();
        if !surface.is_free() {
            return None;
        }
        surface.dialog = true;
        Some(MidTurnDialog(Arc::clone(self)))
    }

    /// Claim the input surface for the quit dialog, where another quit key
    /// means "quit now".
    pub(crate) fn open_mid_turn_quit_dialog(self: &Arc<Self>) -> Option<MidTurnDialog> {
        let dialog = self.open_mid_turn_dialog()?;
        self.set_quit_dialog_open(true);
        Some(dialog)
    }

    /// Resolves once [`Self::open_mid_turn_dialog`] can succeed.
    pub(crate) async fn mid_turn_dialog_available(&self) {
        loop {
            let changed = self.mid_turn_quit.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if self.mid_turn_quit.lock().is_free() {
                return;
            }
            changed.await;
        }
    }

    /// Resolves once a dialog can open, or no turn runs that could need one.
    pub(crate) async fn mid_turn_surface_released(&self) {
        loop {
            let changed = self.mid_turn_quit.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let surface = self.mid_turn_quit.lock();
                if surface.turns == 0 || surface.is_free() {
                    return;
                }
            }
            changed.await;
        }
    }

    /// Whether a blocking prompt of the turn owns the input.
    pub(crate) fn is_prompt_open(&self) -> bool {
        self.mid_turn_quit.lock().prompts > 0
    }

    /// Whether a dialog of the settings task owns the input, and so every
    /// answer that the user gives now.
    pub(crate) fn is_mid_turn_dialog_open(&self) -> bool {
        self.mid_turn_quit.lock().dialog
    }

    /// Record whether the settings task shows a picker or goal confirmation.
    /// An open prompt keeps the input.
    pub(crate) fn set_settings_dialog_open(&self, open: bool) {
        let mut surface = self.mid_turn_quit.lock();
        surface.settings_dialog = open && surface.prompts == 0;
    }

    /// False once a prompt has replaced the picker or goal confirmation.
    pub(crate) fn is_settings_dialog_open(&self) -> bool {
        self.mid_turn_quit.lock().settings_dialog
    }

    /// Release the pending quit and mark its queued `Exit` events as handled.
    pub(crate) fn stay_mid_turn(&self, generation: u64) -> bool {
        self.mid_turn_quit.lock().quit_answered = true;
        self.cancel_quit(generation)
    }

    /// Whether a queued `Exit` event was already answered with Stay.
    pub(crate) fn is_answered_quit_event(&self) -> bool {
        self.mid_turn_quit.lock().quit_answered && !self.is_quit_pending() && !self.is_quit_confirmed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dialog_and_prompt_never_share_the_input_surface() {
        let state = Arc::new(CtrlCState::new());
        assert!(state.open_mid_turn_dialog().is_none(), "the interaction loop asks when no turn runs");

        let turn = state.begin_turn();
        let prompt = state.begin_prompt().await;
        assert!(state.open_mid_turn_dialog().is_none(), "a turn prompt owns the input");
        drop(prompt);

        let dialog = state
            .open_mid_turn_quit_dialog()
            .expect("the turn is running and no prompt is open");
        assert!(state.is_quit_dialog_open());
        assert!(state.open_mid_turn_dialog().is_none(), "one dialog at a time");
        let waiting = tokio::spawn({
            let state = Arc::clone(&state);
            async move { state.begin_prompt().await }
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished(), "a prompt must wait for the quit answer");
        drop(dialog);
        assert!(!state.is_quit_dialog_open());
        drop(waiting.await.expect("prompt opens after the dialog"));

        drop(turn);
        assert!(state.open_mid_turn_dialog().is_none());
    }

    #[test]
    fn stay_retires_queued_quits_until_a_new_intent() {
        let state = Arc::new(CtrlCState::new());
        let _ = state.request_quit_intent();
        let generation = state.pending_quit_generation().expect("pending");
        assert!(!state.is_answered_quit_event(), "an unanswered quit is live");
        assert!(state.stay_mid_turn(generation));
        assert!(state.is_answered_quit_event());

        let _ = state.request_quit_intent();
        assert!(!state.is_answered_quit_event(), "a new keypress must ask again");
    }

    #[test]
    fn the_loop_stays_parked_until_the_last_holder_is_done() {
        let state = Arc::new(CtrlCState::new());
        let turn = state.begin_turn();
        let next = state.begin_turn();
        drop(turn);
        assert!(state.is_turn_active());
        drop(next);
        assert!(!state.is_turn_active());
    }

    #[tokio::test]
    async fn a_prompt_ends_the_settings_dialog_it_replaces() {
        let state = Arc::new(CtrlCState::new());
        state.set_settings_dialog_open(true);
        let prompt = state.begin_prompt().await;
        assert!(!state.is_settings_dialog_open());
        state.set_settings_dialog_open(true);
        assert!(!state.is_settings_dialog_open(), "the prompt owns the input");
        drop(prompt);
    }

    #[test]
    fn a_link_dialog_is_not_a_quit_dialog() {
        let state = Arc::new(CtrlCState::new());
        let _turn = state.begin_turn();
        let dialog = state.open_mid_turn_dialog().expect("free surface");
        assert!(state.is_mid_turn_dialog_open());
        assert!(!state.is_quit_dialog_open(), "Ctrl+C must cancel here, not quit");
        drop(dialog);
        assert!(!state.is_mid_turn_dialog_open());
    }
}
