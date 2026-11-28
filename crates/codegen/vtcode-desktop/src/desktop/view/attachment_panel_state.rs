//! Composer attachment state: staged attachments and thumbnails, the attachment picker overlay with its file tree and filter, and the load task.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `attachment_panel`; field
/// doc comments carry the invariants.
pub(crate) struct AttachmentPanelState {
    pub(super) attachments: Vec<protocol::TurnAttachment>,
    /// Decoded-ready thumbnails for image attachments, keyed by attach path.
    pub(super) attachment_thumbnails: HashMap<String, Arc<gpui_kit::Image>>,
    pub(super) attachments_picker_open: bool,
    pub(super) attachment_picker: Option<attachment_picker::AttachmentPickerState>,
    pub(super) attachment_picker_focus: FocusHandle,
    /// Tab stop for the picker's segmented source choice; Kit tabs are not
    /// focusable, so the wrapper owns focus and arrow-key navigation.
    pub(super) picker_tab_focus: FocusHandle,
    pub(super) picker_tree: Entity<TreeState>,
    pub(super) expanded_picker_directories: HashSet<String>,
    pub(super) _picker_tree_subscription: Subscription,
    pub(super) picker_filter_input: Entity<InputState>,
    pub(super) _picker_filter_subscription: Subscription,
    /// Ranked hit count for the current picker query (`None` in browse mode).
    pub(super) picker_search_hit_count: Option<usize>,
    pub(super) attachments_task: Option<Task<()>>,
}

impl AttachmentPanelState {
    pub(super) fn new(
        cx: &mut Context<DesktopView>,
        picker_tree: Entity<TreeState>,
        picker_tree_subscription: Subscription,
        picker_filter_input: Entity<InputState>,
        picker_filter_subscription: Subscription,
    ) -> Self {
        Self {
            attachments: Vec::new(),
            attachment_thumbnails: HashMap::new(),
            attachments_picker_open: false,
            attachment_picker: None,
            attachment_picker_focus: cx.focus_handle(),
            picker_tab_focus: cx.focus_handle().tab_stop(true),
            picker_tree,
            expanded_picker_directories: HashSet::new(),
            _picker_tree_subscription: picker_tree_subscription,
            picker_filter_input,
            _picker_filter_subscription: picker_filter_subscription,
            picker_search_hit_count: None,
            attachments_task: None,
        }
    }
}
