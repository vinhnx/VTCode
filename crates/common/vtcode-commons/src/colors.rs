//! Color utilities for VT Code
//!
//! This module provides color manipulation capabilities using anstyle,
//! which offers low-level ANSI styling with RGB and 256-color support.

#![expect(
    clippy::cast_possible_truncation,
    reason = "RGB interpolation is clamped to the byte range before conversion."
)]

use anstyle::{AnsiColor, Color, Effects, RgbColor, Style};

/// Create an RGB color from hex string
pub fn color_from_hex(hex: &str) -> Option<Color> {
    let hex = hex.trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }

    let mut components = hex.as_bytes().as_chunks::<2>().0.iter();
    let r = u8::from_str_radix(std::str::from_utf8(components.next()?).ok()?, 16).ok()?;
    let g = u8::from_str_radix(std::str::from_utf8(components.next()?).ok()?, 16).ok()?;
    let b = u8::from_str_radix(std::str::from_utf8(components.next()?).ok()?, 16).ok()?;

    Some(Color::Rgb(RgbColor(r, g, b)))
}

/// Blend two RGB colors
#[allow(
    clippy::cast_sign_loss,
    reason = "ratio is clamped to 0.0..=1.0 below, so the interpolated channels stay in byte range"
)]
pub fn blend_colors(color1: &Color, color2: &Color, ratio: f32) -> Option<Color> {
    let rgb1 = color_to_rgb(color1)?;
    let rgb2 = color_to_rgb(color2)?;
    let ratio = ratio.clamp(0.0, 1.0);

    let r = (rgb1.r() as f32 * (1.0 - ratio) + rgb2.r() as f32 * ratio) as u8;
    let g = (rgb1.g() as f32 * (1.0 - ratio) + rgb2.g() as f32 * ratio) as u8;
    let b = (rgb1.b() as f32 * (1.0 - ratio) + rgb2.b() as f32 * ratio) as u8;

    Some(Color::Rgb(RgbColor(r, g, b)))
}

/// Convert an ANSI color to RGB, if possible
fn color_to_rgb(color: &Color) -> Option<RgbColor> {
    match color {
        Color::Rgb(rgb) => Some(*rgb),
        Color::Ansi(ansi_color) => ansi_to_rgb(*ansi_color),
        Color::Ansi256(ansi256_color) => ansi256_to_rgb(*ansi256_color),
    }
}

/// Convert an ANSI color to RGB approximation
fn ansi_to_rgb(ansi_color: AnsiColor) -> Option<RgbColor> {
    match ansi_color {
        AnsiColor::Black => Some(RgbColor(0, 0, 0)),
        AnsiColor::Red => Some(RgbColor(170, 0, 0)),
        AnsiColor::Green => Some(RgbColor(0, 170, 0)),
        AnsiColor::Yellow => Some(RgbColor(170, 85, 0)),
        AnsiColor::Blue => Some(RgbColor(0, 0, 170)),
        AnsiColor::Magenta => Some(RgbColor(170, 0, 170)),
        AnsiColor::Cyan => Some(RgbColor(0, 170, 170)),
        AnsiColor::White => Some(RgbColor(170, 170, 170)),
        AnsiColor::BrightBlack => Some(RgbColor(85, 85, 85)),
        AnsiColor::BrightRed => Some(RgbColor(255, 85, 85)),
        AnsiColor::BrightGreen => Some(RgbColor(85, 255, 85)),
        AnsiColor::BrightYellow => Some(RgbColor(255, 255, 85)),
        AnsiColor::BrightBlue => Some(RgbColor(85, 85, 255)),
        AnsiColor::BrightMagenta => Some(RgbColor(255, 85, 255)),
        AnsiColor::BrightCyan => Some(RgbColor(85, 255, 255)),
        AnsiColor::BrightWhite => Some(RgbColor(255, 255, 255)),
    }
}

