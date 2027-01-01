//! Theme picker state: the light and dark theme grids with their retained
//! scroll handles, and the custom-theme editor.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `theme_picker`. Every
/// field is built by bootstrap (the grids share the scroll handles and the
/// editor needs the window), so it is constructed with a struct literal.
pub(crate) struct ThemePickerState {
    /// One retained scroll position per theme mode, shared with the grid views.
    pub(super) theme_scroll_light: VirtualListScrollHandle,
    pub(super) theme_scroll_dark: VirtualListScrollHandle,
    /// Virtualized theme rows live in child views (`ThemeGrid`), each with a
    /// weak back-reference to avoid an entity cycle. GPUI dirties ancestors on
    /// a child notify, so this is a structural boundary rather than a true
    /// repaint scope. The handles above stay here for chevrons and tests.
    pub(super) theme_grid_light: Entity<appearance_theme_picker::ThemeGrid>,
    pub(super) theme_grid_dark: Entity<appearance_theme_picker::ThemeGrid>,
    pub(super) theme_editor: appearance_themes::CustomThemeState,
}
