//! Diff theme configuration and color palettes
//!
//! Uses subtle red/green tints for diff line backgrounds.

use std::sync::atomic::{AtomicBool, Ordering};

use anstyle::{AnsiColor, Color};

use crate::ansi_capabilities::{ColorScheme, detect_color_scheme};
use crate::color_policy::color_output_enabled;
use crate::color256_theme::rgb_to_ansi256_for_theme;

/// Selectable diff palette (`ui.diff_palette`). The default is
/// terminal-adaptive red/green.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum DiffPalette {
    /// Green additions and red deletions (default).
    #[default]
    Default,
    /// Blue additions and red deletions. Light themes keep the default colors.
    ColorblindDark,
}

/// Environment variable that overrides `ui.diff_palette`.
pub const DIFF_PALETTE_ENV: &str = "VTCODE_DIFF_PALETTE";

/// Whether the configured palette is [`DiffPalette::ColorblindDark`].
static COLORBLIND_DARK_CONFIGURED: AtomicBool = AtomicBool::new(false);

/// Apply the configured `ui.diff_palette`. [`DIFF_PALETTE_ENV`] still wins.
pub fn set_diff_palette(palette: DiffPalette) {
    COLORBLIND_DARK_CONFIGURED.store(palette == DiffPalette::ColorblindDark, Ordering::Relaxed);
}

/// The palette set by [`set_diff_palette`], ignoring the environment.
pub fn configured_diff_palette() -> DiffPalette {
    if COLORBLIND_DARK_CONFIGURED.load(Ordering::Relaxed) {
        DiffPalette::ColorblindDark
    } else {
        DiffPalette::Default
    }
}

impl DiffPalette {
    /// Parse a palette name; `None` for a missing or unknown value.
    pub fn from_env_value(value: Option<&str>) -> Option<Self> {
        match value?.trim().to_ascii_lowercase().as_str() {
            "default" => Some(Self::Default),
            "colorblind-dark" => Some(Self::ColorblindDark),
            _ => None,
        }
    }

    /// The palette chosen by [`DIFF_PALETTE_ENV`], if it names one.
    pub fn env_override() -> Option<Self> {
        Self::from_env_value(std::env::var(DIFF_PALETTE_ENV).ok().as_deref())
    }

    /// The palette to paint with: the environment, then the configured value.
    pub fn detect() -> Self {
        Self::env_override().unwrap_or_else(configured_diff_palette)
    }

    /// Whether this palette replaces the default colors on `theme`.
    pub fn is_colorblind_on(self, theme: DiffTheme) -> bool {
        self == Self::ColorblindDark && !theme.is_light()
    }
}

#[cfg(test)]
mod diff_palette_tests {
    use anstyle::{AnsiColor, Color, RgbColor};

    use super::{
        DiffColorLevel, DiffPalette, DiffTheme, PaletteColor, configured_diff_palette, diff_add_bg_with_palette,
        diff_add_fg_with_palette, diff_add_word_bg_with_palette, diff_del_bg_with_palette, diff_del_fg_with_palette,
        diff_del_word_bg_with_palette, repaint_diff_bg, repaint_diff_fg, set_diff_palette,
    };

    #[test]
    fn palette_names_parse_and_unknown_values_leave_the_choice_to_the_config() {
        assert_eq!(DiffPalette::from_env_value(None), None);
        assert_eq!(DiffPalette::from_env_value(Some("auto")), None);
        assert_eq!(DiffPalette::from_env_value(Some("default")), Some(DiffPalette::Default));
        assert_eq!(DiffPalette::from_env_value(Some(" COLORBLIND-DARK ")), Some(DiffPalette::ColorblindDark));
    }

