use crate::tui::core_tui::types::{
    define_inline_message_commands, impl_inline_control_methods, impl_inline_message_methods,
};
use std::collections::VecDeque;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    mpsc::SyncSender,
};

use chrono::{DateTime, Utc};
use hashbrown::HashMap;
use tokio::sync::{
    Notify,
    mpsc::{UnboundedReceiver, UnboundedSender},
};
use vtcode_commons::ui_protocol::{CompactActivityMetadata, SlashCommandItem, TaskItemStatus, ToolOutputId};

use super::overlay::{
    AgentPaletteItem, AgentPaletteTransientRequest, FilePaletteTransientRequest, ListOverlayRequest,
    LocalAgentsTransientRequest, ModalOverlayRequest, TaskPanelMetadata, TaskPanelTransientRequest, TransientEvent,
    TransientRequest,
};
use crate::tui::core_tui::session::config::AppearanceConfig;
pub use crate::tui::core_tui::types::SubmittedInput;
use crate::tui::core_tui::types::{
    ActivePlanEntry, ActivityState, BackgroundTarget, EventCallback, ExecSessionAction, InlineHeaderContext,
    InlineListItem, InlineListSearchConfig, InlineListSelection, InlineMessageKind, InlineSegment, InlineTextStyle,
    InlineTheme, InlineTranscriptLine, LocalAgentEntry, SecurePromptConfig,
};
use crate::tui::options::FullscreenInteractionSettings;
use crate::tui::queue::QueueEntrySnapshot;

const MAX_DEFERRED_EVENTS: usize = 32;

/// Shared state and wake-up signal for deferred bridge input.
///
/// The UI can close a captured-input surface without emitting an inline event
/// (for example, Esc on the local-agents drawer). A boolean alone cannot wake
/// an already waiting [`InlineSession::next_event`], so the state carries a
/// notification alongside the atomic flag.
#[derive(Default)]
pub(crate) struct TransientActivitySignal {
    active: AtomicBool,
    changed: Notify,
}

impl TransientActivitySignal {
    pub(crate) fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub(crate) fn set_active(&self, active: bool) {
        let previous = self.active.swap(active, Ordering::AcqRel);
        if previous != active {
            self.changed.notify_one();
        }
    }

    async fn wait_for_change(&self) {
        self.changed.notified().await;
    }
}

/// A user prompt from a previous session archive, used to populate the history picker.
#[derive(Debug, Clone)]
pub struct ArchivedPromptEntry {
    pub content: String,
    pub created_at: DateTime<Utc>,
    pub in_workspace: bool,
}

/// Where a submission stands at the runloop's idle boundary.
///
/// Slash commands, rejected prompts, and similar input finish without starting
/// a turn, so no terminal `ThreadEvent` marks their end. A host that tracks
/// submissions needs these signals; the terminal UI ignores them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmissionPhase {
    /// The runloop took the submission. Output that follows belongs to it.
    Accepted,
    /// The submission became a turn; its terminal event ends it.
    TurnStarted,
    /// The submission ended without a turn and no dialog is waiting on it.
    Settled,
}

