//! WebMCP bridge panel state: bridge status and pairing, the origin input, request flight state, and the inline notice.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `webmcp_panel`; field
/// doc comments carry the invariants.
pub(crate) struct WebmcpPanelState {
    pub(super) webmcp_status: Option<protocol::WebmcpBridgeStatus>,
    pub(super) webmcp_pairing: Option<protocol::WebmcpPairResult>,
    pub(super) webmcp_origin_input: Entity<TextareaState>,
    pub(super) webmcp_request_pending: Option<&'static str>,
    pub(super) webmcp_status_dirty: bool,
    pub(super) webmcp_notice: Option<webmcp::WebmcpNotice>,
}

impl WebmcpPanelState {
    pub(super) fn new(webmcp_origin_input: Entity<TextareaState>) -> Self {
        Self {
            webmcp_status: None,
            webmcp_pairing: None,
            webmcp_origin_input,
            webmcp_request_pending: None,
            webmcp_status_dirty: false,
            webmcp_notice: None,
        }
    }
}