    #[test]
    #[serial_test::serial(diff_palette)]
    fn environment_overrides_the_configured_palette() {
        set_diff_palette(DiffPalette::ColorblindDark);
        let configured = DiffPalette::detect();
        let env = crate::env_lock::lock();
        env.set_var(super::DIFF_PALETTE_ENV, "default");
        let overridden = DiffPalette::detect();
        drop(env);
        let still_configured = configured_diff_palette();
        set_diff_palette(DiffPalette::Default);

        assert_eq!(configured, DiffPalette::ColorblindDark);
        assert_eq!(overridden, DiffPalette::Default);
        assert_eq!(still_configured, DiffPalette::ColorblindDark);
    }

    #[test]
    fn repainting_swaps_every_role_both_ways_and_leaves_other_colors() {
        let backgrounds: [PaletteColor; 4] = [
            diff_add_bg_with_palette,
            diff_del_bg_with_palette,
            diff_add_word_bg_with_palette,
            diff_del_word_bg_with_palette,
        ];
        let markers: [PaletteColor; 2] = [diff_add_fg_with_palette, diff_del_fg_with_palette];
        let palettes = [DiffPalette::Default, DiffPalette::ColorblindDark];
        for level in [DiffColorLevel::TrueColor, DiffColorLevel::Ansi256] {
            for (from, to) in [(palettes[0], palettes[1]), (palettes[1], palettes[0])] {
                for role in backgrounds {
                    let color = role(DiffTheme::Dark, level, from);
                    assert_eq!(repaint_diff_bg(color, to), Some(role(DiffTheme::Dark, level, to)));
                }
                for role in markers {
                    let color = role(DiffTheme::Dark, level, from);
                    assert_eq!(repaint_diff_fg(color, to), Some(role(DiffTheme::Dark, level, to)));
                }
            }
        }
        assert_eq!(repaint_diff_bg(Color::Rgb(RgbColor(1, 2, 3)), DiffPalette::ColorblindDark), None);
        assert_eq!(repaint_diff_fg(Color::Ansi(AnsiColor::BrightRed), DiffPalette::ColorblindDark), None);
    }

    #[test]
    #[serial_test::serial(diff_palette)]
    fn marker_colors_of_every_palette_are_recognized() {
        for level in [
            DiffColorLevel::TrueColor,
            DiffColorLevel::Ansi256,
            DiffColorLevel::Ansi16,
        ] {
            for palette in [DiffPalette::Default, DiffPalette::ColorblindDark] {
                set_diff_palette(palette);
                for theme in [DiffTheme::Dark, DiffTheme::Light] {
                    for role in [diff_add_fg_with_palette, diff_del_fg_with_palette] {
                        let color = role(theme, level, palette);
                        assert!(super::is_diff_marker_fg(color), "{palette:?} {theme:?} {level:?}: {color:?}");
                    }
                }
            }
        }
        set_diff_palette(DiffPalette::Default);
        assert!(!super::is_diff_marker_fg(Color::Ansi(AnsiColor::BrightBlue)), "not a marker by default");
        assert!(!super::is_diff_marker_fg(Color::Rgb(RgbColor(250, 250, 250))));
    }

    #[test]
    fn colorblind_dark_palette_uses_distinct_blue_and_red_colors() {
        let theme = DiffTheme::Dark;
        let level = DiffColorLevel::TrueColor;
        let palette = DiffPalette::ColorblindDark;

        assert_eq!(diff_add_bg_with_palette(theme, level, palette), Color::Rgb(RgbColor(0, 27, 41)));
        assert_eq!(diff_del_bg_with_palette(theme, level, palette), Color::Rgb(RgbColor(61, 1, 0)));
        assert_eq!(diff_add_fg_with_palette(theme, level, palette), Color::Rgb(RgbColor(81, 184, 224)));
    }

    #[test]
    fn colorblind_dark_foregrounds_stay_within_sixteen_colors() {
        let add = diff_add_fg_with_palette(DiffTheme::Dark, DiffColorLevel::Ansi16, DiffPalette::ColorblindDark);
        let del = diff_del_fg_with_palette(DiffTheme::Dark, DiffColorLevel::Ansi16, DiffPalette::ColorblindDark);

        assert_eq!(add, Color::Ansi(AnsiColor::BrightBlue));
        assert_eq!(del, Color::Ansi(AnsiColor::BrightYellow));
    }

