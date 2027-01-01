//! Backend `Response` routing: per-method RPC result application.

mod config;
mod sessions;
mod turns;

use super::*;

impl DesktopView {
    pub(super) fn handle_response(
        &mut self,
        method: String,
        result: Option<Value>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let gate_freed =
            self.session_load.session_request == Some(method.as_str()) && method != protocol::method::SESSION_LOAD;
        if gate_freed {
            self.session_load.session_request = None;
        }
        if let Some(error) = error {
            self.handle_response_error(&method, error, gate_freed, cx);
            return;
        }
        let result = result.unwrap_or(Value::Null);
        let _handled = self.handle_config_response(method.as_str(), &result, cx)
            || self.handle_session_response(method.as_str(), &result, cx)
            || self.handle_turn_response(method.as_str(), &result, cx);
        if gate_freed {
            // The freed gate may unblock a waiting workspace
            // handoff; a no-op unless one is armed and the list
            // landed. Runs after handling so status and error
            // settle before the retried load overwrites them.
            self.continue_pending_workspace_navigation(cx);
            self.advance_opening(cx);
        }
    }
}
