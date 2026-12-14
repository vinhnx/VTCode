use super::archive::workspace_archive_label;
use crate::agent::runloop::ResumeSession;
use crate::agent::runloop::git::{DirtyWorktreeStatus, git_dirty_worktree_entries, workspace_relative_display};
use crate::agent::runloop::unified::overlay_prompt::{OverlayWaitOutcome, show_question_and_wait};
use crate::agent::runloop::unified::turn::context::TurnLoopResult;
use crate::agent::runloop::unified::turn::context::last_user_message_index;
use anyhow::Result;
use std::borrow::Cow;
use std::sync::Arc;
use tokio::sync::Notify;
use vtcode_config::loader::VTCodeConfig;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::agent::snapshots::{BeginPromptFailure, SnapshotSkippedPaths, classify_begin_prompt_error};
use vtcode_core::core::agent::steering::{FollowUpProvenance, QueuedFollowUpIntent};
use vtcode_core::llm::provider::{AssistantPhase, MessageRole};
use vtcode_core::tools::registry::ToolRegistry;
use vtcode_core::tools::types::VTCodeExecSession;
use vtcode_core::utils::session_archive;
use vtcode_core::utils::session_archive::{SessionMessage, SessionProgressArgs};
use vtcode_ui::tui::app::{
    InlineHandle, InlineListItem, InlineListSelection, InlineSession, ListOverlayRequest, TransientRequest,
    TransientSubmission,
};

const STARTUP_PLANNING_WORKFLOW_ENTER_ACTION: &str = "planning_active:start_enter";
const STARTUP_PLANNING_WORKFLOW_STAY_ACTION: &str = "planning_active:start_stay";

/// Boundary captured before a turn starts so a provider refusal can roll the
/// refused turn out of model-visible history.
///
/// A refused request is terminal: resending it, or keeping it where the next
/// request replays it, is refused again. Rolling back truncates history to its
/// state before the refused user message, so the surviving prefix is exactly
/// what the provider accepted and stays append-only. The refusal notice is
/// shown in the transcript and the harness event stream only.
#[derive(Debug, Clone)]
pub(super) struct RefusedTurnRollback {
    /// First index removed by the rollback: the turn's prompt message, or the
    /// pre-turn history length when the turn has no prompt message.
    index: usize,
    /// The prompt message at `index`, used to locate the boundary again if an
    /// in-turn rewrite (for example compaction) shifted it.
    prompt: Option<vtcode_core::llm::provider::Message>,
}

impl RefusedTurnRollback {
    /// Capture the boundary before any per-turn notes are appended.
    ///
    /// `prompt_message_index` is the index the interaction loop (or the
    /// approved-plan handoff) pushed the prompt at. Queued follow-ups report
    /// no index but append the prompt as the last user message.
    pub(super) fn capture(
        history: &[vtcode_core::llm::provider::Message],
        prompt_message_index: Option<usize>,
        prompt_text: &str,
    ) -> Self {
        let index = prompt_message_index.filter(|index| *index < history.len()).or_else(|| {
            history
                .last()
                .filter(|message| {
                    message.role == MessageRole::User && message.content.as_text().trim() == prompt_text.trim()
                })
                .map(|_| history.len() - 1)
        });
        match index {
            Some(index) => Self { index, prompt: history.get(index).cloned() },
            None => Self { index: history.len(), prompt: None },
        }
    }

    /// Truncate `history` to its state before the refused turn. Returns
    /// whether the boundary was found; when it was not, history is left
    /// untouched rather than truncated at a guessed position.
    pub(super) fn apply(&self, history: &mut Vec<vtcode_core::llm::provider::Message>) -> bool {
        let boundary = match &self.prompt {
            Some(prompt) if history.get(self.index) == Some(prompt) => Some(self.index),
            Some(prompt) => history.iter().rposition(|message| message == prompt),
            None => (self.index <= history.len()).then_some(self.index),
        };
        match boundary {
            Some(boundary) => {
                history.truncate(boundary);
                true
            }
            None => {
                tracing::warn!(
                    index = self.index,
                    history_len = history.len(),
                    "Refused turn boundary not found; history left unchanged"
                );
                false
            }
        }
    }
}

#[cfg(test)]
#[derive(Clone)]
pub(super) struct TurnHistoryCheckpoint {
    baseline_len: usize,
    #[cfg(debug_assertions)]
    prefix_fingerprint: u64,
}

