use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use vtcode_config::{DiscoveredSubagents, SubagentSpec};

use crate::config::VTCodeConfig;
use crate::core::agent::task::TaskOutcome;
use crate::core::threads::{ThreadRuntimeHandle, ThreadSnapshot};
use crate::exec::events::ThreadEvent;
use crate::llm::provider::Message;
use crate::utils::session_archive::SessionArchiveMetadata;

// ─── Public Status Types ────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubagentStatus {
    Queued,
    Running,
    Waiting,
    Completed,
    Failed,
    Closed,
}

impl SubagentStatus {
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Closed)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Closed => "closed",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundSubprocessStatus {
    Starting,
    Running,
    Stopped,
    Error,
}

impl BackgroundSubprocessStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::Error => "error",
        }
    }

    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Starting | Self::Running)
    }
}

/// Authoritative terminal notification for a managed background subprocess.
///
/// The controller publishes this only after the corresponding
/// [`BackgroundRecord`] has been updated and persisted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackgroundCompletionEvent {
    pub task_id: String,
    pub status: BackgroundSubprocessStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub session_id: String,
    pub exec_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub termination_requested: bool,
    /// `true` when this completion came from a foreground exec session that
    /// yielded still running and later exited under detached observation.
    #[serde(default)]
    pub foreground_detached: bool,
    /// Display label when a delegated agent finished. `task_id` is then the
    /// agent id, and there is no exec session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_agent: Option<String>,
    /// Bounded, redacted tail of command output captured at exit, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_preview: Option<String>,
    /// Complete spool file path for the exited pipe session, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spool_path: Option<String>,
}

// ─── Public DTOs ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentStatusEntry {
    pub id: String,
    pub session_id: String,
    pub parent_thread_id: String,
    pub agent_name: String,
    pub display_label: String,
    pub description: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub status: SubagentStatus,
    pub background: bool,
    pub depth: usize,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackgroundSubprocessEntry {
    pub id: String,
    pub session_id: String,
    pub exec_session_id: String,
    pub agent_name: String,
    pub display_label: String,
    pub description: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub status: BackgroundSubprocessStatus,
    pub desired_enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_path: Option<PathBuf>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub termination_requested: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackgroundSubprocessSnapshot {
    pub entry: BackgroundSubprocessEntry,
    #[serde(default)]
    pub preview: String,
}

#[derive(Debug, Clone)]
pub struct SubagentThreadSnapshot {
    pub id: String,
    pub session_id: String,
    pub parent_thread_id: String,
    pub agent_name: String,
    pub display_label: String,
    pub status: SubagentStatus,
    pub background: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub archive_path: Option<PathBuf>,
    pub transcript_path: Option<PathBuf>,
    pub effective_config: VTCodeConfig,
    pub snapshot: ThreadSnapshot,
    pub recent_events: Vec<ThreadEvent>,
    /// The latest message from the parent: what the agent works on.
    pub task: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentInputItem {
    /// Optional label from the model-visible `type` field of a structured item.
    /// `item_type` is accepted for payloads persisted before the rename.
    #[serde(
        default,
        rename = "type",
        alias = "item_type",
        skip_serializing_if = "Option::is_none"
    )]
    pub item_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpawnAgentRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default)]
    pub items: Vec<SubagentInputItem>,
    #[serde(default)]
    pub fork_context: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SpawnBackgroundSubprocessRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default)]
    pub items: Vec<SubagentInputItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<usize>,
}

// ─── Internal Records ───────────────────────────────────────────────────────

