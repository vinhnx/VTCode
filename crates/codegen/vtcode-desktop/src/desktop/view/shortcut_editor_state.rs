//! Keyboard-shortcut editor state: staged bindings, search input, key capture, status message, and edit mode.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `shortcut_editor`; field
/// doc comments carry the invariants.
pub(crate) struct ShortcutEditorState {
    pub(super) shortcut_draft: std::collections::BTreeMap<String, String>,
    pub(super) shortcut_search_input: Entity<InputState>,
    pub(super) _shortcut_search_subscription: Subscription,
    pub(super) shortcut_capture: Option<shortcuts::CommandId>,
    pub(super) shortcut_capture_focus: FocusHandle,
    pub(super) shortcut_message: Option<String>,
    pub(super) shortcuts_editing: bool,
}

impl ShortcutEditorState {
    pub(super) fn new(
        shortcut_draft: std::collections::BTreeMap<String, String>,
        shortcut_search_input: Entity<InputState>,
        shortcut_search_subscription: Subscription,
        shortcut_capture_focus: FocusHandle,
    ) -> Self {
        Self {
            shortcut_draft,
            shortcut_search_input,
            _shortcut_search_subscription: shortcut_search_subscription,
            shortcut_capture: None,
            shortcut_capture_focus,
            shortcut_message: None,
            shortcuts_editing: false,
        }
    }
}
