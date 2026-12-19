//! Composer attachment state: staged attachments and thumbnails, and the load task.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `attachment_panel`; field
/// doc comments carry the invariants.
pub(crate) struct AttachmentPanelState {
    pub(super) attachments: Vec<protocol::TurnAttachment>,
    /// Decoded-ready thumbnails for image attachments, keyed by attach path.
    pub(super) attachment_thumbnails: HashMap<String, Arc<gpui_kit::Image>>,
    pub(super) attachments_picker_open: bool,
    pub(super) attachments_task: Option<Task<()>>,
}

impl AttachmentPanelState {
    pub(super) fn new(_cx: &mut Context<DesktopView>) -> Self {
        Self {
            attachments: Vec::new(),
            attachment_thumbnails: HashMap::new(),
            attachments_picker_open: false,
            attachments_task: None,
        }
    }
}
