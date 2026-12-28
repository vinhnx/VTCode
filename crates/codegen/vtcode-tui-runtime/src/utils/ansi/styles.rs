//! Ratatui-to-ANSI style conversion for transcript segments.

use super::*;

use crate::ui::tui::InlineTextStyle;
use anstyle::{Ansi256Color, AnsiColor, Color as AnsiColorEnum, Effects, RgbColor};
use ratatui::style::{Color as RatColor, Modifier as RatModifier, Style as RatatuiStyle};

impl InlineSink {
    pub(super) fn ansi_from_ratatui_color(color: RatColor) -> Option<AnsiColorEnum> {
        match color {
            RatColor::Reset => None,
            RatColor::Black => Some(AnsiColorEnum::Ansi(AnsiColor::Black)),
            RatColor::Red => Some(AnsiColorEnum::Ansi(AnsiColor::Red)),
            RatColor::Green => Some(AnsiColorEnum::Ansi(AnsiColor::Green)),
            RatColor::Yellow => Some(AnsiColorEnum::Ansi(AnsiColor::Yellow)),
            RatColor::Blue => Some(AnsiColorEnum::Ansi(AnsiColor::Blue)),
            RatColor::Magenta => Some(AnsiColorEnum::Ansi(AnsiColor::Magenta)),
            RatColor::Cyan => Some(AnsiColorEnum::Ansi(AnsiColor::Cyan)),
            RatColor::Gray => Some(AnsiColorEnum::Rgb(RgbColor(0x88, 0x88, 0x88))),
            RatColor::DarkGray => Some(AnsiColorEnum::Rgb(RgbColor(0x66, 0x66, 0x66))),
            RatColor::LightRed => Some(AnsiColorEnum::Ansi(AnsiColor::Red)),
            RatColor::LightGreen => Some(AnsiColorEnum::Ansi(AnsiColor::Green)),
            RatColor::LightYellow => Some(AnsiColorEnum::Ansi(AnsiColor::Yellow)),
            RatColor::LightBlue => Some(AnsiColorEnum::Ansi(AnsiColor::Blue)),
            RatColor::LightMagenta => Some(AnsiColorEnum::Ansi(AnsiColor::Magenta)),
            RatColor::LightCyan => Some(AnsiColorEnum::Ansi(AnsiColor::Cyan)),
            RatColor::White => Some(AnsiColorEnum::Ansi(AnsiColor::White)),
            RatColor::Rgb(r, g, b) => Some(AnsiColorEnum::Rgb(RgbColor(r, g, b))),
            RatColor::Indexed(value) => Some(AnsiColorEnum::Ansi256(Ansi256Color(value))),
        }
    }

    pub(super) fn inline_style_from_ratatui(&self, style: RatatuiStyle, fallback: &InlineTextStyle) -> InlineTextStyle {
        let mut resolved = fallback.clone();
        // Explicit backgrounds (e.g. diff add/del/hunk tints, already chosen
        // for the detected theme at render time) must survive: without them
        // ANSI-rendered diff rows lose their tint and render half-painted.
        if let Some(bg) = style.bg.and_then(Self::ansi_from_ratatui_color) {
            resolved.bg_color = Some(bg);
        }

        // Keep transcript segments theme-dynamic by default. Only persist a
        // foreground color when ANSI parsing produced a color different from the
        // logical fallback for this message kind, or when the text sits on its
        // own background: a foreground picked for a tint must not be swapped
        // for the theme foreground.
        let explicit = style.fg.and_then(Self::ansi_from_ratatui_color);
        resolved.color = if resolved.bg_color.is_some() {
            explicit.or(fallback.color)
        } else {
            explicit.filter(|color| Some(*color) != fallback.color)
        };

        let added = style.add_modifier;

        if added.contains(RatModifier::BOLD) {
            resolved.effects |= Effects::BOLD;
        }

        if added.contains(RatModifier::ITALIC) {
            resolved.effects |= Effects::ITALIC;
        }

        if added.contains(RatModifier::UNDERLINED) {
            resolved.effects |= Effects::UNDERLINE;
        }

        if added.contains(RatModifier::DIM) {
            resolved.effects |= Effects::DIMMED;
        }

        resolved
    }
}
