//! Embedded-terminal preferences: panel geometry, ANSI palette, font
//! family/size, and the macOS smoothing write. Split from `preferences.rs`
//! to hold the 1000-line ceiling.

use gpui_kit::SharedString;
use gpui_kit::component::IndexPath;
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{SearchableVec, SelectState};
use gpui_kit::{App, Context, Window};
#[cfg(not(test))]
use objc2::ffi::NSInteger;
#[cfg(not(test))]
use objc2_foundation::{NSString, NSUserDefaults};

use super::Preferences;

/// Smallest terminal panel height.
pub(crate) const MIN_TERMINAL_PANEL_HEIGHT: f32 = 72.0;
/// Largest terminal panel height, so the panel cannot swallow the workspace.
pub(crate) const MAX_TERMINAL_PANEL_HEIGHT: f32 = 600.0;
const DEFAULT_TERMINAL_PANEL_HEIGHT: f32 = 240.0;
/// Narrowest side-docked panel that still fits a useful grid.
pub(crate) const MIN_TERMINAL_PANEL_WIDTH: f32 = 240.0;
/// Widest side-docked panel, so it cannot swallow the workspace.
pub(crate) const MAX_TERMINAL_PANEL_WIDTH: f32 = 640.0;
const DEFAULT_TERMINAL_PANEL_WIDTH: f32 = 360.0;

/// Smallest legible terminal font size.
pub(crate) const MIN_TERMINAL_FONT_SIZE: u8 = 11;
/// Keeps the terminal grid useful without swallowing the panel.
pub(crate) const MAX_TERMINAL_FONT_SIZE: u8 = 32;
/// Dedicated default: one step above the 14px Code font so embedded text
/// is readable without forcing the rest of the app to grow.
pub(crate) const DEFAULT_TERMINAL_FONT_SIZE: u8 = 16;

/// CoreGraphics reads this preference once, before the first glyph paints.
#[cfg(not(test))]
const FONT_SMOOTHING_KEY: &str = "AppleFontSmoothing";

/// Value written to `AppleFontSmoothing`. Smoothing is on by default so the
/// settings switch always matches what CoreGraphics actually renders — leaving
/// it unset would show "on" while a system-level `0` disables dilation.
pub(super) fn font_smoothing_level(preferences: &Preferences) -> u8 {
    if preferences.font_smoothing.unwrap_or(true) {
        2
    } else {
        0
    }
}

/// Apply the startup smoothing preference before GPUI's font system reads it.
/// GPUI caches the value in a `OnceLock`, so toggling later needs a restart.
#[cfg(not(test))]
pub(crate) fn apply_font_smoothing(preferences: &Preferences) {
    let defaults = NSUserDefaults::standardUserDefaults();
    defaults
        .setInteger_forKey(NSInteger::from(font_smoothing_level(preferences)), &NSString::from_str(FONT_SMOOTHING_KEY));
    let _ = defaults.synchronize();
}

/// Headless tests must never rewrite the host's macOS preferences.
#[cfg(test)]
pub(crate) fn apply_font_smoothing(_: &Preferences) {}

/// Which ANSI palette the embedded terminal renders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum TerminalAnsiTheme {
    /// Follow the desktop theme mode.
    Auto,
    /// Always the dark ANSI table.
    Dark,
    /// Always the light ANSI table.
    Light,
    /// Always the fixed Ciapre colorscheme.
    #[default]
    Ciapre,
    /// Always the fixed Latte colorscheme.
    Latte,
}

impl TerminalAnsiTheme {
    pub(crate) const ALL: [Self; 5] = [Self::Auto, Self::Dark, Self::Light, Self::Ciapre, Self::Latte];

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Ciapre => "ciapre",
            Self::Latte => "latte",
        }
    }

    /// Display label for the settings picker. Dark/Light reuse the
    /// appearance keys; the rest need terminal-specific copy.
    pub(crate) fn label(self) -> String {
        match self {
            Self::Auto => rust_i18n::t!("app.settings.appearance.terminal_colors_auto"),
            Self::Dark => rust_i18n::t!("app.settings.appearance.dark"),
            Self::Light => rust_i18n::t!("app.settings.appearance.light"),
            Self::Ciapre => rust_i18n::t!("app.settings.appearance.terminal_colors_ciapre"),
            Self::Latte => rust_i18n::t!("app.settings.appearance.terminal_colors_latte"),
        }
        .to_string()
    }

    /// Parse a saved id. Missing or unknown values fall back to the
    /// default Ciapre scheme; default cells still track the active theme
    /// chrome, so even a corrupt preference leaves readable text.
    pub(crate) fn from_saved(value: Option<&str>) -> Self {
        let Some(id) = value.map(str::trim) else {
            return Self::default();
        };
        Self::ALL
            .into_iter()
            .find(|mode| mode.id().eq_ignore_ascii_case(id))
            .unwrap_or_default()
    }
}

/// Where the embedded terminal panel docks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum TerminalPosition {
    /// Below the content (the classic bottom panel).
    #[default]
    Bottom,
    /// Full-height strip left of the content.
    Left,
    /// Full-height strip right of the content.
    Right,
}

