//! Unified message styles and their logical mappings

use crate::ui::theme;
use crate::ui::tui::InlineMessageKind;
use anstyle::Style;

/// Styles available for rendering messages
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageStyle {
    Info,
    /// An optional tip nobody asked for. Quieter than [`Self::Info`].
    Hint,
    Error,
    Output,
    Response,
    Tool,
    ToolDetail,
    ToolOutput,
    ToolError,
    Status,
    McpStatus,
    User,
    Reasoning,
    ReasoningEmphasis,
    Warning,
}

impl MessageStyle {
    /// Get the ANSI style for this message style
    pub fn style(self) -> Style {
        let styles = theme::active_styles();
        match self {
            Self::Info => styles.info,
            // Blended toward the background, and held readable by the theme contrast gate.
            Self::Hint | Self::ToolOutput => styles.pty_output,
            Self::Error | Self::ToolError | Self::Warning => styles.error,
            Self::Output => styles.output,
            Self::Response => styles.response,
            Self::Tool => styles.tool,
            Self::ToolDetail => styles.tool_detail,
            // Use pty_output style for command output
            Self::Status => styles.status,
            Self::McpStatus => styles.mcp,
            Self::User => styles.user,
            Self::Reasoning => styles.reasoning,
            Self::ReasoningEmphasis => styles.reasoning.bold(),
        }
    }

    /// Get the indentation string for this message style
    pub(crate) fn indent(self) -> &'static str {
        match self {
            Self::Response | Self::Tool => "  ",
            Self::Reasoning => "  ❋ ",
            Self::ReasoningEmphasis => "  ▸ ",
            Self::ToolDetail | Self::ToolOutput | Self::ToolError => "    ",
            _ => "",
        }
    }

    /// Map MessageStyle to InlineMessageKind for TUI integration
    pub(crate) fn message_kind(self) -> InlineMessageKind {
        match self {
            Self::Error => InlineMessageKind::Error,
            Self::Output | Self::ToolOutput => InlineMessageKind::Pty,
            Self::Response => InlineMessageKind::Agent,
            Self::Tool | Self::ToolDetail | Self::ToolError => InlineMessageKind::Tool,
            Self::Info | Self::Hint | Self::Status | Self::McpStatus => InlineMessageKind::Info,
            Self::User => InlineMessageKind::User,
            Self::Reasoning | Self::ReasoningEmphasis => InlineMessageKind::Policy,
            Self::Warning => InlineMessageKind::Warning,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_is_an_unindented_notice_that_never_shouts() {
        let hint = MessageStyle::Hint;
        assert_eq!(hint.message_kind(), InlineMessageKind::Info);
        assert_eq!(hint.indent(), MessageStyle::Info.indent());
        let effects = hint.style().get_effects();
        assert!(!effects.contains(anstyle::Effects::BOLD), "a tip must not outweigh the notice style");
        assert!(!effects.contains(anstyle::Effects::DIMMED), "DIM is unreadable on some terminals");
        let contrast = |style: MessageStyle| {
            theme::style_contrast_ratio(&style.style()).expect("built-in themes set an RGB color")
        };
        assert!(contrast(hint) < contrast(MessageStyle::Info), "a tip must recede behind notices");
        assert!(contrast(hint) < contrast(MessageStyle::Response), "a tip must recede behind answers");
    }
}
