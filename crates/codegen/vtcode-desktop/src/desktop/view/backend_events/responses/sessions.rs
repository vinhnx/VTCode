//! Session and worktree response families.

use super::*;

impl DesktopView {
    pub(super) fn handle_session_response(&mut self, method: &str, result: &Value, cx: &mut Context<Self>) -> bool {
        match method {
            protocol::method::SESSION_RECENT_PROMPTS => self.apply_recent_prompts(result.clone()),
            protocol::method::SESSION_DELETE => self.apply_session_delete(result.clone(), cx),
            protocol::method::WORKTREE_LIST => self.apply_worktree_list(result.clone()),
            protocol::method::WORKTREE_REMOVE => self.apply_worktree_remove(result.clone(), cx),
            protocol::method::SESSION_LIST => self.apply_session_list(result.clone(), cx),
            protocol::method::SESSION_CREATE => {
                let first_submission = self.submissions.first_submission.take();
                if let Some(session) = serde_json::from_value::<SessionSummary>(result.clone())
                    .ok()
                    .filter(|session| !session.session_id.is_empty())
                {
                    self.selected_session_id = Some(session.session_id.clone());
                    self.ensure_tab(session.session_id.clone());
                    self.session_list.sessions.insert(0, session);
                    // The first draft rides out the reset in a local:
                    // restore its thumbnails, then prune once it lands
                    // in the pending or retained slot.
                    let thumbnails = std::mem::take(&mut self.attachment_panel.attachment_thumbnails);
                    self.reset_session_state();
                    self.attachment_panel.attachment_thumbnails = thumbnails;
                    self.record_current_navigation();
                    self.status = rust_i18n::t!("app.service.session_ready").to_string();
                    if let Some(draft) = first_submission {
                        match self.enqueue_submission(draft, cx) {
                            Ok(()) => self.submissions.pending_first_submission = true,
                            Err(draft) => {
                                self.submissions.retained_submission = Some(draft);
                                self.status = rust_i18n::t!(i18n::COMPOSER_MESSAGE_NOT_SUBMITTED).to_string();
                            }
                        }
                    }
                    self.prune_attachment_thumbnails();
                    self.open_side_pane_for_empty_session(cx);
                } else {
                    self.status = rust_i18n::t!("app.service.creation_failed").to_string();
                    self.submissions.retained_submission = first_submission;
                    self.error = Some(rust_i18n::t!("app.service.invalid_session").to_string());
                }
            }
            protocol::method::SESSION_CLOSE => {
                self.refresh_configuration_after_session_change();
                if let Some(closing) = self.selected_session_id.take() {
                    self.remove_tab(&closing);
                }
                self.reset_session_state();
                self.record_current_navigation();
                self.status = rust_i18n::t!("app.session.closed_new").to_string();
                self.open_side_pane_for_empty_session(cx);
            }
            protocol::method::SESSION_LOAD => {
                self.refresh_configuration_after_session_change();
                self.begin_session_load(result.clone(), cx);
            }
            protocol::method::SESSION_HISTORY => self.begin_session_history_page(result.clone(), cx),
            _ => return false,
        }
        true
    }
}