define_inline_message_commands! {
    pub enum InlineCommand {
        /// Print rows beside the running turn. They never join its live block.
        AppendAside {
            lines: Vec<InlineTranscriptLine>,
        },
        /// Report the progress of one submission. Handled by hosts.
        SetSubmissionPhase(SubmissionPhase),
        /// Report how much of the model's context window is in use. Handled by hosts.
        SetContextUsage {
            used_tokens: u64,
            limit_tokens: u64,
        },
        /// Retain one complete tool-call capture for the session-local viewer.
        RecordToolOutput {
            id: ToolOutputId,
            lines: Vec<String>,
        },
        /// Append a summary line and associate it with a previously recorded
        /// capture. This is a UI-only identity edge, not a transcript event.
        AppendToolOutputLine {
            id: ToolOutputId,
            kind: InlineMessageKind,
            segments: Vec<InlineSegment>,
        },
        /// Append a compact successful-command activity row.
        ///
        /// UI-only identity edge derived from the canonical `ThreadEvent` tool
        /// outcome, not a new source of truth: grouping must stay consistent with
        /// `vtcode_commons::ui_protocol::tool_summary` boundaries.
        AppendCompactActivity(CompactActivityMetadata),
        /// Store a completed-edit review payload for explicit expand activation.
        RecordDiffReview(vtcode_commons::ui_protocol::DiffReviewAnchor),
        /// Focus an existing capture in Transcript Review without submitting input.
        FocusTranscriptReview {
            id: ToolOutputId,
        },
        /// Replace the current compact successful-command activity row with an
        /// updated contiguous group.
        ///
        /// UI-only identity edge; see [`InlineCommand::AppendCompactActivity`].
        /// Only contiguous successful command activity may group; transient PTY
        /// rows stay separate.
        ReplaceCompactActivity(CompactActivityMetadata),
        /// Replace the live PTY preview block with a compact activity row after
        /// the command has completed. Complete output is retained separately.
        ///
        /// UI-only identity edge; see [`InlineCommand::AppendCompactActivity`].
        CollapsePtyBlock(CompactActivityMetadata),
        SetPrompt {
            prefix: String,
            style: InlineTextStyle,
        },
        SetPlaceholder {
            hint: Option<String>,
            style: Option<InlineTextStyle>,
        },
        SetMessageLabels {
            agent: Option<String>,
            user: Option<String>,
        },
        SetHeaderContext {
            context: Box<InlineHeaderContext>,
        },
        SetInputStatus {
            left: Option<String>,
            right: Option<String>,
        },
        SetConfiguredInputStatus {
            left: Option<String>,
            right: Option<String>,
        },
        ProgramStatus(vtcode_commons::program_status::ProgramStatusUpdate),
        ProgramResume(vtcode_commons::program_resume::ProgramResumeUpdate),
        SetActivityState(ActivityState),
        /// Whether the runloop is running a turn. Input routing follows this, never
        /// the status text, which reduced motion and custom labels change.
        SetTurnActive(bool),
        UpdateProgress(vtcode_commons::ui_protocol::ProgressUpdate),
        SetTerminalTitleItems {
            items: Option<Vec<String>>,
        },
        SetTerminalTitleThreadLabel {
            label: Option<String>,
        },
        SetTerminalTitleGitBranch {
            branch: Option<String>,
        },
        SetTheme {
            theme: InlineTheme,
        },
        SetColorSchemeAuto {
            enabled: bool,
        },
        SetAppearance {
            appearance: AppearanceConfig,
        },
        SetFullscreenInteraction {
            interaction: FullscreenInteractionSettings,
        },
        /// Replace the live action bindings after a valid configuration reload.
        SetKeyBindings {
            bindings: HashMap<String, Vec<String>>,
        },
        SetQueuedInputs {
            entries: Vec<QueueEntrySnapshot>,
        },
        SetSubprocessEntries {
            entries: Vec<String>,
        },
        SetSubagentPreview {
            text: Option<String>,
        },
        /// Show, refresh, or hide (`None`) the live `/goal` tracker row.
        SetGoalTracker(Option<crate::tui::core_tui::types::GoalTrackerRow>),
        /// Show, refresh, or hide (`None`) the live task-tracker row.
        SetTaskTracker(Option<crate::tui::core_tui::types::TaskTrackerRow>),
        SetLocalAgents {
            entries: Vec<LocalAgentEntry>,
        },
        /// Rendered transcript or output of the row the background viewer
        /// watches (see [`InlineEvent::WatchBackgroundTranscript`]). Lines are
        /// the same styled rows the main transcript receives, so the viewer
        /// renders them exactly like the main agent. Ignored unless the
        /// viewer is open on `target`. Handled at the app layer.
        SetBackgroundTranscript {
            target: BackgroundTarget,
            lines: Vec<InlineTranscriptLine>,
        },
        /// Sidebar snapshot of the session's approved plan (`None` clears it).
        /// Pushed once at the approval boundary; cleared on the next planning
        /// entry. Handled at the app layer like `SetLocalAgents`.
        SetActivePlan {
            entry: Option<ActivePlanEntry>,
        },
        /// Inject archived prompts from previous sessions into the history picker.
        SetArchivedHistory {
            entries: Vec<ArchivedPromptEntry>,
        },
        SetPrimaryAgent {
            name: Option<String>,
            color: Option<String>,
        },
        SetCursorVisible(bool),
        SetInputEnabled(bool),
        SetImageInputEnabled(bool),
        SetInput(String),
        /// Put the text back that the user edited elsewhere, starting from
        /// `draft`. Anything typed in the meantime stays.
        ApplyEditedDraft {
            draft: String,
            edited: String,
        },
        RestoreInputDraft(SubmittedInput),
        ApplySuggestedPrompt(String),
        SetInlinePromptSuggestion {
            suggestion: String,
            llm_generated: bool,
        },
        ClearInlinePromptSuggestion,
        ClearInput,
        ForceRedraw,
        ShowTransient {
            request: Box<TransientRequest>,
        },
        /// Deliver the full recursive workspace file list (discovered in the
        /// background) so the file palette's Search mode can match against it.
        UpdateFilePaletteSearch {
            files: Vec<String>,
        },
        /// Replace the slash-command palette after background prompt-template
        /// discovery. Lets first paint spawn with built-ins only; templates merge
        /// in without blocking `spawn_session_with_options`.
        SetSlashCommands {
            commands: Vec<SlashCommandItem>,
        },
        CloseTransient,
        ClearScreen,
        SuspendEventLoop,
        ResumeEventLoop,
        ClearInputQueue,
        StopEventStream,
        StartEventStream,
        SetSkipConfirmations(bool),
        Shutdown,
        /// Update reasoning stage in header context
        SetReasoningStage(Option<String>),
    }
}