pub struct ChildRecord {
    pub(crate) id: String,
    pub(crate) session_id: String,
    pub(crate) parent_thread_id: String,
    pub(crate) spec: SubagentSpec,
    pub(crate) display_label: String,
    pub(crate) status: SubagentStatus,
    pub(crate) background: bool,
    pub(crate) depth: usize,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) updated_at: DateTime<Utc>,
    pub(crate) completed_at: Option<DateTime<Utc>>,
    pub(crate) summary: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) archive_metadata: Option<SessionArchiveMetadata>,
    pub(crate) archive_path: Option<PathBuf>,
    pub(crate) transcript_path: Option<PathBuf>,
    pub(crate) effective_config: Option<VTCodeConfig>,
    pub(crate) stored_messages: Vec<Message>,
    pub(crate) last_prompt: Option<String>,
    pub(crate) queued_prompts: VecDeque<String>,
    pub(crate) max_turns: Option<usize>,
    pub(crate) model_override: Option<String>,
    pub(crate) reasoning_override: Option<String>,
    pub(crate) thread_handle: Option<ThreadRuntimeHandle>,
    pub(crate) handle: Option<JoinHandle<()>>,
    pub(crate) closing: bool,
    /// The status that the last close replaced, read once its task had ended.
    pub(crate) closed_from: Option<SubagentStatus>,
    pub(crate) notify: Arc<Notify>,
    /// Optional worktree path for isolated subagents. When set, the child
    /// agent runs in this worktree instead of the parent workspace root.
    pub(crate) worktree_path: Option<PathBuf>,
    /// Child-scoped subagent controller used to enable nested delegation.
    /// Created once on the first nested-capable run and reused across resumes
    /// so grandchildren spawned by this child remain reachable for the child's
    /// lifetime.
    pub(crate) child_controller: Option<Arc<super::SubagentController>>,
    /// Live steering channel and unconfirmed input for the current run.
    pub(crate) live: super::messaging::LiveInbox,
}

pub(crate) struct ChildRunRequest {
    pub(crate) prompt: String,
    /// Receiver half of the run's live steering channel.
    pub(crate) steering: tokio::sync::mpsc::UnboundedReceiver<crate::core::agent::steering::SteeringMessage>,
    pub(crate) max_turns: Option<usize>,
    pub(crate) model_override: Option<String>,
    pub(crate) reasoning_override: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedBackgroundRecord {
    pub(crate) id: String,
    agent_name: String,
    display_label: String,
    description: String,
    source: String,
    color: Option<String>,
    session_id: String,
    exec_session_id: String,
    desired_enabled: bool,
    status: BackgroundSubprocessStatus,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    started_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
    pid: Option<u32>,
    prompt: String,
    summary: Option<String>,
    error: Option<String>,
    archive_path: Option<PathBuf>,
    transcript_path: Option<PathBuf>,
    max_turns: Option<usize>,
    model_override: Option<String>,
    reasoning_override: Option<String>,
    restart_attempts: u8,
    #[serde(default)]
    exit_code: Option<i32>,
    #[serde(default)]
    termination_requested: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedBackgroundState {
    #[serde(default)]
    pub(crate) records: Vec<PersistedBackgroundRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackgroundRecord {
    pub(crate) id: String,
    pub(crate) agent_name: String,
    pub(crate) display_label: String,
    pub(crate) description: String,
    pub(crate) source: String,
    pub(crate) color: Option<String>,
    pub(crate) session_id: String,
    pub(crate) exec_session_id: String,
    pub(crate) desired_enabled: bool,
    pub(crate) status: BackgroundSubprocessStatus,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) updated_at: DateTime<Utc>,
    pub(crate) started_at: Option<DateTime<Utc>>,
    pub(crate) ended_at: Option<DateTime<Utc>>,
    pub(crate) pid: Option<u32>,
    pub(crate) prompt: String,
    pub(crate) summary: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) archive_path: Option<PathBuf>,
    pub(crate) transcript_path: Option<PathBuf>,
    pub(crate) max_turns: Option<usize>,
    pub(crate) model_override: Option<String>,
    pub(crate) reasoning_override: Option<String>,
    pub(crate) restart_attempts: u8,
    #[serde(default)]
    pub(crate) exit_code: Option<i32>,
    #[serde(default)]
    pub(crate) termination_requested: bool,
}

// ─── Status Entry Builders ──────────────────────────────────────────────────

impl ChildRecord {
    /// Project this record into the serializable status entry surfaced by the
    /// controller API.
    pub(crate) fn build_status_entry(&self) -> SubagentStatusEntry {
        SubagentStatusEntry {
            id: self.id.clone(),
            session_id: self.session_id.clone(),
            parent_thread_id: self.parent_thread_id.clone(),
            agent_name: self.spec.name.clone(),
            display_label: self.display_label.clone(),
            description: self.spec.description.clone(),
            source: self.spec.source.label(),
            color: self.spec.color.clone(),
            status: self.status,
            background: self.background,
            depth: self.depth,
            created_at: self.created_at,
            updated_at: self.updated_at,
            completed_at: self.completed_at,
            summary: self.summary.clone(),
            error: self.error.clone(),
            transcript_path: self.transcript_path.clone(),
            nickname: self.spec.nickname_candidates.first().cloned(),
        }
    }

