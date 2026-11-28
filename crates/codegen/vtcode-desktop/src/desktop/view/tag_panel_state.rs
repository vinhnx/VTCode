//! Project-tag sidebar state: filter popover, section disclosure, tag search, the tag manager with per-project editor, rename, and delete confirmation.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `tag_panel`; field
/// doc comments carry the invariants.
pub(crate) struct TagPanelState {
    /// Project-tag filter state owned by the sidebar popover and manager.
    pub(super) tag_filter_open: bool,
    pub(super) tag_all_open: bool,
    pub(super) tag_section_expanded: bool,
    pub(super) _tag_search_subscription: Subscription,
    pub(super) tag_search: Entity<InputState>,
    pub(super) tag_manager_open: bool,
    pub(super) tag_manager_focus: FocusHandle,
    /// Workspace whose inline tag editor is expanded in the manager.
    pub(super) tag_project_editor: Option<String>,
    pub(super) _tag_project_subscription: Subscription,
    pub(super) tag_project_input: Entity<InputState>,
    /// Tag being renamed; its old name is replaced everywhere on save.
    pub(super) tag_rename_target: Option<String>,
    pub(super) _tag_rename_subscription: Subscription,
    pub(super) tag_rename_input: Entity<InputState>,
    /// Tag awaiting a destructive delete confirmation.
    pub(super) tag_delete_target: Option<String>,
    pub(super) tag_error: Option<String>,
}

impl TagPanelState {
    pub(super) fn new(
        cx: &mut Context<DesktopView>,
        tag_search_subscription: Subscription,
        tag_search: Entity<InputState>,
        tag_project_subscription: Subscription,
        tag_project_input: Entity<InputState>,
        tag_rename_subscription: Subscription,
        tag_rename_input: Entity<InputState>,
    ) -> Self {
        Self {
            tag_filter_open: false,
            tag_all_open: false,
            tag_section_expanded: true,
            _tag_search_subscription: tag_search_subscription,
            tag_search,
            tag_manager_open: false,
            tag_manager_focus: cx.focus_handle().tab_stop(true),
            tag_project_editor: None,
            _tag_project_subscription: tag_project_subscription,
            tag_project_input,
            tag_rename_target: None,
            _tag_rename_subscription: tag_rename_subscription,
            tag_rename_input,
            tag_delete_target: None,
            tag_error: None,
        }
    }
}
