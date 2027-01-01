//! Thread list state: loaded sessions and paging, open tabs, keyboard highlight, and threads-panel/browser list focus and scroll.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Memoized fixed row sizes for virtualized session lists.
pub(super) struct FixedRowSizeCache {
    row_height_bits: u32,
    sizes: Rc<Vec<Size<Pixels>>>,
}

impl Default for FixedRowSizeCache {
    fn default() -> Self {
        Self { row_height_bits: 0, sizes: Rc::new(Vec::new()) }
    }
}

impl FixedRowSizeCache {
    pub(super) fn get(&mut self, row_count: usize, row_height: f32) -> Rc<Vec<Size<Pixels>>> {
        let row_height_bits = row_height.to_bits();
        if self.sizes.len() != row_count || self.row_height_bits != row_height_bits {
            self.sizes = Rc::new(vec![size(px(0.), px(row_height)); row_count]);
            self.row_height_bits = row_height_bits;
        }
        Rc::clone(&self.sizes)
    }
}

/// Retained per-view state owned by `DesktopView` as `session_list`; field
/// doc comments carry the invariants.
pub(crate) struct SessionListState {
    pub(super) sessions: Vec<SessionSummary>,
    /// Limit of the last `session/list` request.
    pub(super) session_list_limit: usize,
    /// Whether the last page filled exactly below the maximum, so older
    /// threads may exist beyond it. Set only where a page lands
    /// (`apply_session_list`, `prepare_workspace`); local creates/deletes
    /// shift loaded and total counts equally, so they preserve it.
    pub(super) session_list_has_older: bool,
    /// Whether any `session/list` page has landed for the current backend.
    /// Pending navigation must not judge session membership before this is
    /// set; reset beside `sessions` in `prepare_workspace`.
    pub(super) session_list_received: bool,
    /// Whether the last `session/list` request failed. Kept apart from
    /// [`Self::session_list_received`]: membership is still unknown, but
    /// nothing is in flight any more.
    pub(super) session_list_failed: bool,
    /// Open-thread tabs in first-open order; selection stays in
    /// `selected_session_id`. Tabs are window-local shortcuts — closing one
    /// never touches server-side session state.
    pub(super) open_tabs: Vec<String>,
    /// Tracked focus for the tab strip. Left/Right move the shared
    /// [`Self::keyboard_focused_session`] highlight in first-open order
    /// while this handle is focused.
    pub(super) tab_strip_focus: FocusHandle,
    /// Scroll handle for the tab strip. Folder tabs keep their natural
    /// width, so keyboard moves reveal the highlighted tab explicitly.
    pub(super) tab_strip_scroll: ScrollHandle,
    pub(super) session_focus: FocusHandle,
    /// Keyboard highlight for Up/Down threads-panel navigation (session id).
    /// Distinct from the loaded selection; Enter loads it, clicks anchor it.
    pub(super) keyboard_focused_session: Option<String>,
    pub(super) session_scroll: VirtualListScrollHandle,
    pub(super) session_row_sizes: FixedRowSizeCache,
    pub(super) browser_focus: FocusHandle,
    /// Tracked focus for the thread-browser session list. Arrows move the
    /// shared [`Self::keyboard_focused_session`] highlight in browser-row
    /// order while this handle is focused; `browser_focus` keeps the panel.
    pub(super) browser_list_focus: FocusHandle,
    pub(super) browser_scroll: VirtualListScrollHandle,
    pub(super) browser_row_sizes: FixedRowSizeCache,
}

impl SessionListState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            sessions: Vec::new(),
            session_list_limit: SESSION_LIST_PAGE_SIZE,
            session_list_has_older: false,
            session_list_received: false,
            session_list_failed: false,
            open_tabs: Vec::new(),
            tab_strip_focus: cx.focus_handle().tab_stop(true),
            tab_strip_scroll: ScrollHandle::default(),
            session_focus: cx.focus_handle().tab_stop(true),
            keyboard_focused_session: None,
            session_scroll: VirtualListScrollHandle::new(),
            session_row_sizes: FixedRowSizeCache::default(),
            browser_focus: cx.focus_handle().tab_stop(true),
            browser_list_focus: cx.focus_handle().tab_stop(true),
            browser_scroll: VirtualListScrollHandle::new(),
            browser_row_sizes: FixedRowSizeCache::default(),
        }
    }
}
