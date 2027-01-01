//! App update state: cached update status, check/install flight flags, live install progress, and release-notes banner visibility.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `app_update`; field
/// doc comments carry the invariants.
#[derive(Default)]
pub(crate) struct AppUpdateState {
    pub(super) update_status: Option<protocol::UpdateStatusSnapshot>,
    pub(super) update_request_pending: bool,
    /// Whether the in-flight `update/check` is an automatic release-notes
    /// backfill rather than a manual "Check for updates": its failures stay
    /// silent instead of painting the generic error banner.
    pub(super) update_backfill_in_flight: bool,
    /// Live install state, updated by `update/installProgress`. Kept beside
    /// the cached snapshot rather than inside it: progress is ephemeral and
    /// must survive a status refresh that carries no install field.
    pub(super) update_install_state: protocol::UpdateInstallState,
    pub(super) release_notes_banner_visible_now: bool,
    pub(super) dismissed_release_notes_version: Option<String>,
}
