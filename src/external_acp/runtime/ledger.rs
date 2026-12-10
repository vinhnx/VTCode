//! The VT Code side of an external agent session: the archive and the
//! transcript it records. Shared by line mode and the TUI host so both
//! create, resume, fork and persist sessions the same way.

use anyhow::Result;
use vtcode_commons::sanitizer::sanitize_terminal_text;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::llm::provider::MessageRole;
use vtcode_core::utils::session_archive::{SessionArchive, SessionMessage, history_persistence_enabled};

use super::session::{AgentSession, SessionOrigin};
use crate::agent::runloop::ResumeSession;
use crate::harness_session::{
    HarnessArchiveOwner, create_harness_archive, finalize_archive, harness_archive_metadata, persist_archive_progress,
};

pub(super) struct SessionLedger {
    label: &'static str,
    archive: Option<SessionArchive>,
    messages: Vec<SessionMessage>,
    turn_number: usize,
}

impl SessionLedger {
    /// Open the archive for `session`: a new one, a fork of `resume`, or the
    /// resumed listing. Notes the user should see are pushed to `notices`.
    pub(super) async fn open(
        config: &CoreAgentConfig,
        owner: HarnessArchiveOwner<'_>,
        session: &AgentSession,
        resume: Option<&ResumeSession>,
        notices: &mut Vec<String>,
    ) -> Result<Self> {
        let label = session.client.preset().display_name;
        if let SessionOrigin::Replaced { reason } = &session.origin {
            notices.push(format!(
                "Could not restore the {label} session ({}); started a new one. Earlier turns stay in VT Code's archive, but {label} will not see them.",
                sanitize_terminal_text(reason, 300)
            ));
        }
        let history_enabled = history_persistence_enabled();
        let session_id = &session.session_id;
        // VT Code Desktop names the session before the runtime starts and
        // finds it again by that name; a new or forked archive takes it.
        let reserved_id = crate::main_helpers::runtime_archive_session_id();
        let (archive, messages) = match resume {
            None => (
                create_harness_archive(config, owner, session_id, history_enabled, None, reserved_id).await?,
                Vec::new(),
            ),
            Some(resume) if resume.is_fork() => {
                notices.push(format!("{label} starts the fork as a new session; it will not see the earlier turns."));
                let messages = if resume.summarize_fork() {
                    Vec::new()
                } else {
                    resume.history().iter().map(SessionMessage::from).collect()
                };
                let suffix = resume.custom_suffix().map(ToOwned::to_owned);
                (
                    create_harness_archive(config, owner, session_id, history_enabled, suffix, reserved_id).await?,
                    messages,
                )
            }
            Some(resume) => (
                history_enabled.then(|| {
                    SessionArchive::resume_from_listing(
                        resume.listing(),
                        harness_archive_metadata(config, owner, session_id),
                    )
                }),
                resume.history().iter().map(SessionMessage::from).collect(),
            ),
        };
        let turn_number = messages.len() / 2;
        Ok(Self { label, archive, messages, turn_number })
    }

    /// Record the user's prompt before the turn runs.
    pub(super) fn record_prompt(&mut self, prompt: &str) {
        self.messages.push(SessionMessage::new(MessageRole::User, prompt.to_string()));
    }

    /// Record the agent's reply to a finished turn and persist progress.
    pub(super) fn record_reply(&mut self, text: String) {
        self.messages.push(SessionMessage::new(MessageRole::Assistant, text));
        self.turn_number += 1;
        if let Some(warning) =
            persist_archive_progress(self.archive.as_ref(), &self.messages, self.turn_number, self.label)
        {
            tracing::warn!("{warning}");
        }
    }

    /// Write the final archive.
    pub(super) fn finish(mut self) {
        if let Some(warning) = finalize_archive(self.archive.take(), self.messages, self.label) {
            tracing::warn!("{warning}");
        }
    }
}
