use std::path::PathBuf;

use super::diff::{DiffHunk, DiffPreviewMode, TrustMode};
use crate::tui::core_tui::types::{
    InlineListItem, InlineListSearchConfig, InlineListSelection, InlineStatus, SecurePromptConfig, WizardModalMode,
    WizardStep,
};
use vtcode_commons::ui_protocol::TaskItemStatus;

#[derive(Clone, Debug)]
pub struct ModalOverlayRequest {
    pub(crate) title: String,
    pub(crate) lines: Vec<String>,
    pub(crate) secure_prompt: Option<SecurePromptConfig>,
    pub(crate) is_help_modal: bool,
}

#[derive(Clone, Debug)]
pub struct ListOverlayRequest {
    pub title: String,
    pub lines: Vec<String>,
    pub footer_hint: Option<String>,
    pub items: Vec<InlineListItem>,
    pub selected: Option<InlineListSelection>,
    pub search: Option<InlineListSearchConfig>,
    pub hotkeys: Vec<TransientHotkey>,
    /// Latest apply/save feedback rendered as a toned status strip.
    pub status: Option<InlineStatus>,
    /// Full plan markdown for non-terminal hosts. The TUI renders `lines`
    /// plus transcript content and ignores this; `None` for non-plan lists.
    pub plan_markdown: Option<String>,
}

#[derive(Clone, Debug)]
pub struct WizardOverlayRequest {
    pub title: String,
    pub steps: Vec<WizardStep>,
    pub current_step: usize,
    pub search: Option<InlineListSearchConfig>,
    pub mode: WizardModalMode,
}