#[cfg(test)]
impl TurnHistoryCheckpoint {
    pub(super) fn capture(history: &[vtcode_core::llm::provider::Message]) -> Self {
        Self {
            baseline_len: history.len(),
            #[cfg(debug_assertions)]
            prefix_fingerprint: Self::prefix_fingerprint(history),
        }
    }

    pub(super) fn rollback(&self, history: &mut Vec<vtcode_core::llm::provider::Message>) {
        #[cfg(debug_assertions)]
        self.assert_append_only(history);
        history.truncate(self.baseline_len);
    }

    #[cfg(debug_assertions)]
    fn assert_append_only(&self, history: &[vtcode_core::llm::provider::Message]) {
        debug_assert!(
            history.len() >= self.baseline_len,
            "turn history rollback requires append-only growth after checkpoint"
        );
        debug_assert_eq!(
            Self::prefix_fingerprint(&history[..self.baseline_len]),
            self.prefix_fingerprint,
            "turn history rollback requires the pre-checkpoint prefix to remain unchanged"
        );
    }

    #[cfg(debug_assertions)]
    fn prefix_fingerprint(history: &[vtcode_core::llm::provider::Message]) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        serde_json::to_string(history).unwrap_or_default().hash(&mut hasher);
        hasher.finish()
    }
}

pub(super) fn remove_transient_system_notes(history: &mut Vec<vtcode_core::llm::provider::Message>, notes: &[String]) {
    for note in notes.iter().rev() {
        if let Some(index) = history
            .iter()
            .rposition(|message| message.role == MessageRole::System && message.content.as_text() == note.as_str())
        {
            let _ = history.remove(index);
        }
    }
}

/// Bound on the inline error detail carried by checkpoint notices.
const MAX_CHECKPOINT_ERROR_DETAIL_CHARS: usize = 120;

/// One-line, bounded rendering of a checkpoint error chain for user notices.
fn truncate_error_detail(err: &anyhow::Error) -> String {
    format!("{err:#}")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_CHECKPOINT_ERROR_DETAIL_CHARS)
        .collect()
}

/// User-facing notice when a prompt checkpoint cannot be taken.
///
/// Pure policy: maps the classified failure to a short `Info` notice.
/// The busy branch fires only when this same session already has a running turn
/// (other sessions proceed concurrently), so it points at the duplicate
/// holder instead of a separate worktree. The fallback names the underlying
/// cause (bounded) so a generic outage stays diagnosable.
pub(super) fn checkpoint_unavailable_notice(err: &anyhow::Error) -> Cow<'static, str> {
    match classify_begin_prompt_error(err) {
        BeginPromptFailure::SessionBusy => Cow::Borrowed(
            "Prompt kept — session busy (safety lock prevents checkpoint corruption). If another terminal holds this session, continue there; otherwise wait then retry.",
        ),
        BeginPromptFailure::InterruptedRewind => {
            Cow::Borrowed("Prompt kept — rewind interrupted. Run /rewind again to auto-recover, then retry.")
        }
        BeginPromptFailure::Other => Cow::Owned(format!(
            "Prompt kept — checkpoint unavailable ({}). Wait a moment and retry.",
            truncate_error_detail(err)
        )),
    }
}

/// Warning when a turn proceeds without its start-of-turn checkpoint: this
/// turn cannot be rewound. Names the cause (bounded) instead of blocking.
pub(super) fn degraded_checkpoint_warning(err: &anyhow::Error) -> String {
    format!("Checkpoint unavailable ({}); proceeding without rewind for this turn.", truncate_error_detail(err))
}

/// Restore a kept prompt to the input after removing its history message.
///
/// The prompt was already appended by the interaction loop (or the approved-plan
/// handoff); truncating it here keeps a retry from duplicating the message.
pub(super) fn restore_kept_prompt(
    working_history: &mut Vec<vtcode_core::llm::provider::Message>,
    handle: &InlineHandle,
    prompt_message_index: Option<usize>,
    prompt_text: &str,
) {
    if let Some(index) = prompt_message_index {
        if index < working_history.len() {
            working_history.truncate(index);
        }
        handle.set_input(prompt_text.to_owned());
        handle.force_redraw();
    } else if working_history.last().is_some_and(|message| {
        message.role == MessageRole::User && message.content.as_text().trim() == prompt_text.trim()
    }) {
        working_history.pop();
        handle.set_input(prompt_text.to_owned());
        handle.force_redraw();
    }
}

