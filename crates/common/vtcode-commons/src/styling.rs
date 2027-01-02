//! Unified message styles and their logical mappings

use crate::ansi_codes::RESET;
use crate::color_policy;
use anstyle::{AnsiColor, Color, Effects, Style};

/// Standard color palette with semantic names
#[derive(Debug, Clone, Copy)]
pub struct ColorPalette {
    pub success: Color, // Green
    pub error: Color,   // Red
    pub warning: Color, // Yellow
    pub info: Color,    // Cyan
    pub accent: Color,  // Magenta
    pub muted: Color,   // Gray/Dim
}

impl Default for ColorPalette {
    fn default() -> Self {
        Self {
            success: Color::Ansi(AnsiColor::Green),
            error: Color::Ansi(AnsiColor::Red),
            warning: Color::Ansi(AnsiColor::Yellow),
            info: Color::Ansi(AnsiColor::Cyan),
            accent: Color::Ansi(AnsiColor::Magenta),
            muted: Color::Ansi(AnsiColor::BrightBlack),
        }
    }
}

/// Render text with a single color and optional effects
pub fn render_styled(text: &str, color: Color, effects: Option<&str>) -> String {
    let mut style = Style::new();
    if color_policy::color_output_enabled() {
        style = style.fg_color(Some(color));
    }

    if let Some(effects_str) = effects {
        let mut ansi_effects = Effects::new();

        for effect in effects_str.split(',') {
            let effect = effect.trim().to_lowercase();
            match effect.as_str() {
                "bold" => ansi_effects |= Effects::BOLD,
                "dim" | "dimmed" => ansi_effects |= Effects::DIMMED,
                "italic" => ansi_effects |= Effects::ITALIC,
                "underline" => ansi_effects |= Effects::UNDERLINE,
                "blink" => ansi_effects |= Effects::BLINK,
                "invert" | "reversed" => ansi_effects |= Effects::INVERT,
                "hidden" => ansi_effects |= Effects::HIDDEN,
                "strikethrough" => ansi_effects |= Effects::STRIKETHROUGH,
                _ => {}
            }
        }

        style = style.effects(ansi_effects);
    }

    let prefix = style.to_string();
    if prefix.is_empty() {
        text.to_string()
    } else {
        format!("{prefix}{text}{RESET}")
    }
}

/// Create a bold colored style from AnsiColor
pub fn bold_color(color: AnsiColor) -> Style {
    Style::new().bold().fg_color(Some(Color::Ansi(color)))
}

// Re-export diff theme configuration
pub use crate::diff_theme::{DiffColorLevel, DiffTheme, diff_add_bg, diff_add_word_bg, diff_del_bg, diff_del_word_bg};

/// Style presets for consistent UI theming.
///
/// Provides convenience constructors for common ANSI styles used across
/// VT Code's terminal output.
pub struct Styles;

impl Styles {
    /// Warning message style (yellow)
    pub fn warning() -> Style {
        Style::new().fg_color(Some(Color::Ansi(AnsiColor::Yellow)))
    }

    /// Info message style (cyan)
    pub fn info() -> Style {
        Style::new().fg_color(Some(Color::Ansi(AnsiColor::Cyan)))
    }

    /// Debug message style (cyan, dimmed)
    pub fn debug() -> Style {
        Style::new().fg_color(Some(Color::Ansi(AnsiColor::Cyan))).dimmed()
    }

    /// Render style to ANSI string
    pub fn render(style: &Style) -> String {
        style.to_string()
    }

    /// Render reset ANSI string
    pub fn render_reset() -> String {
        anstyle::Reset.to_string()
    }
}