    /// Close the live channel and move input steered into an unfinished run
    /// back to the front of the queue. A no-op after a normal finalize.
    pub(crate) fn requeue_unconfirmed_live_input(&mut self) {
        self.live.close_run();
        let steered = self.live.take_unconfirmed();
        self.live.requeue(&mut self.queued_prompts, steered);
    }

    /// Undelivered input this child holds: queued plus live-but-unconfirmed.
    #[must_use]
    pub(crate) fn pending_input_len(&self) -> usize {
        self.queued_prompts.len() + self.live.unconfirmed_len()
    }

    pub(crate) fn dequeue_run(&mut self) -> Option<ChildRunRequest> {
        // Input steered into a run that never finalized (abort, panic) was
        // never durably applied; it goes ahead of anything queued later.
        self.requeue_unconfirmed_live_input();
        let prompt = self.live.dequeue(&mut self.queued_prompts)?;
        self.status = SubagentStatus::Running;
        self.updated_at = Utc::now();
        let steering = self.live.open_run();
        Some(ChildRunRequest {
            prompt,
            steering,
            max_turns: self.max_turns,
            model_override: self.model_override.clone(),
            reasoning_override: self.reasoning_override.clone(),
        })
    }

    /// Apply execution result to the record state. Returns whether the child
    /// still has queued work and should continue looping.
    pub(crate) fn apply_result(&mut self, execute: anyhow::Result<ChildRunResult>) -> bool {
        self.live.close_run();
        let steered = self.live.take_unconfirmed();
        match execute {
            Ok(mut result) => {
                // The run's history is kept: only input it never applied needs
                // redelivery.
                self.live
                    .requeue(&mut self.queued_prompts, std::mem::take(&mut result.undelivered_inputs));
                self.status = if result.outcome.is_success() {
                    SubagentStatus::Completed
                } else {
                    SubagentStatus::Failed
                };
                self.summary = Some(result.summary);
                // Store error info for all non-success outcomes, not just Failed.
                // This ensures budget/turn limits and other terminations carry a
                // diagnostic message for debugging.
                self.error = if result.outcome.is_success() {
                    None
                } else {
                    Some(result.outcome.description())
                };
                self.transcript_path = result.transcript_path;
                self.stored_messages = result.messages;
            }
            Err(error) => {
                // A failed run's history is discarded, so everything steered
                // into it must be delivered again.
                self.live.requeue(&mut self.queued_prompts, steered);
                self.status = SubagentStatus::Failed;
                self.summary = None;
                // With its causes: the parent decides what to do from this text.
                self.error = Some(format!("{error:#}"));
            }
        }
        let has_more_work = !self.queued_prompts.is_empty();
        if has_more_work {
            self.status = SubagentStatus::Queued;
            self.completed_at = None;
        } else if self.status.is_terminal() {
            self.completed_at = Some(Utc::now());
        }
        self.notify.notify_waiters();
        has_more_work
    }