/// App-session event protocol. PAIRED with
/// `core_tui::types::protocol::InlineEvent` (the core-session subset whose
/// `Overlay(OverlayEvent)` maps to `Self::Transient`). This is the richer
/// copy; when adding a variant here, decide whether the core protocol needs
/// it too and update the bridge `From` impl below.
#[derive(Debug, Clone)]
pub enum InlineEvent {
    Submit(SubmittedInput),
    /// Submit text from the WebMCP bridge without interpreting slash commands.
    WebmcpSubmit(SubmittedInput),
    QueueSubmit(SubmittedInput),
    /// Mid-turn steer (external embedders plus busy plain-Enter text when
    /// `ui.busy_enter_behavior` is `steer`).
    Steer(SubmittedInput),
    /// Execute `/goal` against live tracker state without queueing its text.
    GoalCommand(SubmittedInput),
    ProcessLatestQueued,
    /// Edit the newest visible pending row, identified by the snapshot id
    /// the UI popped into the composer (queued input or pending steer),
    /// with its text as a fallback for unacknowledged optimistic rows.
    EditQueue {
        entry_id: Option<String>,
        text: String,
        /// The popped snapshot row was a steer row. The send-time
        /// callback tombstones its pending steer immediately, so
        /// mid-turn steering boundaries honor the edit before the
        /// between-turns poll ever drains this event.
        target_is_steer: bool,
    },
    /// Drop every queued prompt and pending steer that was submitted before.
    ClearQueue,
    /// See core `InlineEvent::RejectedSteerFallback`.
    RejectedSteerFallback {
        seq: u64,
        input: SubmittedInput,
    },
    Transient(TransientEvent),
    Cancel,
    Exit,
    Interrupt,
    Pause,
    Resume,
    BackgroundOperation,
    ExecSessionAction {
        id: String,
        action: ExecSessionAction,
    },
    ScrollLineUp,
    ScrollLineDown,
    ScrollPageUp,
    ScrollPageDown,
    JumpToLastChange,
    FileSelected(String),
    OpenFileInEditor(String),
    OpenUrl(String),
    LaunchEditor {
        draft: String,
    },
    OpenToolOutputInEditor(String),
    OpenToolOutputScrollback(String),
    ForceCancelPtySession,
    RequestInlinePromptSuggestion(String),
    CyclePrimaryAgent,
    SelectPrimaryAgent {
        name: Option<String>,
    },
    HistoryPrevious,
    HistoryNext,
    ToggleToolDisplayMode,
    /// The background viewer shows this row (`Some`) or closed (`None`). Hosts must handle it from the session event
    /// callback, never the idle input loop: the viewer opens mid-turn and
    /// must not wait for the turn to end.
    WatchBackgroundTranscript(Option<BackgroundTarget>),
}