/// Convert an ANSI256 color to RGB approximation
fn ansi256_to_rgb(ansi256_color: anstyle::Ansi256Color) -> Option<RgbColor> {
    let code = ansi256_color.0;
    match code {
        0 => Some(RgbColor(0, 0, 0)),
        1 => Some(RgbColor(170, 0, 0)),
        2 => Some(RgbColor(0, 170, 0)),
        3 => Some(RgbColor(170, 85, 0)),
        4 => Some(RgbColor(0, 0, 170)),
        5 => Some(RgbColor(170, 0, 170)),
        6 => Some(RgbColor(0, 170, 170)),
        7 => Some(RgbColor(170, 170, 170)),
        8 => Some(RgbColor(85, 85, 85)),
        9 => Some(RgbColor(255, 85, 85)),
        10 => Some(RgbColor(85, 255, 85)),
        11 => Some(RgbColor(255, 255, 85)),
        12 => Some(RgbColor(85, 85, 255)),
        13 => Some(RgbColor(255, 85, 255)),
        14 => Some(RgbColor(85, 255, 255)),
        15 => Some(RgbColor(255, 255, 255)),
        n if (16..=231).contains(&n) => {
            let adjusted = n - 16;
            let r = adjusted / 36;
            let g = (adjusted % 36) / 6;
            let b = adjusted % 6;
            let scale = |x: u8| -> u8 { if x == 0 { 0 } else { 55 + x * 40 } };
            Some(RgbColor(scale(r), scale(g), scale(b)))
        }
        n if n >= 232 => {
            let gray = 8 + (n - 232) * 10;
            Some(RgbColor(gray, gray, gray))
        }
        _ => Some(RgbColor(128, 128, 128)),
    }
}

/// Determine if a color is light (for contrast calculations)
pub fn is_light_color(color: &Color) -> bool {
    let rgb = color_to_rgb(color);
    if let Some(RgbColor(r, g, b)) = rgb {
        let luminance = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
        luminance > 0.5
    } else {
        false
    }
}

/// Get a contrasting color (black or white) for better readability
pub fn contrasting_color(color: &Color) -> Color {
    if is_light_color(color) {
        Color::Ansi(AnsiColor::Black)
    } else {
        Color::Ansi(AnsiColor::White)
    }
}

/// Create a desaturated version of a color
#[allow(
    clippy::cast_sign_loss,
    reason = "amount is clamped to 0.0..=1.0 below, so the interpolated channels stay in byte range"
)]
pub fn desaturate_color(color: &Color, amount: f32) -> Option<Color> {
    let rgb = color_to_rgb(color)?;
    let amount = amount.clamp(0.0, 1.0);
    let r = rgb.r() as f32;
    let g = rgb.g() as f32;
    let b = rgb.b() as f32;
    let gray = 0.299 * r + 0.587 * g + 0.114 * b;
    let r_new = r * (1.0 - amount) + gray * amount;
    let g_new = g * (1.0 - amount) + gray * amount;
    let b_new = b * (1.0 - amount) + gray * amount;
    Some(Color::Rgb(RgbColor(r_new as u8, g_new as u8, b_new as u8)))
}

fn styled(text: &str, style: Style) -> String {
    format!("{}{}{}", style.render(), text, style.render_reset())
}

/// Style wrapper for console::style compatibility
pub fn style(text: impl std::fmt::Display) -> StyledString {
    StyledString { text: text.to_string(), style: Style::new() }
}

pub struct StyledString {
    text: String,
    style: Style,
}

impl StyledString {
    pub fn red(mut self) -> Self {
        self.style = self.style.fg_color(Some(Color::Ansi(AnsiColor::Red)));
        self
    }

    pub fn green(mut self) -> Self {
        self.style = self.style.fg_color(Some(Color::Ansi(AnsiColor::Green)));
        self
    }

    pub fn yellow(mut self) -> Self {
        self.style = self.style.fg_color(Some(Color::Ansi(AnsiColor::Yellow)));
        self
    }

    pub fn cyan(mut self) -> Self {
        self.style = self.style.fg_color(Some(Color::Ansi(AnsiColor::Cyan)));
        self
    }

    pub fn magenta(mut self) -> Self {
        self.style = self.style.fg_color(Some(Color::Ansi(AnsiColor::Magenta)));
        self
    }

    pub fn bold(mut self) -> Self {
        self.style = self.style.effects(self.style.get_effects() | Effects::BOLD);
        self
    }

    fn dimmed(mut self) -> Self {
        self.style = self.style.effects(self.style.get_effects() | Effects::DIMMED);
        self
    }

    pub fn dim(self) -> Self {
        self.dimmed()
    }

    pub fn on_black(mut self) -> Self {
        self.style = self.style.bg_color(Some(Color::Ansi(AnsiColor::Black)));
        self
    }
}

