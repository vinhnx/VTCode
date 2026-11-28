//! Transcript resource previews: in-flight reads, fetched bodies, and errors for MCP app resources and computer-use previews.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `resource_previews`; field
/// doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct ResourcePreviewState {
    pub(super) mcp_app_pending: HashMap<String, PendingMcpAppRead>,
    pub(super) mcp_app_bodies: HashMap<McpAppBodyKey, McpAppReadResult>,
    pub(super) mcp_app_errors: HashMap<McpAppBodyKey, gpui_kit::SharedString>,
    pub(super) computer_preview_pending: HashMap<String, PendingComputerPreviewRead>,
    pub(super) computer_preview_bodies: HashMap<ComputerPreviewBodyKey, ComputerPreviewBody>,
    pub(super) computer_preview_errors: HashMap<ComputerPreviewBodyKey, gpui_kit::SharedString>,
    pub(super) computer_preview_expired: HashSet<ComputerPreviewBodyKey>,
}