/// Warning when a turn proceeds with a degraded checkpoint: the capture left
/// paths out, so this turn's rewind may be incomplete. Names the exclusions
/// and the one-step remedy instead of blocking the turn.
pub(super) fn skipped_paths_turn_warning(skipped: &SnapshotSkippedPaths) -> String {
    format!(
        "Checkpoint skipped {} — this turn's /rewind may be incomplete. List unrelated paths in .filesnapignore.",
        skipped.summary()
    )
}

pub(super) fn build_tracked_file_freshness_note(
    workspace: &std::path::Path,
    stale_paths: &[std::path::PathBuf],
) -> Option<String> {
    if stale_paths.is_empty() {
        return None;
    }

    let display_paths = stale_paths
        .iter()
        .map(|path| format!("- {}", workspace_relative_display(workspace, path)))
        .collect::<Vec<_>>()
        .join("\n");

    Some(format!(
        "Freshness note: the following files changed on disk after VT Code last read them:\n{display_paths}\nRe-read these files before relying on earlier content because disk content is newer than the agent's prior read snapshot."
    ))
}

/// Upper bound on paths listed in [`build_withdrawn_turn_changes_note`].
const MAX_WITHDRAWN_TURN_PATHS: usize = 20;

/// Model-visible note for file changes made by a refused turn.
///
/// Rolling back a refused turn removes its tool calls and results from
/// history, but the edits those calls made stay on disk. Without this note the
/// next turn reasons from file contents that no longer match. The note names
/// only paths, never content from the refused turn.
pub(super) fn build_withdrawn_turn_changes_note(
    workspace: &std::path::Path,
    modified_paths: &std::collections::BTreeSet<std::path::PathBuf>,
) -> Option<String> {
    if modified_paths.is_empty() {
        return None;
    }

    let mut display_paths = modified_paths
        .iter()
        .take(MAX_WITHDRAWN_TURN_PATHS)
        .map(|path| format!("- {}", workspace_relative_display(workspace, path)))
        .collect::<Vec<_>>();
    let omitted = modified_paths.len().saturating_sub(MAX_WITHDRAWN_TURN_PATHS);
    if omitted > 0 {
        display_paths.push(format!("- and {omitted} more"));
    }

    Some(format!(
        "The previous request was declined and removed from this conversation, but before that it modified these files:\n{}\nTheir contents may differ from what earlier messages show; read them again before relying on or editing them.",
        display_paths.join("\n")
    ))
}

pub(super) fn format_workspace_relative_paths<I>(workspace: &std::path::Path, paths: I) -> String
where
    I: IntoIterator,
    I::Item: AsRef<std::path::Path>,
{
    let display_paths = paths
        .into_iter()
        .map(|path| workspace_relative_display(workspace, path.as_ref()))
        .collect::<Vec<_>>();
    if display_paths.is_empty() {
        return "none recorded".to_string();
    }

    display_paths.join(", ")
}

pub(super) fn build_unrelated_dirty_worktree_note(
    workspace: &std::path::Path,
    agent_touched_paths: &std::collections::BTreeSet<std::path::PathBuf>,
) -> Result<Option<String>> {
    let Some(entries) = git_dirty_worktree_entries(workspace)? else {
        return Ok(None);
    };

    let display_paths = entries
        .into_iter()
        .filter(|entry| entry.status == DirtyWorktreeStatus::Modified && !agent_touched_paths.contains(&entry.path))
        .map(|entry| format!("- {}", workspace_relative_display(workspace, &entry.path)))
        .collect::<Vec<_>>();

    if display_paths.is_empty() {
        return Ok(None);
    }

    Ok(Some(format!(
        "Workspace note: the following files already have unrelated user modifications before this turn:\n{}\nTreat these files as user-owned changes. Do not edit, format, revert, or overwrite them unless the user explicitly asks to work on those files.",
        display_paths.join("\n")
    )))
}

