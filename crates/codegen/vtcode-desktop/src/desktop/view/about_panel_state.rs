//! About panel state: the About dialog, the bundled license viewer, and the
//! changelog sheet, each with its focus and return-focus handles.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `about_panel`; field
/// doc comments carry the invariants.
pub(crate) struct AboutPanelState {
    pub(super) about_open: bool,
    pub(super) about_focus: FocusHandle,
    pub(super) license_viewer: Option<licenses::LicenseViewerState>,
    pub(super) license_viewer_focus: FocusHandle,
    pub(super) license_return_focus: Option<FocusHandle>,
    pub(super) license_open_task: Option<Task<()>>,
    pub(super) changelog_open: bool,
    pub(super) changelog_focus: FocusHandle,
    pub(super) changelog_return_focus: Option<FocusHandle>,
    pub(super) changelog_scroll: ScrollHandle,
}

impl AboutPanelState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            about_open: false,
            about_focus: cx.focus_handle(),
            license_viewer: None,
            license_viewer_focus: cx.focus_handle().tab_stop(true),
            license_return_focus: None,
            license_open_task: None,
            changelog_open: false,
            changelog_focus: cx.focus_handle(),
            changelog_return_focus: None,
            changelog_scroll: ScrollHandle::default(),
        }
    }
}