    #[test]
    fn colorblind_dark_foregrounds_are_readable_on_the_row_and_the_changed_words() {
        let sides: [(&str, PaletteColor, [PaletteColor; 2]); 2] = [
            ("add", diff_add_fg_with_palette, [diff_add_bg_with_palette, diff_add_word_bg_with_palette]),
            ("delete", diff_del_fg_with_palette, [diff_del_bg_with_palette, diff_del_word_bg_with_palette]),
        ];
        for (side, foreground, backgrounds) in sides {
            let resolve =
                |color: PaletteColor| color(DiffTheme::Dark, DiffColorLevel::TrueColor, DiffPalette::ColorblindDark);
            for background in backgrounds {
                let (foreground, background) = (resolve(foreground), resolve(background));
                let ratio = contrast_ratio(foreground, background);
                assert!(ratio >= 4.5, "{side}: {foreground:?} on {background:?} is {ratio:.2}");
            }
        }
    }

    fn contrast_ratio(foreground: Color, background: Color) -> f32 {
        let luminance = |color: Color| {
            let Color::Rgb(RgbColor(red, green, blue)) = color else {
                panic!("true color expected, got {color:?}");
            };
            let linear = |component: u8| {
                let value = f32::from(component) / 255.0;
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
        };
        let (foreground, background) = (luminance(foreground), luminance(background));
        (foreground.max(background) + 0.05) / (foreground.min(background) + 0.05)
    }
}

/// Terminal background theme for diff rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffTheme {
    Dark,
    Light,
}

impl DiffTheme {
    /// Detect theme from the terminal environment.
    pub fn detect() -> Self {
        match detect_color_scheme() {
            ColorScheme::Light => Self::Light,
            ColorScheme::Dark | ColorScheme::Unknown => Self::Dark,
        }
    }

    pub fn is_light(self) -> bool {
        self == Self::Light
    }
}

/// Terminal color capability level for palette selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffColorLevel {
    TrueColor,
    Ansi256,
    Ansi16,
}

impl DiffColorLevel {
    /// Detect color level from terminal capabilities.
    pub fn detect() -> Self {
        // Keep diff backgrounds foreground-only when the process has opted
        // out of ANSI color. Mapping no-color to ANSI16 also keeps all
        // renderer-specific style resolvers on the same fallback path.
        if !color_output_enabled() {
            return Self::Ansi16;
        }
        let colorterm = std::env::var("COLORTERM").unwrap_or_default();
        let term = std::env::var("TERM").unwrap_or_default();
        let term_program = std::env::var("TERM_PROGRAM").ok();
        let has_wt_session = std::env::var_os("WT_SESSION").is_some();
        let has_force_color_override = std::env::var_os("FORCE_COLOR").is_some();

        diff_color_level_for_terminal(
            base_diff_color_level(&colorterm, &term),
            term_program.as_deref(),
            has_wt_session,
            has_force_color_override,
        )
    }
}

fn base_diff_color_level(colorterm: &str, term: &str) -> DiffColorLevel {
    let colorterm = colorterm.to_ascii_lowercase();
    let term = term.to_ascii_lowercase();

    if colorterm.contains("truecolor") || colorterm.contains("24bit") {
        DiffColorLevel::TrueColor
    } else if term.contains("256") {
        DiffColorLevel::Ansi256
    } else {
        DiffColorLevel::Ansi16
    }
}

fn diff_color_level_for_terminal(
    base_level: DiffColorLevel,
    term_program: Option<&str>,
    has_wt_session: bool,
    has_force_color_override: bool,
) -> DiffColorLevel {
    if has_force_color_override {
        return base_level;
    }

    if has_wt_session || (base_level == DiffColorLevel::Ansi16 && is_windows_terminal(term_program)) {
        return DiffColorLevel::TrueColor;
    }

    base_level
}

