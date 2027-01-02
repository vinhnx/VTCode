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

#[derive(Clone, Debug, Default)]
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

/// An overlay drawn by the shared session state.
#[derive(Clone, Debug)]
pub(crate) enum OverlayRequest {
    Modal(ModalOverlayRequest),
    List(ListOverlayRequest),
    Wizard(WizardOverlayRequest),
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
