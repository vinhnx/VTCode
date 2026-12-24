//! Input ownership while a turn runs. The interaction loop is parked then, so
//! a quit confirmation is shown by the settings task instead. This tracks who
//! owns the input surface, so that dialog and a turn prompt (an approval, a
//! question) never overlap, and so events the dialog already answered are not
//! answered again when the turn ends and the event channel drains.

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
    turn_active: bool,
    prompts: usize,
    dialog: Option<DialogPhase>,
    /// Stay was chosen. `Exit` events queued before that choice are stale
    /// until a new quit intent is recorded.
    quit_answered: bool,
    /// Dialog answers still queued in the session channel.
    queued_answers: usize,
}

impl Surface {
    fn is_free(&self) -> bool {
        self.turn_active && self.prompts == 0 && self.dialog.is_none()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogPhase {
    Asking,
    Answered,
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

/// Held while the turn loop runs.
pub(crate) struct ActiveTurn(Arc<CtrlCState>);

impl Drop for ActiveTurn {
    fn drop(&mut self) {
        self.0.mid_turn_quit.update(|surface| surface.turn_active = false);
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

/// Held while the mid-turn quit dialog owns the input surface.
pub(crate) struct MidTurnDialog(Arc<CtrlCState>);

impl Drop for MidTurnDialog {
    fn drop(&mut self) {
        self.0.set_quit_dialog_open(false);
        self.0.mid_turn_quit.update(|surface| surface.dialog = None);
    }
}

impl CtrlCState {
    pub(crate) fn begin_turn(self: &Arc<Self>) -> ActiveTurn {
        self.mid_turn_quit.update(|surface| surface.turn_active = true);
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
                if surface.dialog.is_none() || self.is_quit_confirmed() {
                    surface.prompts += 1;
                    return PromptOwner(Arc::clone(self));
                }
            }
            changed.await;
        }
    }

    /// Claim the input surface for the quit dialog. `None` when no turn runs
    /// (the interaction loop asks then) or a prompt owns the input.
    pub(crate) fn open_mid_turn_dialog(self: &Arc<Self>) -> Option<MidTurnDialog> {
        {
            let mut surface = self.mid_turn_quit.lock();
            if !surface.is_free() {
                return None;
            }
            surface.dialog = Some(DialogPhase::Asking);
        }
        self.set_quit_dialog_open(true);
        Some(MidTurnDialog(Arc::clone(self)))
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

    /// Record, before it is queued, that `event` answers the mid-turn dialog.
    pub(crate) fn note_mid_turn_dialog_answer(&self) {
        let mut surface = self.mid_turn_quit.lock();
        if surface.dialog == Some(DialogPhase::Asking) {
            surface.dialog = Some(DialogPhase::Answered);
            surface.queued_answers += 1;
        }
    }

    /// Whether the next dialog answer read from the session channel belongs
    /// to a mid-turn quit dialog that has already acted on it.
    pub(crate) fn take_queued_dialog_answer(&self) -> bool {
        let mut surface = self.mid_turn_quit.lock();
        let queued = surface.queued_answers > 0;
        surface.queued_answers = surface.queued_answers.saturating_sub(1);
        queued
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

        let dialog = state.open_mid_turn_dialog().expect("the turn is running and no prompt is open");
        assert!(state.is_quit_dialog_open());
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
    fn only_the_answer_to_the_dialog_is_retired() {
        let state = Arc::new(CtrlCState::new());
        state.note_mid_turn_dialog_answer();
        assert!(!state.take_queued_dialog_answer(), "no dialog was open");

        let _turn = state.begin_turn();
        let dialog = state.open_mid_turn_dialog().expect("dialog");
        state.note_mid_turn_dialog_answer();
        state.note_mid_turn_dialog_answer();
        drop(dialog);
        assert!(state.take_queued_dialog_answer());
        assert!(!state.take_queued_dialog_answer(), "one dialog has one answer");
    }
}
