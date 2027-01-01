//! Foreground exec-session controls: background + force-cancel requests.
use super::*;

impl DesktopView {
    pub(super) fn background_foreground_session(&mut self, cx: &mut Context<Self>) {
        // A second press would find the command gone and say so.
        if self.activity.background_pending {
            return;
        }
        self.activity.background_pending = self.request_exec_command(protocol::method::EXEC_BACKGROUND, cx);
    }

    pub(super) fn force_cancel_foreground_sessions(&mut self, cx: &mut Context<Self>) {
        let _queued = self.request_exec_command(protocol::method::EXEC_FORCE_CANCEL, cx);
    }

    fn request_exec_command(&mut self, method: &'static str, cx: &mut Context<Self>) -> bool {
        let Some(session_id) = self.selected_session_id.clone() else {
            return false;
        };
        let queued = self.request(method, json!({ keys::SESSION_ID: session_id }));
        if !queued {
            self.error = Some(rust_i18n::t!(i18n::QUEUE_FULL).to_string());
        }
        cx.notify();
        queued
    }

    pub(super) fn apply_force_cancel_response(&mut self) {
        self.clear_error();
        self.status = rust_i18n::t!("app.service.force_cancel_accepted").to_string();
    }
}
