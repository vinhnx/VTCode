//! Settings page state: the selected tab, the section fade between tabs,
//! the content and navigation scroll positions, and their focus stops.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `settings_page`; field
/// doc comments carry the invariants.
pub(crate) struct SettingsPageState {
    /// Fade between settings sections; reset whenever the Settings route is
    /// entered.
    pub(super) settings_motion: NavigationMotion<usize>,
    /// Scroll positions of the section content and the tab navigation list.
    pub(super) settings_scroll: ScrollHandle,
    pub(super) settings_nav_scroll: ScrollHandle,
    /// Focus for the settings content; also the return target when the CLI
    /// config editor closes.
    pub(super) settings_focus: FocusHandle,
    /// Tab stop for the settings navigation list.
    pub(super) settings_navigation_focus: FocusHandle,
    /// Selected settings section.
    pub(super) settings_tab: settings::SettingsTab,
}

impl SettingsPageState {
    pub(super) fn new(cx: &mut Context<DesktopView>) -> Self {
        Self {
            settings_motion: NavigationMotion::default(),
            settings_scroll: ScrollHandle::default(),
            settings_nav_scroll: ScrollHandle::default(),
            settings_focus: cx.focus_handle().tab_stop(true),
            settings_navigation_focus: cx.focus_handle().tab_stop(true),
            settings_tab: settings::SettingsTab::Appearance,
        }
    }
}
