//! Workspace selection state: the native folder dialog and in-app picker
//! popover, and the background canonicalization of the chosen folder.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `workspace_selection`; field
/// doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct WorkspaceSelectionState {
    /// A chosen folder is being canonicalized off the main thread.
    pub(super) workspace_selection_pending: bool,
    /// Background canonicalization of the chosen folder.
    pub(super) workspace_selection_task: Option<Task<()>>,
    /// The native folder dialog is open.
    pub(super) workspace_picker_open: bool,
    /// Awaits the native folder dialog's result.
    pub(super) workspace_picker_task: Option<Task<()>>,
    /// Which in-app workspace picker popover is open, if any. Only one surface
    /// may own it; the native folder dialog clears it before opening.
    pub(super) workspace_picker_popover: Option<WorkspacePickerSurface>,
}
