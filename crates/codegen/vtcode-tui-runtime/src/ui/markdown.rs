use crate::ui::theme::ThemeStyles;
use anstyle::Style;
use vtcode_config::loader::SyntaxHighlightingConfig;

pub use vtcode_commons::ui_protocol::CodeBlockWeight;

pub use vtcode_ui::tui::ui::markdown::{MarkdownLine, MarkdownSegment, RenderMarkdownOptions, highlight_line_for_diff};

// ── Markdown rendering ──────────────────────────────────────────────────────

/// Render markdown source into styled lines with custom rendering options.
pub fn render_markdown_to_lines_with_options(
    source: &str,
    base_style: Style,
    theme_styles: &ThemeStyles,
    highlight_config: Option<&SyntaxHighlightingConfig>,
    render_options: RenderMarkdownOptions,
) -> Vec<MarkdownLine> {
    let tui_theme_styles = crate::ui::tui_compat::tui_theme_styles_from_core(theme_styles);
    vtcode_ui::tui::ui::markdown::render_markdown_to_lines_with_options(
        source,
        base_style,
        &tui_theme_styles,
        highlight_config,
        render_options,
    )
}

#[cfg(test)]
mod tests {}