impl TerminalPosition {
    pub(crate) const ALL: [Self; 3] = [Self::Bottom, Self::Left, Self::Right];

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Bottom => rust_i18n::t!("app.settings.appearance.terminal_position_bottom"),
            Self::Left => rust_i18n::t!("app.settings.appearance.terminal_position_left"),
            Self::Right => rust_i18n::t!("app.settings.appearance.terminal_position_right"),
        }
        .to_string()
    }

    /// Parse a saved id. Missing or unknown values fall back to Bottom so a
    /// corrupt preference never strands the panel off-screen.
    pub(crate) fn from_saved(value: Option<&str>) -> Self {
        let Some(id) = value.map(str::trim) else {
            return Self::default();
        };
        Self::ALL
            .into_iter()
            .find(|mode| mode.id().eq_ignore_ascii_case(id))
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TerminalPositionOption(TerminalPosition);

impl TerminalPositionOption {
    pub(crate) fn for_positions() -> SearchableVec<Self> {
        SearchableVec::new(TerminalPosition::ALL.map(Self).to_vec())
    }

    pub(crate) fn selected_index(position: TerminalPosition) -> Option<IndexPath> {
        TerminalPosition::ALL
            .iter()
            .position(|option| *option == position)
            .map(IndexPath::new)
    }

    /// Ready-to-mount dropdown state. Three fixed options need no search.
    pub(crate) fn select_state(
        selected: TerminalPosition,
        window: &mut Window,
        cx: &mut Context<TerminalPositionSelectState>,
    ) -> TerminalPositionSelectState {
        SelectState::new(Self::for_positions(), Self::selected_index(selected), window, cx).searchable(false)
    }
}

impl SearchableListItem for TerminalPositionOption {
    type Value = TerminalPosition;

    fn title(&self) -> SharedString {
        self.0.label().into()
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl gpui_kit::IntoElement {
        super::super::accessible_select_option("terminal-position-option", self.0.id(), self.title())
    }

    fn value(&self) -> &Self::Value {
        &self.0
    }

    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        self.0.label().to_lowercase().contains(&query) || self.0.id().contains(&query)
    }
}

pub(crate) type TerminalPositionSelectState = SelectState<SearchableVec<TerminalPositionOption>>;

fn clamp_terminal_height(height: f32) -> f32 {
    height.clamp(MIN_TERMINAL_PANEL_HEIGHT, MAX_TERMINAL_PANEL_HEIGHT)
}

fn clamp_terminal_width(width: f32) -> f32 {
    width.clamp(MIN_TERMINAL_PANEL_WIDTH, MAX_TERMINAL_PANEL_WIDTH)
}

impl Preferences {
    pub(crate) fn terminal_panel_height(&self) -> f32 {
        clamp_terminal_height(self.terminal_panel_height.unwrap_or(DEFAULT_TERMINAL_PANEL_HEIGHT))
    }

    pub(crate) fn set_terminal_panel_height(&mut self, height: f32) {
        self.terminal_panel_height = Some(clamp_terminal_height(height));
    }

    pub(crate) fn terminal_ansi_theme(&self) -> TerminalAnsiTheme {
        TerminalAnsiTheme::from_saved(self.terminal_ansi_theme.as_deref())
    }

    pub(crate) fn set_terminal_ansi_theme(&mut self, theme: TerminalAnsiTheme) {
        self.terminal_ansi_theme = Some(theme.id().to_owned());
    }

    pub(crate) fn terminal_position(&self) -> TerminalPosition {
        TerminalPosition::from_saved(self.terminal_position.as_deref())
    }

    pub(crate) fn set_terminal_position(&mut self, position: TerminalPosition) {
        self.terminal_position = Some(position.id().to_owned());
    }

    pub(crate) fn terminal_panel_width(&self) -> f32 {
        clamp_terminal_width(self.terminal_panel_width.unwrap_or(DEFAULT_TERMINAL_PANEL_WIDTH))
    }

    pub(crate) fn set_terminal_panel_width(&mut self, width: f32) {
        self.terminal_panel_width = Some(clamp_terminal_width(width));
    }

    pub(crate) fn terminal_font_size(&self) -> u8 {
        self.terminal_font_size
            .unwrap_or(DEFAULT_TERMINAL_FONT_SIZE)
            .clamp(MIN_TERMINAL_FONT_SIZE, MAX_TERMINAL_FONT_SIZE)
    }

    pub(crate) fn set_terminal_font_size(&mut self, size: u8) {
        self.terminal_font_size = Some(size.clamp(MIN_TERMINAL_FONT_SIZE, MAX_TERMINAL_FONT_SIZE));
    }

    pub(crate) fn terminal_font_family(&self) -> Option<&str> {
        self.terminal_font_family.as_deref()
    }

    pub(crate) fn set_terminal_font_family(&mut self, family: Option<String>) {
        self.terminal_font_family = family;
    }

    /// `None` means the on default; only `Some(false)` writes a disable.
    pub(crate) fn font_smoothing(&self) -> Option<bool> {
        self.font_smoothing
    }

    pub(crate) fn set_font_smoothing(&mut self, enabled: bool) {
        self.font_smoothing = Some(enabled);
    }
}
