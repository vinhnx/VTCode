//! ANSI colors for the terminal tab, derived from the active theme.
//!
//! Red, green and yellow are the app's own danger, success and warning, so
//! terminal output reads as part of the window. Text slots hold WCAG AA on the
//! terminal background (proven by
//! `themes::contrast_tests::terminal_text_colors_follow_and_stay_readable_in_every_theme`).

use super::contrast::{aa_muted, relative_luminance, text_at_contrast};
use super::{contrast_ratio, filled_state_pole, readable_indicator_color};
use gpui_kit::component::theme::ThemeColor;
use gpui_kit::{Hsla, Rgba};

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

/// Theme colors behind the hues, in ANSI order: red, green, yellow, blue,
/// magenta, cyan.
pub(crate) fn ansi_hues(colors: &ThemeColor) -> [Hsla; 6] {
    [
        colors.danger,
        colors.success,
        colors.warning,
        colors.blue,
        colors.magenta,
        colors.cyan,
    ]
}

/// ANSI slots 0-15 for the active theme.
pub(crate) fn ansi_slots(colors: &ThemeColor) -> [Hsla; 16] {
    let (ground, text) = (colors.background, colors.foreground);
    let dark = relative_luminance(text) > relative_luminance(ground);
    let muted = aa_muted(ground, text);
    // Black is a surface on dark themes and ink on light ones; the reverse
    // holds for white.
    let black = if dark {
        text_at_contrast(ground, text, 1.6)
    } else {
        text
    };
    let white = text_at_contrast(ground, text, 8.0);
    let bright_white = if dark { text } else { muted };
    let hues = ansi_hues(colors);
    // Themes set only the first three; the rest must not outshine them.
    let vivid = hues.iter().take(3).map(|hue| hue.s).fold(0.0, f32::max);
    let hues = hues.map(|hue| Hsla { s: hue.s.min(vivid), a: 1.0, ..hue });
    let readable = |hue: Hsla| readable_indicator_color(ground, text, hue);
    let [red, green, yellow, blue, magenta, cyan] = hues.map(readable);
    let [
        bright_red,
        bright_green,
        bright_yellow,
        bright_blue,
        bright_magenta,
        bright_cyan,
    ] = hues.map(|hue| readable(Hsla { l: hue.l + (1.0 - hue.l) * 0.2, ..hue }));
    [
        black,
        red,
        green,
        yellow,
        blue,
        magenta,
        cyan,
        white,
        muted,
        bright_red,
        bright_green,
        bright_yellow,
        bright_blue,
        bright_magenta,
        bright_cyan,
        bright_white,
    ]
}
