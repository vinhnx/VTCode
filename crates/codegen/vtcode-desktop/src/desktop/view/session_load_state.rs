//! Session load and paging state: the in-flight session request, load task and generation, earlier-history paging, and restored output paging.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `session_load`; field
/// doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct SessionLoadState {
    pub(super) session_request: Option<&'static str>,
    /// The thread on screen is still being opened in a service of its own.
    pub(super) opening: Option<thread_lanes::OpeningThread>,
    pub(super) session_load_task: Option<Task<()>>,
    pub(super) session_load_generation: u64,
    pub(super) history_start_index: usize,
    pub(super) history_has_earlier: bool,
    pub(super) history_page_request_id: Option<String>,
    pub(super) history_page_limit: usize,
    pub(super) history_page_task: Option<Task<()>>,
    pub(super) history_page_generation: u64,
    pub(super) history_page_loading: bool,
    pub(super) history_page_error: Option<String>,
    pub(super) restored_output_cursors: HashMap<String, SessionOutputCursor>,
    pub(super) restored_output_pages: HashMap<String, Vec<gpui_kit::SharedString>>,
    /// Transcript row to completed live tool-output spool identity.
    pub(super) live_output_spools: HashMap<String, String>,
    pub(super) output_page_pending: Option<PendingOutputPage>,
    pub(super) output_page_task: Option<Task<()>>,
    pub(super) output_page_error: Option<(String, String)>,
}
