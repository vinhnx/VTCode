use crate::tui::core_tui::types::{
    define_inline_message_commands, impl_inline_control_methods, impl_inline_message_methods,
};
use std::sync::Arc;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use super::overlay::{ModalOverlayRequest, OverlayEvent, OverlayRequest};
use super::selection::{InlineListSelection, SecurePromptConfig};
use super::style::{InlineHeaderContext, InlineTextStyle, InlineTheme};
use crate::tui::core_tui::session::config::AppearanceConfig;
use crate::tui::options::FullscreenInteractionSettings;
use crate::tui::queue::QueueEntrySnapshot;

pub use vtcode_commons::ui_protocol::ActivityState;
pub use vtcode_commons::ui_protocol::InlineMessageKind;
pub use vtcode_commons::ui_protocol::SubmittedInput;

define_inline_message_commands! {
    pub enum InlineCommand {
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
        SetGoalTracker(Option<super::GoalTrackerRow>),
        /// Show, refresh, or hide (`None`) the live task-tracker row.
        SetTaskTracker(Option<super::TaskTrackerRow>),
        SetPrimaryAgent {
            name: Option<String>,
            color: Option<String>,
        },
        SetCursorVisible(bool),
        SetInputEnabled(bool),
        SetImageInputEnabled(bool),
        SetInput(String),
        RestoreInputDraft(SubmittedInput),
        ApplySuggestedPrompt(String),
        SetInlinePromptSuggestion {
            suggestion: String,
            llm_generated: bool,
        },
        ClearInlinePromptSuggestion,
        ClearInput,
        ForceRedraw,
        ShowOverlay {
            request: Box<OverlayRequest>,
        },
        CloseOverlay,
        // App-only palette/history commands are defined in the app protocol layer.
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

/// Core-session event protocol. PAIRED with
/// `app::types::protocol::InlineEvent`, which is a superset (`WebmcpSubmit`,
/// `Transient`, `FileSelected`, `OpenToolOutputInEditor`,
/// `OpenToolOutputScrollback`) and replaces `Overlay(OverlayEvent)` with
/// `Transient(TransientEvent)`. The app bridge converts variant-by-variant
/// in `app::types::protocol`'s `From` impl. When adding a variant here, add
/// the matching variant there AND to that `From` impl; the compiler only
/// enforces the bridge in one direction.
#[derive(Debug, Clone)]
pub enum InlineEvent {
    Submit(SubmittedInput),
    QueueSubmit(SubmittedInput),
    /// Mid-turn steer. External embedders emit this directly; the built-in
    /// TUI emits it for busy plain-Enter text only when
    /// `ui.busy_enter_behavior` is `steer` (default `queue` keeps
    /// `QueueSubmit`).
    Steer(SubmittedInput),
    /// Execute `/goal` against live tracker state without queueing its text.
    GoalCommand(SubmittedInput),
    ProcessLatestQueued,
    /// Edit the newest visible pending row, identified by the snapshot id
    /// the UI popped into the composer (plus its text as a fallback for
    /// optimistic rows the runloop has not acknowledged yet). The runloop
    /// retires that exact row (a queued input or a pending steer) instead
    /// of guessing.
    EditQueue {
        entry_id: Option<String>,
        text: String,
        /// The popped snapshot row was a steer row. The send-time
        /// callback tombstones its pending steer immediately, so
        /// mid-turn steering boundaries honor the edit before the
        /// between-turns poll ever drains this event.
        target_is_steer: bool,
    },
    /// A steer the runtime rejected, deferred by its outcome watcher for
    /// ordinary queueing. Carries the registry seq so a queue-edit that
    /// lands before this drains can still suppress delivery on the main
    /// task (the watcher-side cancel check alone races the edit event).
    RejectedSteerFallback {
        seq: u64,
        input: SubmittedInput,
    },
    Overlay(OverlayEvent),
    Cancel,
    Exit,
    Interrupt,
    Pause,
    Resume,
    BackgroundOperation,
    ExecSessionAction {
        id: String,
        action: super::local_agents::ExecSessionAction,
    },
    ScrollLineUp,
    ScrollLineDown,
    ScrollPageUp,
    ScrollPageDown,
    JumpToLastChange,
    OpenFileInEditor(String),
    OpenUrl(String),
    LaunchEditor {
        draft: String,
    },
    ForceCancelPtySession,
    RequestInlinePromptSuggestion(String),
    CyclePrimaryAgent,
    SelectPrimaryAgent {
        name: Option<String>,
    },
    HistoryPrevious,
    HistoryNext,
    ToggleToolDisplayMode,
}

/// Whether the send-time callback already acted on an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum EventDisposition {
    /// Queue the event for the session's input loop. That loop is parked while
    /// a turn runs, so the event waits until the turn ends.
    Forward,
    /// The callback acted on the event or handed it to a live task. It must
    /// not be queued as well, or it would run a second time after the turn.
    Consumed,
}

pub type EventCallback<E> = Arc<dyn Fn(&E) -> EventDisposition + Send + Sync + 'static>;
pub(crate) type EventCallbackRef<'a, E> = &'a (dyn Fn(&E) -> EventDisposition + Send + Sync + 'static);

/// Offer `event` to the send-time callback, then queue it unless consumed.
pub(crate) fn deliver_event<E: Clone>(
    event: &E,
    events: &UnboundedSender<E>,
    callback: Option<EventCallbackRef<'_, E>>,
) {
    if callback.is_some_and(|callback| callback(event) == EventDisposition::Consumed) {
        return;
    }
    let _ = events.send(event.clone());
}

pub type InlineEventCallback = EventCallback<InlineEvent>;
pub type FocusChangeCallback = Arc<dyn Fn(bool) + Send + Sync + 'static>;
pub type PreviewCallback = Arc<dyn Fn(Option<&InlineListSelection>) -> anyhow::Result<()> + Send + Sync + 'static>;

#[derive(Clone)]
pub struct InlineHandle {
    pub(crate) diagnostic_observer: vtcode_commons::diagnostics::DiagnosticObserver,
    pub(crate) sender: UnboundedSender<InlineCommand>,
}

impl InlineHandle {
    pub fn new_for_tests(sender: UnboundedSender<InlineCommand>) -> Self {
        Self { sender, diagnostic_observer: Default::default() }
    }

    fn send_command(&self, command: InlineCommand) {
        if self.sender.is_closed() {
            return;
        }
        let _ = self.sender.send(command);
    }

    impl_inline_message_methods!(InlineCommand);
    impl_inline_control_methods!(InlineCommand);

    pub fn set_placeholder_with_style(&self, hint: Option<String>, style: Option<InlineTextStyle>) {
        self.send_command(InlineCommand::SetPlaceholder { hint, style });
    }

    pub fn show_overlay(&self, request: OverlayRequest) {
        self.send_command(InlineCommand::ShowOverlay { request: Box::new(request) });
    }

    pub fn show_modal(&self, title: String, lines: Vec<String>, secure_prompt: Option<SecurePromptConfig>) {
        self.show_overlay(OverlayRequest::Modal(ModalOverlayRequest {
            title,
            lines,
            secure_prompt,
            is_help_modal: false,
        }));
    }
}

pub struct InlineSession {
    pub handle: InlineHandle,
    pub events: UnboundedReceiver<InlineEvent>,
}

impl InlineSession {
    pub async fn next_event(&mut self) -> Option<InlineEvent> {
        self.events.recv().await
    }

    pub fn clone_inline_handle(&self) -> InlineHandle {
        self.handle.clone()
    }
}