impl std::fmt::Display for StyledString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}{}", self.style.render(), self.text, self.style.render_reset())
    }
}

/// Apply red color to text
pub fn red(text: &str) -> String {
    styled(text, Style::new().fg_color(Some(Color::Ansi(AnsiColor::Red))))
}

/// Apply green color to text
pub fn green(text: &str) -> String {
    styled(text, Style::new().fg_color(Some(Color::Ansi(AnsiColor::Green))))
}

/// Apply yellow color to text
pub fn yellow(text: &str) -> String {
    styled(text, Style::new().fg_color(Some(Color::Ansi(AnsiColor::Yellow))))
}

/// Apply cyan color to text
pub fn cyan(text: &str) -> String {
    styled(text, Style::new().fg_color(Some(Color::Ansi(AnsiColor::Cyan))))
}

/// Apply bold styling to text
pub fn bold(text: &str) -> String {
    styled(text, Style::new().effects(Effects::BOLD))
}

/// Apply italic styling to text
pub fn italic(text: &str) -> String {
    styled(text, Style::new().effects(Effects::ITALIC))
}

/// Apply underline styling to text
pub fn underline(text: &str) -> String {
    styled(text, Style::new().effects(Effects::UNDERLINE))
}

/// Apply dimmed styling to text
pub fn dimmed(text: &str) -> String {
    styled(text, Style::new().effects(Effects::DIMMED))
}

/// Apply custom RGB color to text
pub fn rgb(text: &str, r: u8, g: u8, b: u8) -> String {
    styled(text, Style::new().fg_color(Some(Color::Rgb(RgbColor(r, g, b)))))
}

