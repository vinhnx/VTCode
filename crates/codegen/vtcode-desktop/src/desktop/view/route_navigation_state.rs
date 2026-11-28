//! Route navigation state: the panel route history and the fades that play
//! when the route, the visible conversation, or the inspector tab changes.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `routes`; field
/// doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct RouteNavigationState {
    /// Panel route history; see [`RouteHistory`] for its cursor invariant.
    pub(super) route_history: RouteHistory,
    /// Fade for the visible route.
    pub(super) route_motion: NavigationMotion<Route>,
    /// Fade keyed by the visible conversation and whether it is empty.
    pub(super) chat_motion: NavigationMotion<(Option<String>, bool)>,
    /// Fade for the inspector tab; reset when the inspector hides or the
    /// route changes.
    pub(super) inspector_motion: NavigationMotion<InspectorTab>,
}