pub type InlineEventCallback = EventCallback<InlineEvent>;

#[derive(Clone)]
pub(crate) enum InlineCommandSender {
    Unbounded(UnboundedSender<InlineCommand>),
    Bounded {
        sender: SyncSender<InlineCommand>,
        receiver_closed: Arc<AtomicBool>,
    },
}

#[derive(Debug)]
pub(crate) struct InlineCommandSendError;

impl InlineCommandSender {
    fn send(&self, command: InlineCommand) -> Result<(), InlineCommandSendError> {
        match self {
            Self::Unbounded(sender) => sender.send(command).map_err(|_| InlineCommandSendError),
            Self::Bounded { sender, .. } => sender.send(command).map_err(|_| InlineCommandSendError),
        }
    }

    fn is_closed(&self) -> bool {
        match self {
            Self::Unbounded(sender) => sender.is_closed(),
            Self::Bounded { receiver_closed, .. } => receiver_closed.load(Ordering::Acquire),
        }
    }
}

impl From<crate::tui::core_tui::types::InlineEvent> for InlineEvent {
    fn from(value: crate::tui::core_tui::types::InlineEvent) -> Self {
        match value {
            crate::tui::core_tui::types::InlineEvent::Submit(text) => Self::Submit(text),
            crate::tui::core_tui::types::InlineEvent::QueueSubmit(text) => Self::QueueSubmit(text),
            crate::tui::core_tui::types::InlineEvent::Steer(text) => Self::Steer(text),
            crate::tui::core_tui::types::InlineEvent::GoalCommand(text) => Self::GoalCommand(text),
            crate::tui::core_tui::types::InlineEvent::ProcessLatestQueued => Self::ProcessLatestQueued,
            crate::tui::core_tui::types::InlineEvent::EditQueue { entry_id, text, target_is_steer } => {
                Self::EditQueue { entry_id, text, target_is_steer }
            }
            crate::tui::core_tui::types::InlineEvent::RejectedSteerFallback { seq, input } => {
                Self::RejectedSteerFallback { seq, input }
            }
            crate::tui::core_tui::types::InlineEvent::Overlay(event) => Self::Transient(event.into()),
            crate::tui::core_tui::types::InlineEvent::Cancel => Self::Cancel,
            crate::tui::core_tui::types::InlineEvent::Exit => Self::Exit,
            crate::tui::core_tui::types::InlineEvent::Interrupt => Self::Interrupt,
            crate::tui::core_tui::types::InlineEvent::Pause => Self::Pause,
            crate::tui::core_tui::types::InlineEvent::Resume => Self::Resume,
            crate::tui::core_tui::types::InlineEvent::BackgroundOperation => Self::BackgroundOperation,
            crate::tui::core_tui::types::InlineEvent::ExecSessionAction { id, action } => {
                Self::ExecSessionAction { id, action }
            }
            crate::tui::core_tui::types::InlineEvent::ScrollLineUp => Self::ScrollLineUp,
            crate::tui::core_tui::types::InlineEvent::ScrollLineDown => Self::ScrollLineDown,
            crate::tui::core_tui::types::InlineEvent::ScrollPageUp => Self::ScrollPageUp,
            crate::tui::core_tui::types::InlineEvent::ScrollPageDown => Self::ScrollPageDown,
            crate::tui::core_tui::types::InlineEvent::JumpToLastChange => Self::JumpToLastChange,
            crate::tui::core_tui::types::InlineEvent::OpenFileInEditor(path) => Self::OpenFileInEditor(path),
            crate::tui::core_tui::types::InlineEvent::OpenUrl(url) => Self::OpenUrl(url),
            crate::tui::core_tui::types::InlineEvent::LaunchEditor { draft } => Self::LaunchEditor { draft },
            crate::tui::core_tui::types::InlineEvent::ForceCancelPtySession => Self::ForceCancelPtySession,
            crate::tui::core_tui::types::InlineEvent::RequestInlinePromptSuggestion(draft) => {
                Self::RequestInlinePromptSuggestion(draft)
            }
            crate::tui::core_tui::types::InlineEvent::CyclePrimaryAgent => Self::CyclePrimaryAgent,
            crate::tui::core_tui::types::InlineEvent::SelectPrimaryAgent { name } => Self::SelectPrimaryAgent { name },
            crate::tui::core_tui::types::InlineEvent::HistoryPrevious => Self::HistoryPrevious,
            crate::tui::core_tui::types::InlineEvent::HistoryNext => Self::HistoryNext,
            crate::tui::core_tui::types::InlineEvent::ToggleToolDisplayMode => Self::ToggleToolDisplayMode,
        }
    }
}

