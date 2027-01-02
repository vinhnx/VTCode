//! Subagent (local agent) projection shared with the CLI local-agents UI.
//!
//! The service forwards the same entries the CLI sidebar renders, so desktop
//! and terminal show one view of delegated children, background subagents,
//! and exec sessions. Everything here is bounded on the wire.

use serde::{Deserialize, Serialize};

/// Most entries one [`SubagentsChanged`] notification carries.
pub const MAX_SUBAGENT_ENTRIES: usize = 64;
/// Byte cap for one entry's transcript preview tail.
pub const MAX_SUBAGENT_PREVIEW_BYTES: usize = 4096;
/// Byte cap for one entry's summary.
pub const MAX_SUBAGENT_SUMMARY_BYTES: usize = 1024;
/// Byte cap for identity and label fields.
pub const MAX_SUBAGENT_LABEL_BYTES: usize = 256;
/// Byte cap for one message to a delegated agent.
pub const MAX_SUBAGENT_MESSAGE_BYTES: usize = 32 * 1024;
/// Byte cap for an agent color token (`#rrggbb` or a short color name).
pub const MAX_SUBAGENT_COLOR_BYTES: usize = 32;

/// What kind of local work an entry represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentKind {
    /// A delegated child agent running in-process.
    Delegated,
    /// A managed background subagent process.
    Background,
    /// A long-running exec session.
    ExecSession,
}

/// Run state of an entry, decoded once by the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentRunState {
    /// Waiting for an execution slot.
    Queued,
    /// Process launch in progress.
    Starting,
    /// Actively working.
    Running,
    /// Paused until a follow-up arrives.
    Waiting,
    /// Finished successfully.
    Completed,
    /// Finished with an error.
    Failed,
    /// Cancelled by the parent.
    Closed,
    /// Background process stopped.
    Stopped,
    /// Background process failed.
    Error,
    /// Exec session exited; see `exit_code`.
    Exited,
    /// State could not be decoded.
    Unknown,
}

impl SubagentRunState {
    /// Whether the entry still represents live work.
    #[must_use]
    pub const fn is_live(self) -> bool {
        matches!(self, Self::Queued | Self::Starting | Self::Running | Self::Waiting)
    }
}

/// One row of the shared local-agents view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentSummary {
    /// Controller id (`agent-...`, `background-...`, or exec session id).
    pub id: String,
    /// Child session id, when the entry has a readable transcript.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Human-readable label shown in the list.
    pub display_label: String,
    /// Agent definition name.
    pub agent_name: String,
    /// The agent's color token from its definition (`cyan`, `#73a18e`, or a
    /// primary-mode name), as the CLI renders it; surfaces map it to theme
    /// colors and ignore tokens they cannot resolve. Protocol 1.51.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Kind of local work.
    pub kind: SubagentKind,
    /// Current run state.
    pub state: SubagentRunState,
    /// Exit code for [`SubagentRunState::Exited`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Bounded status summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Bounded tail of the entry's latest transcript output.
    pub preview: String,
    /// Unix milliseconds of the last update.
    pub updated_at_ms: i64,
    /// Unix milliseconds when the work started, when the service knows it.
    /// Protocol 1.55.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<i64>,
}

impl SubagentSummary {
    /// Clamp every free-text field to its wire bound on a UTF-8 boundary.
    #[must_use]
    pub(crate) fn bounded(mut self) -> Self {
        truncate_utf8(&mut self.id, MAX_SUBAGENT_LABEL_BYTES);
        if let Some(session_id) = self.session_id.as_mut() {
            truncate_utf8(session_id, MAX_SUBAGENT_LABEL_BYTES);
        }
        truncate_utf8(&mut self.display_label, MAX_SUBAGENT_LABEL_BYTES);
        truncate_utf8(&mut self.agent_name, MAX_SUBAGENT_LABEL_BYTES);
        // A color token is a short name or `#rrggbb`; anything longer is not
        // a token worth forwarding, so it is dropped rather than cut.
        if self.color.as_ref().is_some_and(|color| color.len() > MAX_SUBAGENT_COLOR_BYTES) {
            self.color = None;
        }
        if let Some(summary) = self.summary.as_mut() {
            truncate_utf8(summary, MAX_SUBAGENT_SUMMARY_BYTES);
        }
        keep_utf8_tail(&mut self.preview, MAX_SUBAGENT_PREVIEW_BYTES);
        self
    }
}

/// `session/subagents` notification: the full current list for a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentsChanged {
    /// Session owning the entries.
    pub session_id: String,
    /// Entries, most recently updated first, at most [`MAX_SUBAGENT_ENTRIES`].
    pub entries: Vec<SubagentSummary>,
    /// Whether entries beyond the cap were omitted.
    #[serde(default)]
    pub truncated: bool,
}

impl SubagentsChanged {
    /// Build a bounded notification from entries ordered newest first.
    #[must_use]
    pub fn bounded(session_id: String, entries: impl IntoIterator<Item = SubagentSummary>) -> Self {
        let mut entries = entries.into_iter();
        let bounded = entries
            .by_ref()
            .take(MAX_SUBAGENT_ENTRIES)
            .map(SubagentSummary::bounded)
            .collect();
        Self {
            session_id,
            entries: bounded,
            truncated: entries.next().is_some(),
        }
    }
}

/// `session/subagent/history` request: a read-only page of a child
/// subagent's transcript. The child must belong to the selected session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubagentHistoryParams {
    /// Selected (parent) session.
    pub session_id: String,
    /// Child session whose transcript to read.
    pub child_session_id: String,
    /// Request identity echoed by the service to reject stale pages.
    pub request_id: String,
    /// Exclusive end index; omit for the newest page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_index: Option<usize>,
    /// Number of messages requested, capped by
    /// [`crate::MAX_SESSION_HISTORY_PAGE_MESSAGES`].
    pub limit: usize,
}

/// `session/task/stop` request: end one entry of the selected session's list,
/// or one command that a tool call started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskStopParams {
    /// Selected session.
    pub session_id: String,
    /// [`SubagentSummary::id`] of the entry. For a command, the id of the tool
    /// call's transcript item is accepted too, in the foreground included.
    pub task_id: String,
    /// [`SubagentSummary::kind`] of the entry, which decides how it ends.
    pub kind: SubagentKind,
}

/// `session/subagent/message` request: a follow-up for one delegated agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubagentMessageParams {
    /// Selected (parent) session.
    pub session_id: String,
    /// [`SubagentSummary::id`] of the agent.
    pub agent_id: String,
    /// Message text, at most [`MAX_SUBAGENT_MESSAGE_BYTES`].
    pub message: String,
}

/// Answer to [`TaskStopParams`] and [`SubagentMessageParams`], sent once the
/// task ended or took the message. Failure is an error instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskActionResult {
    /// Session the task belongs to.
    pub session_id: String,
    /// The task that was acted on.
    pub task_id: String,
}

/// What became of a request to move the running command to the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExecBackgroundOutcome {
    /// The command continues in the background.
    Requested,
    /// The background already holds as many commands as it may.
    AtCapacity,
    /// No command was running in the foreground.
    NoForeground,
}

/// `session/exec/background` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecBackgroundResult {
    /// Session that was asked.
    pub session_id: String,
    /// What happened.
    pub outcome: ExecBackgroundOutcome,
}

/// Truncate `text` to at most `max_bytes`, keeping its head.
fn truncate_utf8(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

/// Keep at most the last `max_bytes` of `text`.
fn keep_utf8_tail(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut start = text.len() - max_bytes;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text.replace_range(..start, "");
}