/// Combine multiple color and style operations
pub fn custom_style(text: &str, styles: &[&str]) -> String {
    let mut style = Style::new();

    for style_str in styles {
        match *style_str {
            "red" => style = style.fg_color(Some(Color::Ansi(AnsiColor::Red))),
            "green" => style = style.fg_color(Some(Color::Ansi(AnsiColor::Green))),
            "blue" => style = style.fg_color(Some(Color::Ansi(AnsiColor::Blue))),
            "yellow" => style = style.fg_color(Some(Color::Ansi(AnsiColor::Yellow))),
            "purple" => style = style.fg_color(Some(Color::Ansi(AnsiColor::Magenta))),
            "cyan" => style = style.fg_color(Some(Color::Ansi(AnsiColor::Cyan))),
            "white" => style = style.fg_color(Some(Color::Ansi(AnsiColor::White))),
            "black" => style = style.fg_color(Some(Color::Ansi(AnsiColor::Black))),
            "bold" => style = style.effects(style.get_effects() | Effects::BOLD),
            "italic" => style = style.effects(style.get_effects() | Effects::ITALIC),
            "underline" => style = style.effects(style.get_effects() | Effects::UNDERLINE),
            "dimmed" => style = style.effects(style.get_effects() | Effects::DIMMED),
            "blink" => style = style.effects(style.get_effects() | Effects::BLINK),
            "reversed" => style = style.effects(style.get_effects() | Effects::INVERT),
            "strikethrough" => style = style.effects(style.get_effects() | Effects::STRIKETHROUGH),
            _ => {}
        }
    }

    styled(text, style)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_ascii_hex_is_rejected_without_panicking() {
        assert!(color_from_hex("红色").is_none());
    }

    #[test]
    fn blend_clamps_ratio_to_the_blend_range() {
        let white = Color::Rgb(RgbColor(255, 255, 255));
        let black = Color::Rgb(RgbColor(0, 0, 0));
        let gray100 = Color::Rgb(RgbColor(100, 100, 100));
        let gray50 = Color::Rgb(RgbColor(50, 50, 50));
        // Out-of-range ratios clamp to the nearer endpoint instead of
        // extrapolating past it (100 blended toward 50 at ratio 2.0 would
        // extrapolate to 0 without the clamp).
        assert_eq!(blend_colors(&gray100, &gray50, 2.0), Some(gray50));
        assert_eq!(blend_colors(&gray100, &gray50, -1.0), Some(gray100));
        assert_eq!(blend_colors(&white, &black, 2.0), Some(black));
        assert_eq!(blend_colors(&gray100, &gray50, f32::INFINITY), Some(gray50));
        assert_eq!(blend_colors(&white, &black, 0.5), Some(Color::Rgb(RgbColor(127, 127, 127))));
    }

    #[test]
    fn desaturate_clamps_amount_to_the_blend_range() {
        let red = Color::Rgb(RgbColor(255, 0, 0));
        // Amount 2.0 clamps to 1.0: fully desaturated gray (0.299 * 255).
        assert_eq!(desaturate_color(&red, 2.0), Some(Color::Rgb(RgbColor(76, 76, 76))));
        assert_eq!(desaturate_color(&red, 0.0), Some(red));
    }

    #[test]
    fn blend_stays_between_endpoints_across_ratio_grid() {
        // Asymmetric endpoints: every channel of `high` exceeds `low`, so a
        // clamped interpolation stays per-channel between the endpoints,
        // rises monotonically with the ratio, and clamps to the nearer
        // endpoint for out-of-range ratios instead of extrapolating.
        let low = Color::Rgb(RgbColor(10, 40, 90));
        let high = Color::Rgb(RgbColor(200, 150, 250));
        let ratios = [
            -f32::INFINITY,
            -1.0,
            -0.25,
            0.0,
            0.1,
            0.25,
            0.5,
            0.75,
            0.9,
            1.0,
            1.5,
            2.0,
            f32::INFINITY,
        ];
        let mut prev: Option<RgbColor> = None;
        for ratio in ratios {
            let Some(Color::Rgb(blended)) = blend_colors(&low, &high, ratio) else {
                panic!("blend of rgb colors must stay rgb at ratio {ratio}");
            };
            assert!((10..=200).contains(&blended.0), "r={} at ratio {ratio}", blended.0);
            assert!((40..=150).contains(&blended.1), "g={} at ratio {ratio}", blended.1);
            assert!((90..=250).contains(&blended.2), "b={} at ratio {ratio}", blended.2);
            if ratio <= 0.0 {
                assert_eq!(blended, RgbColor(10, 40, 90), "ratio {ratio} must clamp to low");
            }
            if ratio >= 1.0 {
                assert_eq!(blended, RgbColor(200, 150, 250), "ratio {ratio} must clamp to high");
            }
            if let Some(prev_rgb) = prev
                && (0.0..=1.0).contains(&ratio)
            {
                assert!(
                    blended.0 >= prev_rgb.0 && blended.1 >= prev_rgb.1 && blended.2 >= prev_rgb.2,
                    "blend must rise monotonically at ratio {ratio}"
                );
            }
            if (0.0..=1.0).contains(&ratio) {
                prev = Some(blended);
            }
        }
        // Out-of-range ratios are exactly the clamped endpoint blends.
        assert_eq!(blend_colors(&low, &high, 2.0), blend_colors(&low, &high, 1.0));
        assert_eq!(blend_colors(&low, &high, -1.0), blend_colors(&low, &high, 0.0));
        // NaN has no clamping order; the contract is only that it cannot panic.
        assert!(blend_colors(&low, &high, f32::NAN).is_some());
    }

    #[test]
    fn desaturate_clamps_amount_across_grid() {
        let red = Color::Rgb(RgbColor(255, 0, 0));
        // Amount 0 is the exact identity; amounts at or past 1 all produce
        // the same fully desaturated gray (equal channels by construction).
        assert_eq!(desaturate_color(&red, 0.0), Some(red));
        assert_eq!(desaturate_color(&red, -1.0), desaturate_color(&red, 0.0));
        assert_eq!(desaturate_color(&red, f32::NEG_INFINITY), desaturate_color(&red, 0.0));
        let full = desaturate_color(&red, 1.0);
        assert_eq!(desaturate_color(&red, 2.0), full);
        assert_eq!(desaturate_color(&red, f32::INFINITY), full);
        let Some(Color::Rgb(gray)) = full else {
            panic!("desaturated rgb must stay rgb");
        };
        assert_eq!(gray.0, gray.1);
        assert_eq!(gray.1, gray.2);
        // Intermediate amounts keep every channel within the original span.
        for amount in [0.25, 0.5, 0.75] {
            let Some(Color::Rgb(partial)) = desaturate_color(&red, amount) else {
                panic!("desaturated rgb must stay rgb at amount {amount}");
            };
            assert_eq!(partial.1, partial.2, "zero channels stay equal at amount {amount}");
            assert!(partial.0 >= partial.1, "red channel must not fall below green at {amount}");
        }
        assert!(desaturate_color(&red, f32::NAN).is_some());
    }
}
