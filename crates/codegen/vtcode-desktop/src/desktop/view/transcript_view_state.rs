//! Transcript view state: layout settling, conversation-search matches, the
//! per-render markdown style, focus, hover and keyboard row highlight, and
//! the transient search/deeplink flash. The transcript model itself stays on
//! the root view.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

pub(super) struct CommandOutputScroll {
    pub(super) handle: ScrollHandle,
    pub(super) focus: FocusHandle,
    pub(super) seen: Option<gpui_kit::SharedString>,
}

/// Retained per-view state owned by `DesktopView` as `transcript_view`; field
/// doc comments carry the invariants.
pub(crate) struct TranscriptViewState {
    /// Whether the transcript scroller has completed a layout pass. List
    /// readers (`logical_scroll_top`) are unsettled before the first layout,
    /// so overlay visibility must wait for it. Reset with the transcript.
    pub(super) transcript_layout_settled: bool,
    /// Snapshot of conversation-search matches for overlay cycling, seeded
    /// by search jumps and cleared on session switch or dismiss.
    pub(super) filter_matches: Option<FilterMatches>,
    /// Markdown style for transcript rows, rebuilt once per `render_transcript`
    /// call so visible rows clone instead of rebuilding it each. Rows are only
    /// reachable through `render_transcript`, so the field is always fresh
    /// where it is read; the fallback covers hypothetical direct row renders.
    pub(super) transcript_markdown_style: Option<TextViewStyle>,
    /// Tab stop for keyboard navigation of transcript rows.
    pub(super) transcript_focus: FocusHandle,
    /// Keyboard highlight for Up/Down transcript navigation (message id).
    /// Reveals the same row actions as hover; Esc leaves it as position memory.
    pub(super) keyboard_focused_message: Option<String>,
    /// Transient search/deeplink tint; the generation guards stale expiry (see `TranscriptFlash`).
    pub(super) transcript_flash: Option<TranscriptFlash>,
    pub(super) transcript_flash_generation: u64,
    /// Message id under the pointer; reveals its row actions. Cleared on
    /// session switch.
    pub(super) hovered_message: Option<String>,
    pub(super) command_output_scrolls: HashMap<String, CommandOutputScroll>,
    /// Redraws once a throttled Markdown parse is due.
    pub(super) deferred_prepare: Option<Task<()>>,
}

impl TranscriptViewState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            transcript_layout_settled: false,
            filter_matches: None,
            transcript_markdown_style: None,
            transcript_focus: cx.focus_handle().tab_stop(true),
            keyboard_focused_message: None,
            transcript_flash: None,
            transcript_flash_generation: 0,
            hovered_message: None,
            command_output_scrolls: HashMap::new(),
            deferred_prepare: None,
        }
    }
}