#[derive(Default)]
struct InlineLayoutState {
    agent_label_frame_width: AtomicUsize,
}

#[derive(Clone)]
struct HandleProgress {
    operation: vtcode_commons::ui_protocol::ProgressOperation,
    phase: vtcode_commons::ui_protocol::ProgressPhase,
}

#[derive(Clone)]
pub struct InlineHandle {
    diagnostic_observer: vtcode_commons::diagnostics::DiagnosticObserver,
    pub(crate) sender: InlineCommandSender,
    message_layout: Arc<InlineLayoutState>,
    deferred_events: Arc<Mutex<VecDeque<InlineEvent>>>,
    deferred_notify: Arc<Notify>,
    transient_activity: Arc<TransientActivitySignal>,
    /// Whether the app session owns the authoritative transient stack. A
    /// standalone handle has no stack to resync after a close, so it updates
    /// the signal eagerly; the UI-owned handle waits for AppSession to expose
    /// the next visible surface before releasing input ownership.
    ui_owned_transient_activity: bool,
    next_tool_output_id: Arc<AtomicU64>,
    progress_operation: Arc<Mutex<Option<HandleProgress>>>,
    /// A submission was accepted and has neither started a turn nor settled.
    submission_open: Arc<AtomicBool>,
}

/// Return the deferred-input state for requests that own or release input.
/// Passive updates and palette preloads leave the current state unchanged.
fn transient_input_state(request: &TransientRequest) -> Option<bool> {
    match request {
        TransientRequest::Modal(_)
        | TransientRequest::List(_)
        | TransientRequest::Wizard(_)
        | TransientRequest::Diff(_)
        | TransientRequest::HistoryPicker
        | TransientRequest::SlashPalette => Some(true),
        TransientRequest::FilePalette(request) => request.visible,
        TransientRequest::AgentPalette(request) => request.visible,
        TransientRequest::LocalAgents(request) => request.visible,
        // The task and goal panels are passive surfaces; they keep the input
        // enabled and therefore must not hold bridge events while visible.
        TransientRequest::TaskPanel(_) | TransientRequest::ToggleGoalPanel => None,
    }
}

/// Scoped owner; transferring a turn preserves its monotonic start time.
pub struct ProgressGuard {
    handle: InlineHandle,
    operation: vtcode_commons::ui_protocol::ProgressOperation,
    clear_on_drop: bool,
}

impl ProgressGuard {
    pub fn operation(&self) -> vtcode_commons::ui_protocol::ProgressOperation {
        self.operation
    }

    pub fn transfer(mut self) {
        self.clear_on_drop = false;
    }
}

impl Drop for ProgressGuard {
    fn drop(&mut self) {
        if !self.clear_on_drop {
            return;
        }
        self.handle
            .update_progress(vtcode_commons::ui_protocol::ProgressUpdate::Finish { operation: self.operation });
        if let Ok(mut current) = self.handle.progress_operation.lock()
            && current.as_ref().is_some_and(|current| current.operation == self.operation)
        {
            *current = None;
        }
    }
}