    /// Build the hook payload for a terminal run (no more queued prompts).
    pub(crate) fn build_hook_payload(&self) -> (String, String, String, String, bool, String, Option<PathBuf>) {
        (
            self.parent_thread_id.clone(),
            self.session_id.clone(),
            self.spec.name.clone(),
            self.display_label.clone(),
            self.background,
            self.status.as_str().to_string(),
            self.transcript_path.clone().or_else(|| self.archive_path.clone()),
        )
    }
}

impl BackgroundRecord {
    /// Project this record into the serializable status entry surfaced by the
    /// controller API.
    pub(crate) fn build_status_entry(&self) -> BackgroundSubprocessEntry {
        BackgroundSubprocessEntry {
            id: self.id.clone(),
            session_id: self.session_id.clone(),
            exec_session_id: self.exec_session_id.clone(),
            agent_name: self.agent_name.clone(),
            display_label: self.display_label.clone(),
            description: self.description.clone(),
            source: self.source.clone(),
            color: self.color.clone(),
            status: self.status,
            exit_code: self.exit_code,
            termination_requested: self.termination_requested,
            desired_enabled: self.desired_enabled,
            created_at: self.created_at,
            updated_at: self.updated_at,
            started_at: self.started_at,
            ended_at: self.ended_at,
            pid: self.pid,
            summary: self.summary.clone(),
            error: self.error.clone(),
            archive_path: self.archive_path.clone(),
            transcript_path: self.transcript_path.clone(),
        }
    }

    pub(crate) fn into_persisted(self) -> PersistedBackgroundRecord {
        PersistedBackgroundRecord {
            id: self.id,
            agent_name: self.agent_name,
            display_label: self.display_label,
            description: self.description,
            source: self.source,
            color: self.color,
            session_id: self.session_id,
            exec_session_id: self.exec_session_id,
            exit_code: self.exit_code,
            termination_requested: self.termination_requested,
            desired_enabled: self.desired_enabled,
            status: self.status,
            created_at: self.created_at,
            updated_at: self.updated_at,
            started_at: self.started_at,
            ended_at: self.ended_at,
            pid: self.pid,
            prompt: self.prompt,
            summary: self.summary,
            error: self.error,
            archive_path: self.archive_path,
            transcript_path: self.transcript_path,
            max_turns: self.max_turns,
            model_override: self.model_override,
            reasoning_override: self.reasoning_override,
            restart_attempts: self.restart_attempts,
        }
    }

    pub(crate) fn from_persisted(record: PersistedBackgroundRecord) -> Self {
        Self {
            id: record.id,
            agent_name: record.agent_name,
            display_label: record.display_label,
            description: record.description,
            source: record.source,
            color: record.color,
            session_id: record.session_id,
            exec_session_id: record.exec_session_id,
            exit_code: record.exit_code,
            termination_requested: record.termination_requested,
            desired_enabled: record.desired_enabled,
            status: record.status,
            created_at: record.created_at,
            updated_at: record.updated_at,
            started_at: record.started_at,
            ended_at: record.ended_at,
            pid: record.pid,
            prompt: record.prompt,
            summary: record.summary,
            error: record.error,
            archive_path: record.archive_path,
            transcript_path: record.transcript_path,
            max_turns: record.max_turns,
            model_override: record.model_override,
            reasoning_override: record.reasoning_override,
            restart_attempts: record.restart_attempts,
        }
    }
}

// ─── Controller State ───────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct TurnDelegationHints {
    pub(crate) explicit_mentions: Vec<String>,
    pub(crate) explicit_request: bool,
    pub(crate) current_input: String,
}

pub struct ControllerState {
    pub(crate) discovered: DiscoveredSubagents,
    pub(crate) parent_messages: Vec<Message>,
    pub(crate) turn_hints: TurnDelegationHints,
    pub(crate) children: BTreeMap<String, ChildRecord>,
    pub(crate) background_children: BTreeMap<String, BackgroundRecord>,
    pub(crate) background_completion_identities: VecDeque<String>,
    /// Parent allow-lists every delegated child's toolset is capped to.
    pub(crate) parent_tool_ceiling: super::tool_ceiling::ParentToolCeiling,
}

// ─── Child Run Result ───────────────────────────────────────────────────────

pub struct ChildRunResult {
    pub(crate) messages: Vec<Message>,
    pub(crate) summary: String,
    pub(crate) outcome: TaskOutcome,
    pub(crate) transcript_path: Option<PathBuf>,
    /// Steered input the run accepted but never applied to its history.
    pub(crate) undelivered_inputs: Vec<String>,
}
