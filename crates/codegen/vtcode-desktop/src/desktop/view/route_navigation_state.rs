//! Route navigation state: the panel route history.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `routes`; field
/// doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct RouteNavigationState {
    /// Panel route history; see [`RouteHistory`] for its cursor invariant.
    pub(super) route_history: RouteHistory,
}
