//! ANSI colors for the terminal tab.
//!
//! Dark themes keep Rio's defaults; light themes use this table, which holds
//! WCAG AA against every built-in light theme (proven by
//! `terminal_tab::tests::terminal_palette_light_table_holds_contrast_on_every_light_theme`).

use super::{contrast_ratio, filled_state_pole};
use gpui_kit::component::theme::ThemeColor;
use gpui_kit::{Hsla, Rgba};
use rio_vt::config::colors::{ColorArray, ColorBuilder, Format};

/// Light-mode ANSI slots 0-15 as sRGB hex: darkened hues readable on
/// light grounds.
const LIGHT_ANSI_HEX: [&str; 16] = [
    "#1A1A1A", "#B00020", "#006E31", "#7C5C00", "#0B57D0", "#7B1FA2", "#006A77", "#5A5A5A", "#5F5F5F", "#B02718",
    "#296A2D", "#755A00", "#125AA9", "#9C27B0", "#006B76", "#616161",
];

/// WCAG AA for text, held for selected cells too.
pub(crate) const TEXT_CONTRAST: f32 = 4.5;

/// A selection weaker than this against the background is easy to miss.
pub(crate) const SELECTION_CONTRAST: f32 = 1.15;

/// The opaque fill behind selected cells: the theme's selection color over the
/// terminal background, as strong as default text stays readable on. A theme
/// whose color is too close to the background gets a neutral fill instead.
pub(crate) fn terminal_selection_fill(colors: &ThemeColor) -> Hsla {
    let base = Rgba::from(colors.background);
    let strongest = |tint: Hsla| {
        let tint = Rgba::from(tint);
        (1..=20_u8).rev().find_map(|step| {
            let alpha = tint.a * f32::from(step) / 20.0;
            let blend = |from: f32, to: f32| from + (to - from) * alpha;
            let fill = Hsla::from(Rgba {
                r: blend(base.r, tint.r),
                g: blend(base.g, tint.g),
                b: blend(base.b, tint.b),
                a: 1.0,
            });
            (contrast_ratio(colors.foreground, fill) >= TEXT_CONTRAST
                && contrast_ratio(colors.background, fill) >= SELECTION_CONTRAST)
                .then_some(fill)
        })
    };
    [
        colors.selection,
        colors.foreground.opacity(0.3),
        filled_state_pole(colors.foreground).opacity(0.5),
    ]
    .into_iter()
    .find_map(strongest)
    .unwrap_or(colors.secondary)
}

/// Parse the table once: each `from_hex` compiles two regexes with no cache.
/// The hex constants are valid; a parse failure falls back to black, which
/// stays readable on light grounds.
pub(crate) fn light_ansi_slots() -> [ColorArray; 16] {
    static SLOTS: std::sync::LazyLock<[ColorArray; 16]> = std::sync::LazyLock::new(|| {
        LIGHT_ANSI_HEX.map(|hex| {
            ColorBuilder::from_hex(hex.to_owned(), Format::SRGB0_1)
                .map(|built| built.to_arr())
                .unwrap_or([0.0, 0.0, 0.0, 1.0])
        })
    });
    *SLOTS
}