fn is_windows_terminal(term_program: Option<&str>) -> bool {
    let Some(program) = term_program else {
        return false;
    };

    let normalized = program.trim().to_ascii_lowercase();
    normalized.contains("windows_terminal") || normalized.contains("windows terminal")
}

// ── Theme-aware red/green palette ──────────────────────────────────────────

fn capability_color(rgb: (u8, u8, u8), theme: DiffTheme, level: DiffColorLevel) -> Color {
    match level {
        DiffColorLevel::TrueColor => Color::Rgb(anstyle::RgbColor(rgb.0, rgb.1, rgb.2)),
        DiffColorLevel::Ansi256 => {
            Color::Ansi256(anstyle::Ansi256Color(rgb_to_ansi256_for_theme(rgb.0, rgb.1, rgb.2, theme.is_light())))
        }
        // ANSI16 callers use these colors only as a foreground fallback. The
        // renderer still suppresses all backgrounds at this capability level.
        DiffColorLevel::Ansi16 => Color::Rgb(anstyle::RgbColor(rgb.0, rgb.1, rgb.2)),
    }
}

/// A color with an explicit 256-color index, for dark tints that quantizing
/// would turn black or too bright to read white text on.
fn indexed_color(rgb: (u8, u8, u8), index: u8, level: DiffColorLevel) -> Color {
    match level {
        DiffColorLevel::Ansi256 => Color::Ansi256(anstyle::Ansi256Color(index)),
        DiffColorLevel::TrueColor | DiffColorLevel::Ansi16 => Color::Rgb(anstyle::RgbColor(rgb.0, rgb.1, rgb.2)),
    }
}

/// Colorblind foreground: `named` where the terminal has only sixteen colors.
fn colorblind_dark_fg(rgb: (u8, u8, u8), index: u8, named: AnsiColor, level: DiffColorLevel) -> Color {
    match level {
        DiffColorLevel::Ansi16 => Color::Ansi(named),
        DiffColorLevel::TrueColor | DiffColorLevel::Ansi256 => indexed_color(rgb, index, level),
    }
}

type PaletteColor = fn(DiffTheme, DiffColorLevel, DiffPalette) -> Color;

/// Repaint a dark-theme diff background from the other palette in `target`.
/// `None` when `color` is not one of that palette's row or word tints.
pub fn repaint_diff_bg(color: Color, target: DiffPalette) -> Option<Color> {
    repaint(
        color,
        target,
        &[
            diff_add_bg_with_palette,
            diff_del_bg_with_palette,
            diff_add_word_bg_with_palette,
            diff_del_word_bg_with_palette,
        ],
    )
}

/// Repaint a dark-theme diff marker foreground from the other palette in
/// `target`. `None` when `color` is not one of that palette's markers.
pub fn repaint_diff_fg(color: Color, target: DiffPalette) -> Option<Color> {
    repaint(color, target, &[diff_add_fg_with_palette, diff_del_fg_with_palette])
}

fn repaint(color: Color, target: DiffPalette, roles: &[PaletteColor]) -> Option<Color> {
    let source = match target {
        DiffPalette::Default => DiffPalette::ColorblindDark,
        DiffPalette::ColorblindDark => DiffPalette::Default,
    };
    let level = match color {
        Color::Rgb(_) => DiffColorLevel::TrueColor,
        Color::Ansi256(_) => DiffColorLevel::Ansi256,
        Color::Ansi(_) => return None,
    };
    roles
        .iter()
        .find(|role| role(DiffTheme::Dark, level, source) == color)
        .map(|role| role(DiffTheme::Dark, level, target))
}

/// Whether `color` is a `+`/`-` marker color of any palette, so code that has
/// to recognize a printed diff row never keeps its own copy of the colors.
///
/// Named colors are common in other output, so they count for the active
/// palette only.
pub fn is_diff_marker_fg(color: Color) -> bool {
    let (level, palettes) = match color {
        Color::Rgb(_) => (DiffColorLevel::TrueColor, &[DiffPalette::Default, DiffPalette::ColorblindDark][..]),
        Color::Ansi256(_) => (DiffColorLevel::Ansi256, &[DiffPalette::Default, DiffPalette::ColorblindDark][..]),
        Color::Ansi(_) => (DiffColorLevel::Ansi16, &[DiffPalette::detect()][..]),
    };
    palettes.iter().any(|&palette| {
        [DiffTheme::Dark, DiffTheme::Light].into_iter().any(|theme| {
            diff_add_fg_with_palette(theme, level, palette) == color
                || diff_del_fg_with_palette(theme, level, palette) == color
        })
    })
}