pub struct InlineSession {
    pub handle: InlineHandle,
    pub events: UnboundedReceiver<InlineEvent>,
    /// Background task running the terminal event loop. The host must await
    /// it after `shutdown()` before restoring terminal state itself;
    /// otherwise the task's final frames are painted onto the main screen.
    pub worker: Option<tokio::task::JoinHandle<()>>,
}

impl InlineSession {
    pub async fn next_event(&mut self) -> Option<InlineEvent> {
        loop {
            // Deferred events are only re-served once no captured-input
            // surface owns the bridge. A prompt waiting for its own answer
            // must use `next_live_event` instead: the UI releases ownership
            // before it emits the answer, so this would serve the deferred
            // head ahead of it.
            if !self.handle.transient_active()
                && let Some(event) = self.handle.take_deferred_event()
            {
                return Some(event);
            }

            tokio::select! {
                event = self.events.recv() => match event {
                    Some(event) => {
                        self.handle.release_answered_transient(&event);
                        return Some(event);
                    }
                    None if self.handle.transient_active() && self.handle.has_deferred_event() => {
                        // A closed UI channel must not strand bridge input
                        // behind a captured-input surface. Wait for the
                        // surface to release ownership, then drain it.
                        self.handle.wait_for_transient_activity_change().await;
                    }
                    None => return self.handle.take_deferred_event(),
                },
                _ = self.handle.wait_for_transient_activity_change() => {}
                _ = self.handle.wait_for_deferred_event() => {}
            }
        }
    }

    /// Receive the next event from the UI, never a deferred one.
    ///
    /// A prompt that blocks on its own answer reads through this. Deferred
    /// input belongs to the loop that runs after the prompt closes; serving it
    /// here would let it outrank an answer already in the channel. Returns
    /// `None` once the UI side is gone.
    pub async fn next_live_event(&mut self) -> Option<InlineEvent> {
        let event = self.events.recv().await;
        if let Some(event) = event.as_ref() {
            self.handle.release_answered_transient(event);
        }
        event
    }

    /// Wait for the TUI task to finish its own terminal teardown.
    ///
    /// Returns `true` when the task exited (or no task was spawned); `false`
    /// when it was still running after `timeout`, in which case the caller
    /// should force-restore the terminal as a backstop. On timeout the task
    /// is aborted to guarantee it cannot keep raw mode or the alternate
    /// screen active after the host has restored the terminal.
    pub async fn wait_for_exit(&mut self, timeout: std::time::Duration) -> bool {
        let Some(mut worker) = self.worker.take() else {
            return true;
        };
        let result = tokio::time::timeout(timeout, &mut worker).await;
        match result {
            Ok(_) => true,
            Err(_) => {
                worker.abort();
                // Give abort a brief moment to run drop handlers.
                let _ = tokio::time::timeout(std::time::Duration::from_millis(50), worker).await;
                false
            }
        }
    }

    pub fn set_skip_confirmations(&mut self, skip: bool) {
        self.handle.set_skip_confirmations(skip);
    }

    pub fn set_color_scheme_auto(&mut self, enabled: bool) {
        self.handle.set_color_scheme_auto(enabled);
    }

    pub fn clone_inline_handle(&self) -> InlineHandle {
        self.handle.clone()
    }
}

impl crate::tui::core_tui::runner::TuiCommand for InlineCommand {
    fn is_suspend_event_loop(&self) -> bool {
        matches!(self, InlineCommand::SuspendEventLoop)
    }

    fn is_resume_event_loop(&self) -> bool {
        matches!(self, InlineCommand::ResumeEventLoop)
    }

    fn is_clear_input_queue(&self) -> bool {
        matches!(self, InlineCommand::ClearInputQueue)
    }

    fn is_force_redraw(&self) -> bool {
        matches!(self, InlineCommand::ForceRedraw)
    }

    fn is_stop_event_stream(&self) -> bool {
        matches!(self, InlineCommand::StopEventStream)
    }

    fn is_start_event_stream(&self) -> bool {
        matches!(self, InlineCommand::StartEventStream)
    }

    fn absorb_transcript_append(&mut self, next: Self) -> Result<(), Self> {
        self.absorb_append(next)
    }
}

mod handle;

#[cfg(test)]
mod tests;
