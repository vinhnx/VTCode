//! Agent color tokens to theme hues.
//!
//! Agent definitions carry the same color token the CLI renders: an ANSI hue
//! name (`cyan`), a `#rrggbb` hex, or a primary-mode name (`build`). The
//! desktop never paints a raw token: each resolves to the nearest theme base
//! hue, made readable on the surface it sits on, so every theme keeps its
//! palette and contrast. Accents are supplemental; labels always carry the
//! meaning.

use super::readable_indicator_color;
use gpui_kit::component::theme::ThemeColor;
use gpui_kit::{Hsla, rgb};

/// Below this saturation a hex token reads as gray and gets no accent.
const MIN_HEX_SATURATION: f32 = 0.15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BaseHue {
    Red,
    Yellow,
    Green,
    Cyan,
    Blue,
    Magenta,
}

impl BaseHue {
    /// Hue anchors in turns (0..1), in color-wheel order.
    const WHEEL: [(f32, Self); 6] = [
        (0.0, Self::Red),
        (1.0 / 6.0, Self::Yellow),
        (2.0 / 6.0, Self::Green),
        (3.0 / 6.0, Self::Cyan),
        (4.0 / 6.0, Self::Blue),
        (5.0 / 6.0, Self::Magenta),
    ];

    fn named(token: &str) -> Option<Self> {
        Some(match token.trim().to_ascii_lowercase().as_str() {
            "red" => Self::Red,
            "yellow" => Self::Yellow,
            "green" => Self::Green,
            "cyan" => Self::Cyan,
            "blue" => Self::Blue,
            "magenta" | "purple" => Self::Magenta,
            _ => return None,
        })
    }

    fn from_hex(token: &str) -> Option<Self> {
        let digits = token.trim().strip_prefix('#')?;
        if digits.len() != 6 {
            return None;
        }
        let color: Hsla = rgb(u32::from_str_radix(digits, 16).ok()?).into();
        if color.s < MIN_HEX_SATURATION {
            return None;
        }
        // Circular distance, so a hue near 1.0 still lands on red.
        let distance = |anchor: f32| {
            let delta = (color.h - anchor).abs();
            delta.min(1.0 - delta)
        };
        Self::WHEEL
            .iter()
            .min_by(|(a, _), (b, _)| distance(*a).total_cmp(&distance(*b)))
            .map(|(_, hue)| *hue)
    }

    fn token(self, colors: &ThemeColor) -> Hsla {
        match self {
            Self::Red => colors.red,
            Self::Yellow => colors.yellow,
            Self::Green => colors.green,
            Self::Cyan => colors.cyan,
            Self::Blue => colors.blue,
            Self::Magenta => colors.magenta,
        }
    }
}

/// The theme hue for an agent color token, readable on `surface`; `None`
/// for tokens that name no hue (unknown names, grays, malformed hex).
pub(in crate::desktop) fn agent_accent(token: &str, colors: &ThemeColor, surface: Hsla) -> Option<Hsla> {
    let token = vtcode_config::constants::ui::agent_mode_hue(token.trim()).unwrap_or(token);
    let hue = BaseHue::named(token).or_else(|| BaseHue::from_hex(token))?;
    Some(readable_indicator_color(surface, colors.foreground, hue.token(colors)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_resolve_to_the_nearest_theme_hue() {
        assert_eq!(BaseHue::named(" Cyan "), Some(BaseHue::Cyan));
        assert_eq!(BaseHue::named("purple"), Some(BaseHue::Magenta));
        assert_eq!(BaseHue::named("teal"), None);
        // Build mode's sage sits at hue 155 degrees: nearer cyan (180) than green (120).
        assert_eq!(BaseHue::from_hex("#73a18e"), Some(BaseHue::Cyan), "build mode sage");
        assert_eq!(BaseHue::from_hex("#3fa34d"), Some(BaseHue::Green));
        assert_eq!(BaseHue::from_hex("#f0103a"), Some(BaseHue::Red), "hue near 1.0 wraps to red");
        assert_eq!(BaseHue::from_hex("#3b6ff5"), Some(BaseHue::Blue));
        assert_eq!(BaseHue::from_hex("#808080"), None, "gray carries no hue");
        assert_eq!(BaseHue::from_hex("#12345"), None);
        assert_eq!(BaseHue::from_hex("73a18e"), None, "hex needs its # prefix");
    }

    #[test]
    fn accents_use_theme_tokens_and_stay_readable() {
        let mut colors = ThemeColor::default();
        colors.background = rgb(0x101418).into();
        colors.foreground = rgb(0xE6E6E6).into();
        colors.cyan = rgb(0x0E4F55).into();
        let accent = agent_accent("cyan", &colors, colors.background).expect("cyan resolves");
        assert!(super::super::contrast_ratio(accent, colors.background) >= 4.5, "lifted to AA on the surface");
        assert!(agent_accent("plan", &colors, colors.background).is_some(), "mode names resolve");
        assert!(agent_accent("not-a-color", &colors, colors.background).is_none());
    }
}
