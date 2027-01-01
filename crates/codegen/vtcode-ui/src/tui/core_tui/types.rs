mod active_plan;
mod content;
mod diff;
mod goal_tracker;
mod local_agents;
mod overlay;
mod plan;
mod program_status;
mod protocol;
mod selection;
mod slash;
mod style;
mod task_tracker;

pub use active_plan::ActivePlanEntry;
pub use content::ContentPart;
pub use diff::{DiffHunk, DiffPreviewMode, DiffPreviewState, TrustMode};
pub use goal_tracker::{GoalTrackerRow, GoalTrackerTone};
pub use local_agents::{BackgroundTarget, ExecSessionAction, LocalAgentEntry, LocalAgentKind, LocalAgentStatus};
pub(crate) use overlay::OverlayRequest;
pub use overlay::{
    AgentPaletteItem, AgentPaletteTransientRequest, DiffOverlayRequest, FilePaletteTransientRequest,
    ListOverlayRequest, LocalAgentsTransientRequest, ModalOverlayRequest, TaskPanelMetadata, TaskPanelTransientRequest,
    TransientEvent, TransientHotkey, TransientHotkeyAction, TransientHotkeyKey, TransientRequest,
    TransientSelectionChange, TransientSubmission, WizardOverlayRequest,
};
pub use plan::{PlanContent, PlanPhase, PlanStep};
pub use program_status::ProgramStatusWaitGuard;
pub use protocol::{
    ActivityState, ArchivedPromptEntry, EventCallback, EventDisposition, FocusChangeCallback, InlineCommand,
    InlineEvent, InlineEventCallback, InlineHandle, InlineMessageKind, InlineSession, PreviewCallback, ProgressGuard,
    SubmissionPhase, SubmittedInput,
};
pub(crate) use protocol::{EventCallbackRef, InlineCommandSender, TransientActivitySignal, deliver_event};
pub use selection::{
    Freeform, InlineItemKind, InlineListItem, InlineListSearchConfig, InlineListSelection, OpenAIServiceTierChoice,
    RewindAction, SecurePromptConfig, WizardModalMode, WizardStep,
};
pub use slash::SlashCommandItem;
pub use style::{
    InlineHeaderBadge, InlineHeaderContext, InlineHeaderHighlight, InlineHeaderStatusBadge, InlineHeaderStatusTone,
    InlineLinkRange, InlineLinkTarget, InlineSegment, InlineStatus, InlineTextStyle, InlineTheme, InlineTone,
    InlineTranscriptLine,
};
pub use task_tracker::{TaskTrackerRow, TaskTrackerTone};
pub use vtcode_commons::ui_protocol::{CompactActivityMetadata, ToolOutputId};
