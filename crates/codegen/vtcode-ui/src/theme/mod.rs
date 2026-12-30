#![allow(
    clippy::cast_sign_loss,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
//! Shared theme registry and runtime state for VT Code UI crates.

mod code_themes;
mod color_math;
pub(crate) use color_math::{contrast_ratio, readable_on, recede_toward_background, relative_luminance};
mod gpui_kit;
mod registry;
mod runtime;
mod scheme;
mod syntax;
#[cfg(test)]
mod tests;
mod types;
mod ui_palette;

pub use code_themes::{AUTO_CODE_THEME, CodeTheme, CodeThemeColors, code_theme, code_themes, default_code_theme};
pub use registry::{available_theme_suites, available_themes, theme_label, theme_suite_id, theme_suite_label};
pub use runtime::{
    active_styles, active_theme_id, active_theme_is_light, active_theme_label, banner_color, banner_style,
    clear_preview_theme, ensure_theme, get_minimum_contrast, has_preview_theme, is_bold_bright_mode,
    is_safe_colors_only, resolve_theme, set_active_theme, set_color_accessibility_config, set_preview_theme,
    style_contrast_ratio, validate_theme_contrast,
};
pub use scheme::{
    is_light_theme, suggest_theme_for_terminal, theme_for_terminal_scheme_change, theme_matches_terminal_scheme,
};
pub use syntax::get_syntax_theme_for_ui_theme;
pub use types::{
    ColorAccessibilityConfig, DEFAULT_THEME_ID, ThemeDefinition, ThemePalette, ThemeStyles, ThemeSuite,
    ThemeValidationResult,
};
pub use ui_palette::{
    UiAnsiSlots, UiThemeColors, builtin_theme_colors, gpui_kit_theme_colors, gpui_kit_theme_colors_all,
    gpui_kit_theme_label, is_gpui_kit_theme, rgb_u32,
};