/// Foreground color for an addition marker or fallback body.
pub fn diff_add_fg(theme: DiffTheme, level: DiffColorLevel) -> Color {
    diff_add_fg_with_palette(theme, level, DiffPalette::detect())
}

/// Foreground color for an addition in the selected diff palette.
pub fn diff_add_fg_with_palette(theme: DiffTheme, level: DiffColorLevel, palette: DiffPalette) -> Color {
    if palette.is_colorblind_on(theme) {
        return colorblind_dark_fg((81, 184, 224), 74, AnsiColor::BrightBlue, level);
    }
    match level {
        DiffColorLevel::Ansi16 => Color::Ansi(if theme.is_light() {
            AnsiColor::Green
        } else {
            AnsiColor::BrightGreen
        }),
        DiffColorLevel::TrueColor | DiffColorLevel::Ansi256 => {
            capability_color(if theme.is_light() { (0, 92, 43) } else { (85, 255, 85) }, theme, level)
        }
    }
}

/// Foreground color for a deletion marker or fallback body.
pub fn diff_del_fg(theme: DiffTheme, level: DiffColorLevel) -> Color {
    diff_del_fg_with_palette(theme, level, DiffPalette::detect())
}

/// Foreground color for a deletion in the selected diff palette.
pub fn diff_del_fg_with_palette(theme: DiffTheme, level: DiffColorLevel, palette: DiffPalette) -> Color {
    if palette.is_colorblind_on(theme) {
        return colorblind_dark_fg((255, 120, 120), 210, AnsiColor::BrightYellow, level);
    }
    match level {
        DiffColorLevel::Ansi16 => Color::Ansi(if theme.is_light() {
            AnsiColor::Red
        } else {
            AnsiColor::BrightRed
        }),
        DiffColorLevel::TrueColor | DiffColorLevel::Ansi256 => capability_color(
            if theme.is_light() {
                (140, 20, 25)
            } else {
                (255, 180, 180)
            },
            theme,
            level,
        ),
    }
}

/// Foreground color for line-number gutters and separators.
pub fn diff_gutter_fg(theme: DiffTheme, level: DiffColorLevel) -> Color {
    match level {
        DiffColorLevel::Ansi16 => Color::Ansi(if theme.is_light() {
            AnsiColor::Black
        } else {
            AnsiColor::BrightWhite
        }),
        DiffColorLevel::TrueColor | DiffColorLevel::Ansi256 => capability_color(
            if theme.is_light() {
                (70, 80, 75)
            } else {
                // Keep the gutter quieter than code text while retaining
                // WCAG AA contrast against both dark row backgrounds.
                (165, 175, 170)
            },
            theme,
            level,
        ),
    }
}

/// Foreground for hunk headers and other diff metadata: cyan, darkened on light
/// themes where the terminal's own cyan is too pale to read.
pub fn diff_meta_fg(theme: DiffTheme, level: DiffColorLevel) -> Color {
    match level {
        DiffColorLevel::TrueColor | DiffColorLevel::Ansi256 if theme.is_light() => {
            capability_color((0, 90, 105), theme, level)
        }
        _ => Color::Ansi(AnsiColor::Cyan),
    }
}

// ── Soft diff backgrounds ─────────────────────────────────────────────────

/// Get background color for addition lines based on theme and color level.
pub fn diff_add_bg(theme: DiffTheme, level: DiffColorLevel) -> Color {
    diff_add_bg_with_palette(theme, level, DiffPalette::detect())
}