#[derive(Clone, Debug)]
pub struct DiffOverlayRequest {
    pub file_path: String,
    pub before: String,
    pub after: String,
    pub hunks: Vec<DiffHunk>,
    pub current_hunk: usize,
    pub mode: DiffPreviewMode,
    /// Retained unified preview for completed-edit review expand. When set,
    /// the overlay builds its document from this content instead of
    /// recomputing `before`/`after`.
    pub unified: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FilePaletteTransientRequest {
    pub(crate) dir_lister: crate::tui::core_tui::app::session::file_palette::DirLister,
    pub(crate) workspace: PathBuf,
    pub(crate) visible: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentPaletteItem {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AgentPaletteTransientRequest {
    pub(crate) agents: Vec<AgentPaletteItem>,
    pub(crate) visible: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskPanelMetadata {
    pub title: String,
    pub completed: usize,
    pub total: usize,
}

#[derive(Clone, Debug)]
pub struct TaskPanelTransientRequest {
    pub(crate) lines: Vec<String>,
    pub(crate) statuses: Vec<TaskItemStatus>,
    pub(crate) current: Option<usize>,
    pub(crate) visible: Option<bool>,
    pub(crate) metadata: Option<TaskPanelMetadata>,
}

#[derive(Clone, Debug)]
pub struct LocalAgentsTransientRequest {
    pub(crate) visible: Option<bool>,
}

#[derive(Clone, Debug)]
pub enum TransientRequest {
    Modal(ModalOverlayRequest),
    List(ListOverlayRequest),
    Wizard(WizardOverlayRequest),
    Diff(DiffOverlayRequest),
    FilePalette(FilePaletteTransientRequest),
    AgentPalette(AgentPaletteTransientRequest),
    HistoryPicker,
    SlashPalette,
    TaskPanel(TaskPanelTransientRequest),
    LocalAgents(LocalAgentsTransientRequest),
    /// Show the goal panel, or hide it when it is showing.
    ToggleGoalPanel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransientHotkey {
    pub key: TransientHotkeyKey,
    pub action: TransientHotkeyAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransientHotkeyKey {
    CtrlChar(char),
    Char(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransientHotkeyAction {
    LaunchEditor,
    OpenSourceThread,
    ReloadSubagentInspector,
    GracefulStopSubagent,
    ForceCancelSubagent,
    FocusJobOutput,
    InterruptJob,
    PreviewJobSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransientEvent {
    SelectionChanged(TransientSelectionChange),
    Submitted(TransientSubmission),
    Cancelled,
}

impl From<crate::tui::core_tui::types::OverlayEvent> for TransientEvent {
    fn from(value: crate::tui::core_tui::types::OverlayEvent) -> Self {
        match value {
            crate::tui::core_tui::types::OverlayEvent::SelectionChanged(change) => {
                Self::SelectionChanged(change.into())
            }
            crate::tui::core_tui::types::OverlayEvent::Submitted(submission) => Self::Submitted(submission.into()),
            crate::tui::core_tui::types::OverlayEvent::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransientSelectionChange {
    List(InlineListSelection),
    DiffTrustMode { mode: TrustMode },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransientSubmission {
    Selection(InlineListSelection),
    Wizard(Vec<InlineListSelection>),
    DiffApply,
    DiffReject,
    DiffProceed,
    DiffReload,
    DiffAbort,
    Hotkey(TransientHotkeyAction),
}

impl From<TransientHotkeyKey> for crate::tui::core_tui::types::OverlayHotkeyKey {
    fn from(value: TransientHotkeyKey) -> Self {
        match value {
            TransientHotkeyKey::CtrlChar(ch) => Self::CtrlChar(ch),
            TransientHotkeyKey::Char(ch) => Self::Char(ch),
        }
    }
}

impl From<TransientHotkeyAction> for crate::tui::core_tui::types::OverlayHotkeyAction {
    fn from(value: TransientHotkeyAction) -> Self {
        match value {
            TransientHotkeyAction::LaunchEditor => Self::LaunchEditor,
            TransientHotkeyAction::OpenSourceThread => Self::OpenSourceThread,
            TransientHotkeyAction::ReloadSubagentInspector => Self::ReloadSubagentInspector,
            TransientHotkeyAction::GracefulStopSubagent => Self::GracefulStopSubagent,
            TransientHotkeyAction::ForceCancelSubagent => Self::ForceCancelSubagent,
            TransientHotkeyAction::FocusJobOutput => Self::FocusJobOutput,
            TransientHotkeyAction::InterruptJob => Self::InterruptJob,
            TransientHotkeyAction::PreviewJobSnapshot => Self::PreviewJobSnapshot,
        }
    }
}

impl From<crate::tui::core_tui::types::OverlayHotkeyAction> for TransientHotkeyAction {
    fn from(value: crate::tui::core_tui::types::OverlayHotkeyAction) -> Self {
        match value {
            crate::tui::core_tui::types::OverlayHotkeyAction::LaunchEditor => Self::LaunchEditor,
            crate::tui::core_tui::types::OverlayHotkeyAction::OpenSourceThread => Self::OpenSourceThread,
            crate::tui::core_tui::types::OverlayHotkeyAction::ReloadSubagentInspector => Self::ReloadSubagentInspector,
            crate::tui::core_tui::types::OverlayHotkeyAction::GracefulStopSubagent => Self::GracefulStopSubagent,
            crate::tui::core_tui::types::OverlayHotkeyAction::ForceCancelSubagent => Self::ForceCancelSubagent,
            crate::tui::core_tui::types::OverlayHotkeyAction::FocusJobOutput => Self::FocusJobOutput,
            crate::tui::core_tui::types::OverlayHotkeyAction::InterruptJob => Self::InterruptJob,
            crate::tui::core_tui::types::OverlayHotkeyAction::PreviewJobSnapshot => Self::PreviewJobSnapshot,
        }
    }
}

impl From<crate::tui::core_tui::types::OverlaySelectionChange> for TransientSelectionChange {
    fn from(value: crate::tui::core_tui::types::OverlaySelectionChange) -> Self {
        match value {
            crate::tui::core_tui::types::OverlaySelectionChange::List(selection) => Self::List(selection),
        }
    }
}

impl From<crate::tui::core_tui::types::OverlaySubmission> for TransientSubmission {
    fn from(value: crate::tui::core_tui::types::OverlaySubmission) -> Self {
        match value {
            crate::tui::core_tui::types::OverlaySubmission::Selection(selection) => Self::Selection(selection),
            crate::tui::core_tui::types::OverlaySubmission::Wizard(selections) => Self::Wizard(selections),
            crate::tui::core_tui::types::OverlaySubmission::Hotkey(action) => Self::Hotkey(action.into()),
        }
    }
}

impl From<TransientHotkey> for crate::tui::core_tui::types::OverlayHotkey {
    fn from(value: TransientHotkey) -> Self {
        Self { key: value.key.into(), action: value.action.into() }
    }
}

impl From<ModalOverlayRequest> for crate::tui::core_tui::types::ModalOverlayRequest {
    fn from(value: ModalOverlayRequest) -> Self {
        Self {
            title: value.title,
            lines: value.lines,
            secure_prompt: value.secure_prompt,
            is_help_modal: value.is_help_modal,
        }
    }
}

impl From<ListOverlayRequest> for crate::tui::core_tui::types::ListOverlayRequest {
    fn from(value: ListOverlayRequest) -> Self {
        Self {
            title: value.title,
            lines: value.lines,
            footer_hint: value.footer_hint,
            items: value.items,
            selected: value.selected,
            search: value.search,
            hotkeys: value.hotkeys.into_iter().map(Into::into).collect(),
            status: value.status,
        }
    }
}

impl From<WizardOverlayRequest> for crate::tui::core_tui::types::WizardOverlayRequest {
    fn from(value: WizardOverlayRequest) -> Self {
        Self {
            title: value.title,
            steps: value.steps,
            current_step: value.current_step,
            search: value.search,
            mode: value.mode,
        }
    }
}
