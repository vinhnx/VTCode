//! Which service still owes the window an answer.
//!
//! Every open thread has a service, and the window sends its own requests to
//! the one that is shown. A service that stops answers nothing more, so what
//! waits for it must be settled, but only when no other service has the same
//! request in hand.

use super::*;

/// Requests whose answer belongs to the window or its workspace, so it applies
/// whichever thread is shown.
const WINDOW_METHODS: [&str; 17] = [
    protocol::method::SESSION_LIST,
    protocol::method::SESSION_DELETE,
    protocol::method::SESSION_RECENT_PROMPTS,
    protocol::method::STORAGE_SUMMARY,
    protocol::method::WORKTREE_LIST,
    protocol::method::WORKTREE_REMOVE,
    protocol::method::WORKSPACE_TRUST_UPDATE,
    protocol::method::CONFIG_SETTINGS_READ,
    protocol::method::CONFIG_SETTINGS_WRITE,
    protocol::method::CONFIG_OPEN_FILE,
    protocol::method::COMPOSER_RESOURCES,
    protocol::method::DIAGNOSTICS_CHECKUP,
    protocol::method::DIAGNOSTICS_APPLY,
    protocol::method::UPDATE_STATUS,
    protocol::method::UPDATE_CHECK,
    protocol::method::UPDATE_INSTALL,
    protocol::method::UPDATE_ACKNOWLEDGE,
];

fn window_method(method: &str) -> Option<&'static str> {
    WINDOW_METHODS.into_iter().find(|known| *known == method)
}

/// Whether a hidden service may answer this to the window.
pub(super) fn is_window_response(event: &BackendEvent) -> bool {
    match event {
        BackendEvent::UpdateInstallProgress(_) | BackendEvent::WorkspaceReviewResponse { .. } => true,
        BackendEvent::Response { method, .. } => window_method(method).is_some(),
        _ => false,
    }
}

struct OwedAnswer {
    lane: u64,
    method: &'static str,
}

/// The window requests in flight. An install counts until it ends, not until
/// the service says that it has begun.
#[derive(Default)]
pub(super) struct OwedAnswers {
    answers: RefCell<Vec<OwedAnswer>>,
}

impl OwedAnswers {
    pub(super) fn requested(&self, lane: u64, method: &str) {
        if let Some(method) = window_method(method) {
            self.answers.borrow_mut().push(OwedAnswer { lane, method });
        }
    }

    pub(super) fn answered(&self, lane: u64, event: &BackendEvent) {
        let method = match event {
            BackendEvent::UpdateInstallProgress(state) if !state.is_in_flight() => protocol::method::UPDATE_INSTALL,
            BackendEvent::Response { method, result: Some(result), error: None }
                if method == protocol::method::UPDATE_INSTALL && install_goes_on(result) =>
            {
                return;
            }
            BackendEvent::Response { method, .. } => method.as_str(),
            _ => return,
        };
        let mut answers = self.answers.borrow_mut();
        if let Some(index) = answers.iter().position(|owed| owed.lane == lane && owed.method == method) {
            let _answered = answers.remove(index);
        }
    }

    /// The lane whose service installs an update.
    pub(super) fn installer(&self) -> Option<u64> {
        self.answers
            .borrow()
            .iter()
            .find(|owed| owed.method == protocol::method::UPDATE_INSTALL)
            .map(|owed| owed.lane)
    }

    fn forget(&self, lane: u64) {
        self.answers.borrow_mut().retain(|owed| owed.lane != lane);
    }

    fn owes_any(&self, methods: &[&str]) -> bool {
        self.answers.borrow().iter().any(|owed| methods.contains(&owed.method))
    }
}

fn install_goes_on(result: &Value) -> bool {
    serde_json::from_value::<protocol::UpdateInstallState>(result.clone()).is_ok_and(|state| state.is_in_flight())
}

impl DesktopView {
    /// The service of `lane` is gone. End every wait that no other service can
    /// end, so no control stays blocked, and say so where the wait was shown.
    pub(in super::super) fn settle_lost_answers(&mut self, lane: u64, cx: &mut Context<Self>) {
        use protocol::method;
        self.lanes.owed.forget(lane);
        let lost = |view: &Self, methods: &[&str]| !view.lanes.owed.owes_any(methods);
        let reason = rust_i18n::t!("app.service.review_disconnected").to_string();
        if lost(self, &[method::COMPOSER_RESOURCES]) {
            self.composer_panel.resources_loading = false;
        }
        if lost(self, &[method::SESSION_RECENT_PROMPTS]) {
            self.palette_panel.recent_prompts_loading = false;
        }
        if self.storage.loading && lost(self, &[method::STORAGE_SUMMARY]) {
            self.fail_storage_summary(reason.clone(), cx);
        }
        if self.storage.worktrees_loading && lost(self, &[method::WORKTREE_LIST]) {
            self.fail_storage_worktrees(reason.clone(), cx);
        }
        if self.trust_panel.workspace_trust_pending && lost(self, &[method::WORKSPACE_TRUST_UPDATE]) {
            let earlier = self.error.take();
            self.fail_workspace_trust(reason, cx);
            if let (Some(earlier), Some(error)) = (earlier, self.error.as_mut()) {
                error.insert_str(0, &format!("{earlier}\n\n"));
            }
        }
        if self.diagnostics_panel.diagnostics_pending
            && lost(self, &[method::DIAGNOSTICS_CHECKUP, method::DIAGNOSTICS_APPLY])
        {
            self.interrupt_diagnostics();
        }
        if lost(self, &[method::CONFIG_SETTINGS_WRITE]) {
            self.interrupt_cli_config_write();
        }
        if lost(self, &[method::UPDATE_STATUS, method::UPDATE_CHECK]) {
            self.app_update.update_request_pending = false;
            self.app_update.update_backfill_in_flight = false;
        }
        if lost(self, &[method::UPDATE_INSTALL]) {
            self.interrupt_update_install();
        }
    }
}