/// Addition row background in the selected diff palette.
pub fn diff_add_bg_with_palette(theme: DiffTheme, level: DiffColorLevel, palette: DiffPalette) -> Color {
    if palette.is_colorblind_on(theme) {
        return indexed_color((0, 27, 41), 17, level);
    }
    match theme {
        DiffTheme::Dark => capability_color((20, 58, 45), theme, level),
        DiffTheme::Light => capability_color((218, 246, 225), theme, level),
    }
}

/// Get background color for deletion lines based on theme and color level.
pub fn diff_del_bg(theme: DiffTheme, level: DiffColorLevel) -> Color {
    diff_del_bg_with_palette(theme, level, DiffPalette::detect())
}

/// Deletion row background in the selected diff palette.
pub fn diff_del_bg_with_palette(theme: DiffTheme, level: DiffColorLevel, palette: DiffPalette) -> Color {
    if palette.is_colorblind_on(theme) {
        return indexed_color((61, 1, 0), 52, level);
    }
    match theme {
        DiffTheme::Dark => capability_color((70, 38, 42), theme, level),
        DiffTheme::Light => capability_color((255, 224, 224), theme, level),
    }
}

/// Stronger addition-chip background for word-level (intra-line) highlights.
///
/// Sits on top of the subtle full-width add tint so only the tokens that
/// actually changed pop (IntelliJ / GitHub two-level background).
pub fn diff_add_word_bg(theme: DiffTheme, level: DiffColorLevel) -> Color {
    diff_add_word_bg_with_palette(theme, level, DiffPalette::detect())
}

/// Stronger addition-token background in the selected diff palette.
pub fn diff_add_word_bg_with_palette(theme: DiffTheme, level: DiffColorLevel, palette: DiffPalette) -> Color {
    if palette.is_colorblind_on(theme) {
        return indexed_color((0, 62, 92), 18, level);
    }
    match theme {
        // 28 is stronger than the row tint (22) and dark enough for white text.
        DiffTheme::Dark => indexed_color((36, 100, 70), 28, level),
        // Quantizing the true color gives a mid green that no text is readable
        // on when the terminal keeps the standard 256-color palette.
        DiffTheme::Light if level == DiffColorLevel::Ansi256 => capability_color((175, 255, 175), theme, level),
        DiffTheme::Light => capability_color((168, 230, 190), theme, level),
    }
}

/// Stronger deletion-chip background for word-level (intra-line) highlights.
pub fn diff_del_word_bg(theme: DiffTheme, level: DiffColorLevel) -> Color {
    diff_del_word_bg_with_palette(theme, level, DiffPalette::detect())
}

/// Stronger deletion-token background in the selected diff palette.
pub fn diff_del_word_bg_with_palette(theme: DiffTheme, level: DiffColorLevel, palette: DiffPalette) -> Color {
    if palette.is_colorblind_on(theme) {
        return indexed_color((110, 14, 12), 88, level);
    }
    match theme {
        DiffTheme::Dark => capability_color((140, 52, 58), theme, level),
        DiffTheme::Light => capability_color((255, 186, 186), theme, level),
    }
}

/// Get background color for hunk header (`@@ -old +new @@`) lines.
///
/// Neutral blue-grey tint (not red/green) so hunk separators stay visually
/// distinct from add/del content while still painting full-width.
pub fn diff_hunk_bg(theme: DiffTheme, level: DiffColorLevel) -> Color {
    match theme {
        DiffTheme::Dark => capability_color((30, 45, 62), theme, level),
        DiffTheme::Light => capability_color((221, 235, 244), theme, level),
    }
}

/// Legacy light-theme gutter foreground retained for compatibility.
pub fn diff_gutter_fg_light(_level: DiffColorLevel) -> Color {
    Color::Ansi(AnsiColor::Black)
}

/// Get gutter background color for addition lines in light theme.
pub fn diff_gutter_bg_add_light(_level: DiffColorLevel) -> Color {
    Color::Ansi(AnsiColor::BrightGreen)
}

