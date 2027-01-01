//! Workspace trust state: the full-auto consent dialog, write flight, first-open prompt dedupe, wizard override, and trusted-folder list expansion.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `trust_panel`; field
/// doc comments carry the invariants.
pub(crate) struct TrustPanelState {
    /// Pending full-auto trust consent, plus the focus handle for its dialog.
    pub(super) workspace_trust_confirm: Option<WorkspaceTrustConfirmState>,
    pub(super) workspace_trust_focus: FocusHandle,
    /// A trust write is in flight; trust actions stay disabled until it lands.
    pub(super) workspace_trust_pending: bool,
    /// Workspace key already offered the first-open trust prompt this session.
    pub(super) workspace_trust_prompted_for: Option<String>,
    /// `Manage` forces the wizard open even when it was previously dismissed.
    pub(super) workspace_trust_wizard_forced: bool,
    /// Whether the trusted-folders list shows every row.
    pub(super) workspace_trust_entries_expanded: bool,
}

impl TrustPanelState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            workspace_trust_confirm: None,
            workspace_trust_focus: cx.focus_handle(),
            workspace_trust_pending: false,
            workspace_trust_prompted_for: None,
            workspace_trust_wizard_forced: false,
            workspace_trust_entries_expanded: false,
        }
    }
}
