//! Quit confirmation while a turn runs. The interaction loop cannot show it
//! then, because it is parked until the turn ends.

use std::sync::Arc;

use tokio::sync::Notify;
use vtcode_ui::tui::app::{InlineEvent, InlineHandle, InlineListSelection, TransientEvent, TransientSubmission};

use crate::agent::runloop::unified::overlay_prompt::is_quit_dialog_answer;
use crate::agent::runloop::unified::quit_guard::{QUIT_STOP_ACTION, assess_quit_work, quit_confirm_request};
use crate::agent::runloop::unified::state::{CtrlCState, MidTurnDialog};
use crate::agent::runloop::unified::stop_requests::{StopHandleSlot, host_exec_registry};

struct OpenDialog {
    generation: u64,
    _surface: MidTurnDialog,
}

pub(super) struct BusyQuit {
    state: Arc<CtrlCState>,
    notify: Arc<Notify>,
    handles: Option<StopHandleSlot>,
    /// A quit is pending, but a prompt still owns the input surface.
    waiting: bool,
    dialog: Option<OpenDialog>,
}

impl BusyQuit {
    pub(super) fn new(state: Arc<CtrlCState>, notify: Arc<Notify>, handles: Option<StopHandleSlot>) -> Self {
        Self {
            state,
            notify,
            handles,
            waiting: false,
            dialog: None,
        }
    }

    /// Resolves when a quit that could not be asked yet may be asked now.
    pub(super) async fn retry(&self) {
        if self.waiting {
            self.state.mid_turn_dialog_available().await;
        } else {
            std::future::pending::<()>().await;
        }
    }

    /// Ask about a pending quit. Returns whether the dialog was opened.
    pub(super) async fn ask(&mut self, handle: &InlineHandle) -> bool {
        if self.state.is_quit_confirmed() {
            self.dialog = None;
        }
        let Some(generation) = self.state.pending_quit_generation() else {
            self.waiting = false;
            return false;
        };
        if self.dialog.is_some() {
            return false;
        }
        // Assess before claiming the surface: once the dialog counts as open,
        // another quit key skips it, and the user has not seen it yet.
        let registry = self.handles.as_ref().and_then(host_exec_registry);
        let assessment = assess_quit_work(registry.as_ref(), true, self.state.visible_queued_count()).await;
        if self.state.pending_quit_generation() != Some(generation) {
            self.waiting = self.state.is_quit_pending();
            return false;
        }
        let Some(surface) = self.state.open_mid_turn_dialog() else {
            // No turn runs (the interaction loop asks), or a prompt is still
            // closing. Ask again once a turn owns a free surface.
            self.waiting = true;
            return false;
        };
        self.waiting = false;
        self.dialog = Some(OpenDialog { generation, _surface: surface });
        handle.show_transient(quit_confirm_request(&assessment));
        handle.force_redraw();
        true
    }

    /// Apply the dialog's answer. Returns whether `event` was that answer.
    pub(super) fn answer(&mut self, event: &InlineEvent, handle: &InlineHandle) -> bool {
        if self.dialog.is_none() || !is_quit_dialog_answer(event) {
            return false;
        }
        let Some(dialog) = self.dialog.take() else { return false };
        let stop = matches!(
            event,
            InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
                InlineListSelection::ConfigAction(action)
            ))) if action == QUIT_STOP_ACTION
        );
        if stop {
            let _ = self.state.confirm_quit(dialog.generation);
        } else {
            let _ = self.state.stay_mid_turn(dialog.generation);
        }
        // Close before `dialog` drops: a waiting prompt opens right after.
        handle.close_modal();
        handle.force_redraw();
        drop(dialog);
        self.notify.notify_one();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::runloop::unified::overlay_prompt::is_answered_mid_turn;
    use crate::agent::runloop::unified::quit_guard::QUIT_STAY_ACTION;

    fn fixture() -> (Arc<CtrlCState>, BusyQuit, vtcode_ui::tui::app::HostSession) {
        let state = Arc::new(CtrlCState::new());
        let quit = BusyQuit::new(Arc::clone(&state), Arc::new(Notify::new()), None);
        (state, quit, vtcode_ui::tui::app::new_host_session())
    }

    fn choose(action: &str) -> InlineEvent {
        InlineEvent::Transient(TransientEvent::Submitted(TransientSubmission::Selection(
            InlineListSelection::ConfigAction(action.into()),
        )))
    }

    #[tokio::test]
    async fn stay_keeps_the_turn_and_retires_its_queued_events() {
        for answer in [
            choose(QUIT_STAY_ACTION),
            InlineEvent::Transient(TransientEvent::Cancelled),
        ] {
            let (state, mut quit, host) = fixture();
            let handle = &host.session.handle;
            let _turn = state.begin_turn();
            let _ = state.request_quit_intent();
            assert!(quit.ask(handle).await, "a running turn must not delay the dialog");
            assert!(!quit.ask(handle).await, "one dialog at a time");

            state.note_mid_turn_dialog_answer();
            assert!(quit.answer(&answer, handle));
            assert!(!state.is_quit_pending());
            assert!(!state.is_exit_requested());
            assert!(!state.is_quit_dialog_open());
            // What the parked session channel still holds.
            assert!(is_answered_mid_turn(&state, &InlineEvent::Exit));
            assert!(is_answered_mid_turn(&state, &answer));
            assert!(!is_answered_mid_turn(&state, &answer), "a later answer belongs to a later prompt");
        }
    }

    #[tokio::test]
    async fn stop_commits_the_quit() {
        let (state, mut quit, host) = fixture();
        let _turn = state.begin_turn();
        let _ = state.request_quit_intent();
        assert!(quit.ask(&host.session.handle).await);
        assert!(quit.answer(&choose(QUIT_STOP_ACTION), &host.session.handle));
        assert!(state.is_exit_requested());
    }

    #[tokio::test]
    async fn quit_waits_for_the_open_prompt_then_asks() {
        let (state, mut quit, host) = fixture();
        let _turn = state.begin_turn();
        let prompt = state.begin_prompt().await;
        let _ = state.request_quit_intent();
        assert!(!quit.ask(&host.session.handle).await);
        drop(prompt);
        quit.retry().await;
        assert!(quit.ask(&host.session.handle).await);
    }

    #[tokio::test]
    async fn an_idle_quit_is_left_to_the_interaction_loop() {
        let (state, mut quit, host) = fixture();
        let _ = state.request_quit_intent();
        assert!(!quit.ask(&host.session.handle).await);
        assert!(state.is_quit_pending());
    }
}
