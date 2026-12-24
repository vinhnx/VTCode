//! Paused state of the prompt queue after a stop.

use super::*;

impl DesktopView {
    /// Whether queued prompts are waiting for the user after a stop.
    pub(in super::super) fn queue_is_paused(&self) -> bool {
        self.prompt_queue.queue_paused && self.visible_queue_depth() > 0
    }

    /// Resume the queue a stop paused. The service snapshot clears the state.
    pub(in super::super) fn resume_queue(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        if !self.request(protocol::method::TURN_QUEUE_RESUME, json!({ keys::SESSION_ID: session_id })) {
            self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
        }
        cx.notify();
    }
}