/// Get gutter background color for deletion lines in light theme.
pub fn diff_gutter_bg_del_light(_level: DiffColorLevel) -> Color {
    Color::Ansi(AnsiColor::BrightRed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_add_bg_is_subtle_green_tint() {
        let bg = diff_add_bg(DiffTheme::Dark, DiffColorLevel::TrueColor);
        assert_eq!(bg, Color::Rgb(anstyle::RgbColor(20, 58, 45)));
    }

    #[test]
    fn dark_del_bg_is_subtle_red_tint() {
        let bg = diff_del_bg(DiffTheme::Dark, DiffColorLevel::TrueColor);
        assert_eq!(bg, Color::Rgb(anstyle::RgbColor(70, 38, 42)));
    }

    #[test]
    fn light_add_bg_is_subtle_green_tint() {
        let bg = diff_add_bg(DiffTheme::Light, DiffColorLevel::TrueColor);
        assert_eq!(bg, Color::Rgb(anstyle::RgbColor(218, 246, 225)));
    }

    #[test]
    fn light_del_bg_is_subtle_red_tint() {
        let bg = diff_del_bg(DiffTheme::Light, DiffColorLevel::TrueColor);
        assert_eq!(bg, Color::Rgb(anstyle::RgbColor(255, 224, 224)));
    }

    #[test]
    fn backgrounds_follow_terminal_capability() {
        assert_eq!(diff_add_bg(DiffTheme::Dark, DiffColorLevel::TrueColor), Color::Rgb(anstyle::RgbColor(20, 58, 45)));
        assert_eq!(
            diff_del_bg(DiffTheme::Light, DiffColorLevel::TrueColor),
            Color::Rgb(anstyle::RgbColor(255, 224, 224))
        );
        assert!(matches!(diff_add_bg(DiffTheme::Dark, DiffColorLevel::Ansi256), Color::Ansi256(_)));
        assert!(matches!(diff_add_word_bg(DiffTheme::Light, DiffColorLevel::Ansi256), Color::Ansi256(_)));
        assert!(matches!(diff_gutter_fg(DiffTheme::Dark, DiffColorLevel::Ansi256), Color::Ansi256(_)));
    }

    #[test]
    fn wt_session_promotes_ansi16_to_truecolor() {
        assert_eq!(diff_color_level_for_terminal(DiffColorLevel::Ansi16, None, true, false), DiffColorLevel::TrueColor);
    }

    #[test]
    fn windows_terminal_term_program_promotes_ansi16_to_truecolor() {
        assert_eq!(
            diff_color_level_for_terminal(DiffColorLevel::Ansi16, Some("Windows_Terminal"), false, false),
            DiffColorLevel::TrueColor
        );
    }

    #[test]
    fn non_windows_terminal_keeps_ansi16() {
        assert_eq!(
            diff_color_level_for_terminal(DiffColorLevel::Ansi16, Some("WezTerm"), false, false),
            DiffColorLevel::Ansi16
        );
    }

    #[test]
    fn force_color_keeps_ansi16_when_wt_session_exists() {
        assert_eq!(diff_color_level_for_terminal(DiffColorLevel::Ansi16, None, true, true), DiffColorLevel::Ansi16);
    }

    #[test]
    fn force_color_keeps_ansi256_when_wt_session_exists() {
        assert_eq!(diff_color_level_for_terminal(DiffColorLevel::Ansi256, None, true, true), DiffColorLevel::Ansi256);
    }

    #[test]
    fn base_level_detects_truecolor_from_colorterm() {
        assert_eq!(base_diff_color_level("truecolor", "xterm-256color"), DiffColorLevel::TrueColor);
    }

    #[test]
    fn base_level_detects_ansi256_from_term() {
        assert_eq!(base_diff_color_level("", "xterm-256color"), DiffColorLevel::Ansi256);
    }

    #[test]
    fn base_level_falls_back_to_ansi16() {
        assert_eq!(base_diff_color_level("", "xterm"), DiffColorLevel::Ansi16);
    }
}