/// Assemble transient system notes without mutating model history.
/// The caller publishes them only after its cancellable preparation wait succeeds.
///
/// `unrelated_dirty_note` is pre-fetched by the caller via `spawn_blocking`
/// (see `orchestration.rs`) because `build_unrelated_dirty_worktree_note`
/// spawns blocking `git` subprocesses — see the `# Blocking` docs in `git.rs`.
///
/// Also drains the peer-message inbox: the returned delivery carries the
/// per-message receipts the caller emits as harness events.
pub(super) async fn prepare_transient_turn_notes(
    workspace: &std::path::Path,
    tool_registry: &ToolRegistry,
    unrelated_dirty_note: Option<String>,
) -> (Vec<String>, PeerMessageDelivery) {
    let mut transient_system_notes = Vec::with_capacity(5);

    if let Some(note) = {
        let stale_paths = tool_registry.edited_file_monitor_ref().stale_tracked_paths();
        build_tracked_file_freshness_note(workspace, &stale_paths)
    } {
        transient_system_notes.push(note);
    }

    if let Some(note) = unrelated_dirty_note {
        transient_system_notes.push(note);
    }

    // Cross-turn exec-session resume: when the previous turn ended with a
    // long command still running, hand the model the settled identity and a
    // pre-filled wait call so it needs zero reconstruction. This also covers
    // session restore — both paths flow through the same turn loop.
    if let Some(note) = build_exec_session_resume_note(tool_registry).await {
        transient_system_notes.push(note);
    }

    // Peer-session messaging: drain the inbox so questions and answers from
    // other CLI sessions in this workspace land in this turn. The delivery
    // receipts flow back to the caller for harness-event emission.
    let session_id = tool_registry.harness_context_snapshot().session_id;
    let delivery = drain_peer_messages(workspace, &session_id);
    if let Some(note) = delivery.note.clone() {
        transient_system_notes.push(note);
    }

    (transient_system_notes, delivery)
}

/// Cap on exec sessions surfaced in one cross-turn resume hint.
const EXEC_SESSION_RESUME_HINT_CAP: usize = 4;

/// Per-session command display cap in the resume hint. Keeps the injected
/// message bounded even for a command with a long inlined script body.
const EXEC_SESSION_RESUME_COMMAND_MAX_BYTES: usize = 160;

/// Build the bounded cross-turn exec-session resume note, or `None` when no
/// exec session is still running.
///
/// The note carries the session id, command display, and a pre-filled
/// `next_wait_args` shape so the model can settle the session without
/// reconstructing anything. Bounded to a few hundred bytes.
pub(super) async fn build_exec_session_resume_note(tool_registry: &ToolRegistry) -> Option<String> {
    // Background sessions are intentionally retained across turns; surfacing
    // them as mandatory resume work would make the next model turn wait on
    // the very sessions the caller asked to keep running asynchronously.
    let sessions = tool_registry
        .in_progress_foreground_exec_sessions(EXEC_SESSION_RESUME_HINT_CAP)
        .await;
    format_exec_session_resume_note(&sessions)
}

/// Pure formatting half of [`build_exec_session_resume_note`], split out so
/// the size bounds in the harness invariants are directly testable.
fn format_exec_session_resume_note(sessions: &[VTCodeExecSession]) -> Option<String> {
    if sessions.is_empty() {
        return None;
    }

    let lines = sessions
        .iter()
        .map(|session| {
            let raw_command = if session.args.is_empty() {
                session.command.clone()
            } else {
                format!("{} {}", session.command, session.args.join(" "))
            };
            let command_display = vtcode_commons::formatting::truncate_byte_budget(
                &raw_command,
                EXEC_SESSION_RESUME_COMMAND_MAX_BYTES,
                "…",
            );
            let elapsed = session
                .started_at
                .map(|started| {
                    let secs = u64::try_from(chrono::Utc::now().signed_duration_since(started).num_seconds())
                        .unwrap_or_default();
                    format!(
                        ", running {}",
                        vtcode_commons::message_timestamp::format_turn_elapsed(std::time::Duration::from_secs(secs))
                    )
                })
                .unwrap_or_default();
            format!("- {} (`{}`{})", session.id.as_str(), command_display, elapsed)
        })
        .collect::<Vec<_>>()
        .join("\n");

    let first_session_id = sessions[0].id.as_str().to_string();
    let count = sessions.len();
    Some(format!(
        "Exec session resume: {count} foreground command session(s) are still running:\n\
         {lines}\n\
         (showing newest {count}, capped at 4)\n\
         Settle them before starting new work: call `write_stdin` with \
         {{\"session_id\": \"{first_session_id}\", \"action\": \"wait\", \
         \"wait_timeout_seconds\": 600}} verbatim (copy the session_id exactly; never guess the id) — \
         `wait` blocks until exit or deadline while `poll` returns immediately; explicit wait time is excluded from the per-turn \
         wall-clock budget. A deadline-expired wait returns an in-progress session that can be \
         waited on again with the same session_id. With several sessions, repeat this wait per id newest-first; \
         use `inspect` only for a bounded snapshot, not to wait."
    ))
}

mod execution_summary;
mod peer_messages;
mod resume_bootstrap;

pub(super) use execution_summary::*;
pub(super) use peer_messages::*;
pub(super) use resume_bootstrap::*;

#[cfg(test)]
mod tests;
