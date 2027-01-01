//! Controls of the whole prompt queue: resume after a stop, clear, collapse.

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

    /// Remove every queued prompt. The rows leave with the service snapshot, so
    /// one that a turn takes first still gets its transcript echo.
    pub(in super::super) fn clear_queue(&mut self, cx: &mut Context<Self>) {
        let Some(session_id) = self.selected_session_id.clone() else {
            return;
        };
        if !self.request(protocol::method::TURN_QUEUE_CLEAR, json!({ keys::SESSION_ID: session_id })) {
            self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
        }
        cx.notify();
    }

    /// Clear row by row for a service from before `turn/queue/clear`. The newest
    /// goes first, because the oldest is the one a turn may take meanwhile.
    pub(in super::super) fn clear_queue_by_row(&mut self, cx: &mut Context<Self>) {
        let rows: Vec<_> = self
            .prompt_queue
            .queued_submissions
            .iter()
            .rev()
            .map(|entry| entry.echo_id.clone())
            .collect();
        for echo_id in rows {
            self.remove_queued_submission(&echo_id, cx);
        }
    }

    pub(in super::super) fn toggle_queue_collapsed(&mut self, cx: &mut Context<Self>) {
        self.prompt_queue.collapsed = !self.prompt_queue.collapsed;
        cx.notify();
    }
}
