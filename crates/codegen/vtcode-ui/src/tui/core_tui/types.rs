mod active_plan;
mod content;
mod control_commands;
mod goal_tracker;
mod local_agents;
mod message_commands;
mod overlay;
mod program_status;
mod protocol;
mod selection;
mod style;
mod task_tracker;

pub(crate) use control_commands::impl_inline_control_methods;
pub(crate) use message_commands::{define_inline_message_commands, impl_inline_message_methods};

pub use active_plan::ActivePlanEntry;
pub use content::ContentPart;
pub use goal_tracker::{GoalTrackerRow, GoalTrackerTone};
pub use local_agents::{BackgroundTarget, ExecSessionAction, LocalAgentEntry, LocalAgentKind, LocalAgentStatus};
pub use overlay::{
    ListOverlayRequest, ModalOverlayRequest, OverlayEvent, OverlayHotkey, OverlayHotkeyAction, OverlayHotkeyKey,
    OverlayRequest, OverlaySelectionChange, OverlaySubmission, WizardOverlayRequest,
};
pub use program_status::ProgramStatusWaitGuard;
pub use protocol::{
    ActivityState, EventCallback, EventDisposition, FocusChangeCallback, InlineCommand, InlineEvent,
    InlineEventCallback, InlineHandle, InlineMessageKind, InlineSession, PreviewCallback, SubmittedInput,
};
pub(crate) use protocol::{EventCallbackRef, deliver_event};
pub use selection::{
    InlineItemKind, InlineListItem, InlineListSearchConfig, InlineListSelection, OpenAIServiceTierChoice, RewindAction,
    SecurePromptConfig, WizardModalMode, WizardStep,
};
pub use style::{
    InlineHeaderBadge, InlineHeaderContext, InlineHeaderHighlight, InlineHeaderStatusBadge, InlineHeaderStatusTone,
    InlineLinkRange, InlineLinkTarget, InlineSegment, InlineStatus, InlineTextStyle, InlineTheme, InlineTone,
    InlineTranscriptLine,
};
pub use task_tracker::{TaskTrackerRow, TaskTrackerTone};
