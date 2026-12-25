//! Styles of tool and command header rows.

use ratatui::prelude::*;
use vtcode_commons::styling::ColorPalette;

use super::super::super::style::{ratatui_color_from_ansi, ratatui_style_from_inline};
use super::super::super::types::InlineTextStyle;
use super::super::Session;

impl Session {
    pub(super) fn opaque_tool_header_text_style(&self, style: Style) -> Style {
        let mut style = style.remove_modifier(Modifier::DIM);
        let is_subdued_foreground = [self.theme.pty_body, self.theme.tool_body]
            .into_iter()
            .flatten()
            .map(ratatui_color_from_ansi)
            .any(|color| style.fg == Some(color));
        if is_subdued_foreground && let Some(foreground) = self.theme.foreground.map(ratatui_color_from_ansi) {
            style = style.fg(foreground);
        }
        style
    }

    /// Tool verbs lead by weight, not color: accents are reserved for the
    /// brand, the prompt and the selection, and red for failures.
    pub(super) fn tool_header_action_style(&self) -> Style {
        self.tool_header_body_style().add_modifier(Modifier::BOLD)
    }

    /// Style of a header verb whose stored marker has style `marker`. The
    /// marker is not painted, so a failure or warning shows on the verb.
    pub(super) fn tool_header_verb_style(&self, marker: Style) -> Style {
        let palette = ColorPalette::default();
        let style = self.tool_header_action_style();
        match marker.fg {
            Some(color) if [palette.error, palette.warning].map(ratatui_color_from_ansi).contains(&color) => {
                style.fg(color)
            }
            _ => style,
        }
    }

    pub(super) fn tool_header_body_style(&self) -> Style {
        let style = InlineTextStyle {
            // `tool_body` is an accent color in several themes. It must not be
            // used as the fallback here because a whole status-colored header
            // would still appear colored after the status span is split off.
            color: self.theme.foreground,
            ..InlineTextStyle::default()
        };
        ratatui_style_from_inline(&style, self.theme.foreground).remove_modifier(Modifier::DIM)
    }

    /// Style for the session exit-status row (`✓ exit 0`, `✓ exit 127`, `✓ done`).
    ///
    /// The badge keeps its glyph and text but renders at full intensity in the
    /// success/error accent, so a completed command's status row stays legible
    /// instead of blending into the surrounding subdued tool output.
    pub(super) fn exit_status_row_style(&self, text: &str) -> Option<Style> {
        let trimmed = text.trim();
        let (rest, explicit_failure) = match trimmed.strip_prefix("✓ ") {
            Some(rest) => (rest, false),
            None => (trimmed.strip_prefix("✗ ")?, true),
        };
        let success = !explicit_failure
            && match rest.strip_prefix("exit ") {
                Some(code) => code.trim().parse::<i32>().is_ok_and(|code| code == 0),
                None => rest == "done",
            };
        let color = if success {
            self.theme.primary.or(self.theme.foreground)
        } else {
            self.theme.error.or(self.theme.foreground)
        }?;
        Some(Style::default().fg(ratatui_color_from_ansi(color)))
    }
}
