//! Review screen state: the open workspace review (its request and diff
//! state), the screen's focus stop, and its scroll position.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `review_screen`; field
/// doc comments carry the invariants.
pub(crate) struct ReviewScreenState {
    /// Open workspace review; `None` while the Review route is closed.
    pub(super) workspace_review: Option<WorkspaceReviewState>,
    /// Tab stop for the review screen.
    pub(super) review_focus: FocusHandle,
    /// Scroll position of the review screen.
    pub(super) review_scroll: ScrollHandle,
}

impl ReviewScreenState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            workspace_review: None,
            review_focus: cx.focus_handle().tab_stop(true),
            review_scroll: ScrollHandle::default(),
        }
    }
}
