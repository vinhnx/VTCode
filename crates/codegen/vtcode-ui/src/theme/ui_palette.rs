//! Shared UI palette tokens derived from the CLI theme registry.
//!
//! [`builtin_theme_colors`] is the consumer API: the desktop app (and any
//! other UI consumer) renders these colors, which run through the same
//! accessible style pipeline as the TUI.

use anstyle::{Color, RgbColor};

/// Minimum canvas contrast for desktop-ready foreground text. Well above the
/// 7:1 `muted_text` target so a secondary tier stays distinct on raised fills;
/// reachable by every built-in palette, with a pure-neutral fallback where a
/// mid-gray background cannot get there.
pub(super) const TEXT_HEADROOM_RATIO: f32 = 12.0;

use crate::theme::color_math::{aa_muted_text, contrast_ratio, mix, relative_luminance};
use crate::theme::registry::theme_definition;
use crate::theme::types::ColorAccessibilityConfig;

/// Semantic palette colors for one theme, ready for RGB/HSLA consumers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiThemeColors {
    pub background: RgbColor,
    pub foreground: RgbColor,
    /// Brand accent: primary buttons, badges, focus rings.
    pub accent: RgbColor,
    /// Quieter companion accent for secondary highlights.
    pub secondary: RgbColor,
    pub danger: RgbColor,
    pub warning: RgbColor,
    info: RgbColor,
    pub success: RgbColor,
    /// Muted text that still clears the WCAG AA floor.
    muted: RgbColor,
}

/// Pack an RGB color as `0xRRGGBB`, the form GPUI/theme pickers consume.
pub const fn rgb_u32(color: RgbColor) -> u32 {
    (color.0 as u32) << 16 | (color.1 as u32) << 8 | color.2 as u32
}

/// Shared desktop-ready colors for any built-in CLI theme.
/// Uses the CLI registry and the same accessible text and semantic styles as the TUI.
pub fn builtin_theme_colors(theme_id: &str) -> Option<UiThemeColors> {
    let palette = &theme_definition(theme_id)?.palette;
    let styles = palette.build_styles_with_accessibility(&ColorAccessibilityConfig::default());
    let rgb = |color: Option<Color>, fallback: RgbColor| match color {
        Some(Color::Rgb(color)) => color,
        _ => fallback,
    };
    let original_foreground = rgb(Some(styles.foreground), palette.foreground);
    // Desktop text needs the same crisp, high-headroom reading as the Noir
    // palette on every theme. `muted_text` targets 7:1 on the raised popover
    // fill, so an original foreground sitting at ~7:1 on the canvas leaves no
    // room for a distinct muted tier and the whole page reads as one muddy
    // tone. Move toward the contrast-strongest neutral (black on light
    // backgrounds, white on dark) until the text clears TEXT_HEADROOM_RATIO
    // on its own background, keeping as much of the palette hue as that floor
    // allows. Themes whose background cannot reach the floor (e.g. mid-grays)
    // fall back to the pure neutral, the best contrast their ground permits.
    let black = RgbColor(0, 0, 0);
    let white = RgbColor(255, 255, 255);
    let target = if contrast_ratio(black, palette.background) > contrast_ratio(white, palette.background) {
        black
    } else {
        white
    };
    let foreground = (0..=100)
        .map(|step| mix(original_foreground, target, step as f32 / 100.0))
        .find(|color| contrast_ratio(*color, palette.background) >= TEXT_HEADROOM_RATIO)
        .unwrap_or(target);
    let accent = rgb(styles.mcp.get_fg_color(), foreground);
    Some(UiThemeColors {
        background: palette.background,
        foreground,
        accent,
        secondary: rgb(styles.secondary.get_fg_color(), foreground),
        danger: rgb(styles.error.get_fg_color(), foreground),
        warning: rgb(styles.warning.get_fg_color(), foreground),
        info: rgb(styles.info.get_fg_color(), foreground),
        success: if relative_luminance(palette.background) > 0.5 {
            RgbColor(0x23, 0x7a, 0x45)
        } else {
            RgbColor(0x63, 0xc7, 0x79)
        },
        muted: aa_muted_text(palette.background, foreground),
    })
}
