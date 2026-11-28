//! Diagnostics panel state: the repairs offered by the last checkup, the
//! in-flight request flag, the expanded repair row, and the last notice.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `diagnostics_panel`;
/// field doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct DiagnosticsPanelState {
    /// Repairs from the last successful checkup (`None` before the first one).
    pub(super) diagnostics_repairs: Option<Vec<protocol::DiagnosticsRepair>>,
    /// A checkup or apply request is in flight; cleared by its response or
    /// by `interrupt_diagnostics` when the backend disconnects.
    pub(super) diagnostics_pending: bool,
    /// Repair id whose row is expanded; every new request collapses it.
    pub(super) diagnostics_expanded: Option<String>,
    /// Apply outcome or unreadable-response message; every new request clears it.
    pub(super) diagnostics_notice: Option<String>,
}
