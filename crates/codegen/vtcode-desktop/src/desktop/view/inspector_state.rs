//! Inspector pane state: open/tab/focus, Changes, Output, Activity, and Tasks
//! list state, plus the memoized Activity and Output projections.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `inspector`; field
/// doc comments carry the invariants.
pub(crate) struct InspectorState {
    pub(super) inspector_resize_focus: FocusHandle,
    pub(super) inspector_open: bool,
    pub(super) inspector_tab: InspectorTab,
    pub(super) inspector_focus: FocusHandle,
    pub(super) inspector_tabs_scroll: ScrollHandle,
    pub(super) changes: ChangesProjection,
    pub(super) selected_change: Option<String>,
    pub(super) selected_change_source: Option<String>,
    /// Kind filter for the Changes list; `None` shows every file.
    pub(super) change_kind_filter: Option<DiffFileKind>,
    pub(super) change_viewer: Option<Entity<DiffState>>,
    pub(super) change_viewer_dirty: bool,
    pub(super) change_list_scroll: VirtualListScrollHandle,
    pub(super) change_row_sizes: FixedRowSizeCache,
    pub(super) output_scroll: ScrollHandle,
    pub(super) output_filter_input: Entity<InputState>,
    pub(super) _output_filter_subscription: Subscription,
    /// Last rendered Output tail; bounded tails can change without growing.
    pub(super) output_tail_seen: Option<gpui_kit::SharedString>,
    /// Selected output id at the last Output tab render; a change resets the
    /// scroll offset to the top because a new capture is a new document.
    pub(super) output_follow_selection: Option<String>,
    pub(super) activity_scroll: VirtualListScrollHandle,
    /// Status filter for the Activity tab; `None` shows every row.
    pub(super) activity_filter: Option<ActivityState>,
    /// Filter value at the last Activity render; a change resets the list to
    /// the top because a filtered list is a new document.
    pub(super) activity_follow_filter: Option<ActivityState>,
    /// Head row id at the last Activity render; a change means new entries
    /// arrived at the top while the reader may have scrolled away.
    pub(super) activity_seen_head: Option<String>,
    /// Tracked focus for the Activity list. Arrows move
    /// [`Self::keyboard_focused_activity`] in visible-row order; row action
    /// buttons stay tab stops (transcript pattern — no Enter binding, so no
    /// focus/button ambiguity).
    pub(super) activity_focus: FocusHandle,
    /// Keyboard highlight over Activity rows (row id). Navigation and
    /// screen-reader position only; actions stay on the row buttons.
    pub(super) keyboard_focused_activity: Option<String>,
    pub(super) activity_row_sizes: FixedRowSizeCache,
    /// Scroll position for the Tasks checklist virtual list; retained here so
    /// it survives re-renders and can be reset on session switch.
    pub(super) tasks_scroll: VirtualListScrollHandle,
    pub(super) tasks_row_sizes: FixedRowSizeCache,
    /// Memoized Activity projection, keyed by transcript and restored-activity
    /// revisions.
    pub(super) activity_projection_cache: Option<inspector::ActivityProjectionCache>,
    /// Memoized Output tab view for the current selection.
    pub(super) output_view_cache: Option<inspector::OutputViewCache>,
    /// Historical capture pinned in the Output tab; `None` follows the newest
    /// command or tool output.
    pub(super) selected_output_id: Option<String>,
    pub(super) output_viewer: Option<output_viewer::OutputViewer>,
    pub(super) output_viewer_trigger_focus: RefCell<HashMap<String, FocusHandle>>,
    /// Utilities sub-tab, the shared local-agents list, and the read-only
    /// child transcript viewer.
    pub(super) subagents: subagents::SubagentsState,
}

impl InspectorState {
    pub(super) fn new(
        cx: &mut Context<DesktopView>,
        output_filter_input: Entity<InputState>,
        output_filter_subscription: Subscription,
    ) -> Self {
        Self {
            inspector_resize_focus: cx.focus_handle().tab_stop(true),
            inspector_open: false,
            inspector_tab: InspectorTab::default(),
            inspector_focus: cx.focus_handle().tab_stop(true),
            inspector_tabs_scroll: ScrollHandle::default(),
            changes: ChangesProjection::default(),
            selected_change: None,
            selected_change_source: None,
            change_kind_filter: None,
            change_viewer: None,
            change_viewer_dirty: false,
            change_list_scroll: VirtualListScrollHandle::new(),
            change_row_sizes: FixedRowSizeCache::default(),
            output_scroll: ScrollHandle::default(),
            output_filter_input,
            _output_filter_subscription: output_filter_subscription,
            output_tail_seen: None,
            output_follow_selection: None,
            activity_scroll: VirtualListScrollHandle::new(),
            activity_filter: None,
            activity_follow_filter: None,
            activity_seen_head: None,
            activity_focus: cx.focus_handle().tab_stop(true),
            keyboard_focused_activity: None,
            activity_row_sizes: FixedRowSizeCache::default(),
            tasks_scroll: VirtualListScrollHandle::new(),
            tasks_row_sizes: FixedRowSizeCache::default(),
            activity_projection_cache: None,
            output_view_cache: None,
            selected_output_id: None,
            output_viewer: None,
            output_viewer_trigger_focus: RefCell::new(HashMap::new()),
            subagents: subagents::SubagentsState::default(),
        }
    }
}
