use super::parsing::{flush_current_line, push_blank_line};
use super::{CODE_LINE_NUMBER_MIN_WIDTH, CodeBlockWeight, MarkdownLine, MarkdownSegment, RenderMarkdownOptions};
use crate::tui::ui::syntax_highlight;
use crate::tui::ui::theme::ThemeStyles;
use crate::tui::utils::diff_styles::{
    DiffLineType, DiffTheme, current_diff_render_style_context, diff_add_fg, diff_del_fg, diff_render_style_context,
    row_takes_syntax, style_content_ansi, style_file_header_new_ansi, style_file_header_old_ansi,
    style_hunk_header_ansi, style_sign_ansi,
};
use crate::tui::utils::diff_syntax::{diff_text_runs, readable_diff_fg};
use anstyle::{Color as AnstyleColor, Effects, Style};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::fmt::Write;
use syntect::util::LinesWithEndings;
use vtcode_commons::diff_paths::{
    is_diff_addition_line, is_diff_deletion_line, is_diff_header_line, is_diff_new_file_marker_line,
    is_prose_language_hint, language_hint_from_path, looks_like_diff_content, parse_diff_git_path,
    parse_diff_marker_path,
};
use vtcode_commons::diff_preview::{DiffDisplayKind, DiffDisplayLine, annotate_word_level_diffs};
use vtcode_config::loader::SyntaxHighlightingConfig;

const DIFF_SUMMARY_PREFIX: &str = "• Diff ";

/// Share of the theme background mixed into a muted code foreground.
///
/// Muted code keeps its hue, so syntax-highlighted tokens stay
/// distinguishable while only their intensity drops. The blend is lighter
/// than the line-number gutter blend, because the code body is content and the
/// gutter is chrome. Both stop at the theme's contrast floor.
const MUTED_CODE_BLEND_RATIO: f32 = 0.25;

/// Share of the theme background mixed into a muted line-number gutter.
///
/// The same share the primary gutter blends by; unlike the primary gutter it
/// stops at the theme's contrast floor, so the result can sit slightly
/// brighter than a primary block's gutter when the blend would cross it.
const MUTED_GUTTER_BLEND_RATIO: f32 = 0.35;

mod diff;
mod diff_summary;

pub use diff::highlight_line_for_diff;
pub(crate) use diff::render_diff_code_block_with_context;
#[cfg(test)]
pub(crate) use diff::{normalize_diff_lines, render_diff_content_segments};
use diff_summary::{diff_path_for_language, format_diff_summary, parse_diff_summary_line};

#[derive(Clone, Debug)]
pub(crate) struct CodeBlockState {
    pub(crate) language: Option<String>,
    pub(crate) buffer: String,
}

pub(crate) struct CodeBlockRenderEnv<'a> {
    pub(crate) lines: &'a mut Vec<MarkdownLine>,
    pub(crate) current_line: &'a mut MarkdownLine,
    pub(crate) blockquote_depth: usize,
    pub(crate) list_continuation_prefix: &'a str,
    pub(crate) pending_list_prefix: &'a mut Option<String>,
    pub(crate) base_style: Style,
    pub(crate) theme_styles: &'a ThemeStyles,
    pub(crate) highlight_config: Option<&'a SyntaxHighlightingConfig>,
    pub(crate) render_options: RenderMarkdownOptions,
}

pub(crate) fn handle_code_block_event(
    event: &Event<'_>,
    code_block: &mut Option<CodeBlockState>,
    env: &mut CodeBlockRenderEnv<'_>,
) -> bool {
    if code_block.is_none() {
        return false;
    }

    match event {
        Event::Text(text) => {
            if let Some(state) = code_block.as_mut() {
                state.buffer.push_str(text);
            }
            true
        }
        Event::End(TagEnd::CodeBlock) => {
            finalize_code_block(env, code_block, true, true);
            true
        }
        _ => false,
    }
}

pub(crate) fn finalize_unclosed_code_block(code_block: &mut Option<CodeBlockState>, env: &mut CodeBlockRenderEnv<'_>) {
    finalize_code_block(env, code_block, false, false);
}

fn finalize_code_block(
    env: &mut CodeBlockRenderEnv<'_>,
    code_block: &mut Option<CodeBlockState>,
    allow_table_reparse: bool,
    append_trailing_blank_line: bool,
) {
    flush_current_line(
        env.lines,
        env.current_line,
        env.blockquote_depth,
        env.list_continuation_prefix,
        env.pending_list_prefix,
        env.base_style,
    );
    if let Some(state) = code_block.take() {
        let mut rendered = render_code_block_state(&state, env, allow_table_reparse);
        for line in &mut rendered {
            line.preformatted = true;
        }
        env.lines.extend(rendered);
        if append_trailing_blank_line {
            push_blank_line(env.lines);
        }
    }
}

fn render_code_block_state(
    state: &CodeBlockState,
    env: &CodeBlockRenderEnv<'_>,
    allow_table_reparse: bool,
) -> Vec<MarkdownLine> {
    if allow_table_reparse
        && !env.render_options.disable_code_block_table_reparse
        && code_block_contains_table(&state.buffer, state.language.as_deref())
    {
        return render_markdown_code_block_table(
            &state.buffer,
            env.base_style,
            env.theme_styles,
            env.highlight_config,
            env.render_options,
        );
    }

    let prefix = build_prefix_segments(env.blockquote_depth, env.list_continuation_prefix, env.base_style);
    highlight_code_block(
        &state.buffer,
        state.language.as_deref(),
        env.highlight_config,
        env.theme_styles,
        env.base_style,
        &prefix,
        env.render_options,
    )
}

fn render_markdown_code_block_table(
    source: &str,
    base_style: Style,
    theme_styles: &ThemeStyles,
    highlight_config: Option<&SyntaxHighlightingConfig>,
    render_options: RenderMarkdownOptions,
) -> Vec<MarkdownLine> {
    let mut nested_options = render_options;
    nested_options.disable_code_block_table_reparse = true;
    super::render_markdown_to_lines_with_options(source, base_style, theme_styles, highlight_config, nested_options)
}

fn build_prefix_segments(
    _blockquote_depth: usize,
    list_continuation_prefix: &str,
    base_style: Style,
) -> Vec<MarkdownSegment> {
    let mut segments = Vec::with_capacity(usize::from(!list_continuation_prefix.is_empty()));
    if !list_continuation_prefix.is_empty() {
        segments.push(MarkdownSegment::new(base_style, list_continuation_prefix));
    }
    segments
}

fn highlight_code_block(
    code: &str,
    language: Option<&str>,
    highlight_config: Option<&SyntaxHighlightingConfig>,
    theme_styles: &ThemeStyles,
    base_style: Style,
    prefix_segments: &[MarkdownSegment],
    render_options: RenderMarkdownOptions,
) -> Vec<MarkdownLine> {
    let mut lines = Vec::new();
    let RenderMarkdownOptions { preserve_code_indentation, code_block_weight, .. } = render_options;

    let normalized_code = normalize_code_indentation(code, language, preserve_code_indentation);
    let code_to_display = &normalized_code;
    if is_diff_language(language) || (language.is_none() && looks_like_diff_content(code_to_display)) {
        let style_context = if render_options.on_terminal_background {
            diff_render_style_context(DiffTheme::detect())
        } else {
            current_diff_render_style_context()
        };
        return render_diff_code_block_with_context(
            code_to_display,
            theme_styles,
            base_style,
            prefix_segments,
            style_context,
        );
    }
    let use_line_numbers = language.is_some_and(|lang| !lang.trim().is_empty()) && !is_diff_language(language);

    if let Some(config) = highlight_config.filter(|cfg| cfg.enabled)
        && let Some(highlighted) = try_highlight(code_to_display, language, config)
    {
        let source_lines: Vec<&str> = code_to_display.lines().collect();
        let line_count = source_line_count(code_to_display);
        let number_width = line_number_width(line_count);
        let gutter_style = code_gutter_style(theme_styles, base_style, code_block_weight);
        let code_style = code_block_style(theme_styles, base_style, code_block_weight);
        let mut line_number = 1usize;
        for (index, src) in source_lines.iter().enumerate() {
            let Some(segments) = highlighted.get(index) else {
                break;
            };
            let is_omitted = parse_omitted_line_count(src).is_some();
            let (gutter_text, omitted) = if use_line_numbers {
                let (text, om) = format_gutter_text(line_number, number_width, src);
                (Some(text), om)
            } else {
                (None, 1)
            };
            let mut line = code_line_with_prefix(prefix_segments, gutter_text.as_deref(), gutter_style);
            if is_omitted {
                line.push_segment(gutter_style, src);
            } else {
                let mut in_leading_whitespace = true;
                for (style, text) in segments {
                    let is_leading_whitespace = in_leading_whitespace && text.trim().is_empty();
                    if is_leading_whitespace {
                        line.push_segment(code_style, text);
                    } else {
                        in_leading_whitespace = false;
                        line.push_segment(apply_code_weight(*style, theme_styles, code_block_weight), text);
                    }
                }
            }
            line_number = line_number.saturating_add(omitted);
            lines.push(line);
        }
        return lines;
    }

    let mut line_number = 1usize;
    let line_count = source_line_count(code_to_display);
    let number_width = line_number_width(line_count);
    let gutter_style = code_gutter_style(theme_styles, base_style, code_block_weight);
    let code_style = code_block_style(theme_styles, base_style, code_block_weight);

    for raw_line in LinesWithEndings::from(code_to_display) {
        let trimmed = raw_line.trim_end_matches('\n');
        let is_omitted = parse_omitted_line_count(trimmed).is_some();
        let (gutter_text, omitted) = if use_line_numbers {
            let (text, om) = format_gutter_text(line_number, number_width, trimmed);
            (Some(text), om)
        } else {
            (None, 1)
        };
        let mut line = code_line_with_prefix(prefix_segments, gutter_text.as_deref(), gutter_style);
        if !trimmed.is_empty() {
            if is_omitted {
                line.push_segment(gutter_style, trimmed);
            } else {
                line.push_segment(code_style, trimmed);
            }
        }
        lines.push(line);
        line_number = line_number.saturating_add(omitted);
    }

    lines
}

fn append_prefix_segments(line: &mut MarkdownLine, prefix_segments: &[MarkdownSegment]) {
    for segment in prefix_segments {
        line.push_segment(segment.style, &segment.text);
    }
}

fn prefixed_line(prefix_segments: &[MarkdownSegment]) -> MarkdownLine {
    let mut line = MarkdownLine::default();
    append_prefix_segments(&mut line, prefix_segments);
    line
}

fn line_number_style(theme_styles: &ThemeStyles, base_style: Style) -> Style {
    let source = if base_style == theme_styles.tool_output {
        theme_styles.tool_detail
    } else {
        base_style
    };
    // Blend the foreground with background at 35% for a visible but subdued gutter color.
    // No DIMMED effect — keep line numbers readable without squinting.
    let blended_fg = source
        .get_fg_color()
        .and_then(|fg| vtcode_commons::colors::blend_colors(&fg, &theme_styles.background, 0.35));
    let mut style = Style::new();
    if let Some(color) = blended_fg {
        style = style.fg_color(Some(color));
    } else if let Some(fg) = source.get_fg_color() {
        style = style.fg_color(Some(fg));
    } else {
        // Last resort: use the theme foreground color
        style = style.fg_color(Some(theme_styles.foreground));
    }
    style
}

/// Gutter style for a code block at the given visual weight.
fn code_gutter_style(theme_styles: &ThemeStyles, base_style: Style, weight: CodeBlockWeight) -> Style {
    match weight {
        CodeBlockWeight::Primary => line_number_style(theme_styles, base_style),
        CodeBlockWeight::Muted => muted_line_number_style(theme_styles),
    }
}

/// Gutter style for a muted code surface.
///
/// The gutter is chrome, so it stays neutral: a muted block introduces the
/// code with the theme foreground rather than the severity color of the
/// surrounding incident, which would read as part of the code. It recedes by
/// the same share as the primary gutter and stops at the theme's contrast
/// floor, so the numbers stay readable on light and dark backgrounds alike.
fn muted_line_number_style(theme_styles: &ThemeStyles) -> Style {
    let receded = crate::theme::recede_toward_background(
        theme_styles.foreground,
        theme_styles.background,
        MUTED_GUTTER_BLEND_RATIO,
        crate::theme::get_minimum_contrast(),
    );
    Style::new().fg_color(Some(receded))
}

/// Format the gutter text for a line. Returns `(gutter_text, source_line_advance)`.
fn format_gutter_text(line_num: usize, width: usize, line_text: &str) -> (String, usize) {
    if let Some(omitted) = parse_omitted_line_count(line_text) {
        let range_end = line_num.saturating_add(omitted.saturating_sub(1));
        let range = format!("{line_num}-{range_end}");
        (format!("{range:>width$}  "), omitted)
    } else {
        (format!("{line_num:>width$}  "), 1)
    }
}

fn code_line_with_prefix(
    prefix_segments: &[MarkdownSegment],
    gutter_text: Option<&str>,
    gutter_style: Style,
) -> MarkdownLine {
    let mut line = MarkdownLine::default();
    append_prefix_segments(&mut line, prefix_segments);
    if let Some(text) = gutter_text {
        line.push_segment(gutter_style, text);
    }
    line
}

fn line_number_width(line_count: usize) -> usize {
    let digits = line_count.max(1).to_string().len();
    digits.max(CODE_LINE_NUMBER_MIN_WIDTH)
}

fn source_line_count(code: &str) -> usize {
    code.lines().map(|line| parse_omitted_line_count(line).unwrap_or(1)).sum()
}

/// Parse the number of omitted lines from a condensed line like
/// `"… [+220 lines omitted; ...]"`.
fn parse_omitted_line_count(text: &str) -> Option<usize> {
    let trimmed = text.trim();
    let after = trimmed.strip_prefix("… [+")?;
    let end = after.find(' ')?;
    let count_str = &after[..end];
    count_str.parse::<usize>().ok()
}

fn code_block_contains_table(content: &str, language: Option<&str>) -> bool {
    let Some(lang) = language else {
        return false;
    };
    let lang_lower = lang.to_ascii_lowercase();
    if !matches!(lang_lower.as_str(), "markdown" | "md") {
        return false;
    }

    let trimmed = content.trim();
    if trimmed.is_empty() {
        return false;
    }

    let mut has_pipe_line = false;
    let mut has_separator = false;
    for line in trimmed.lines().take(4) {
        let line = line.trim();
        if line.contains('|') {
            has_pipe_line = true;
        }
        if line.starts_with('|') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
            has_separator = true;
        }
    }
    if !has_pipe_line || !has_separator {
        return false;
    }

    let options = Options::ENABLE_TABLES;
    let parser = Parser::new_ext(trimmed, options);
    for event in parser {
        match event {
            Event::Start(Tag::Table(_)) => return true,
            Event::Start(Tag::Paragraph) | Event::Text(_) | Event::SoftBreak => continue,
            _ => return false,
        }
    }
    false
}

fn is_diff_language(language: Option<&str>) -> bool {
    language.is_some_and(|lang| matches!(lang.to_ascii_lowercase().as_str(), "diff" | "patch" | "udiff" | "git"))
}

fn code_block_style(theme_styles: &ThemeStyles, base_style: Style, weight: CodeBlockWeight) -> Style {
    let base_fg = base_style.get_fg_color();
    let theme_fg = theme_styles.output.get_fg_color();
    let fg = if base_style.get_effects().contains(Effects::DIMMED) {
        base_fg.or(theme_fg)
    } else {
        theme_fg.or(base_fg)
    };
    let mut style = base_style;
    if let Some(color) = fg {
        style = style.fg_color(Some(color));
    } else {
        // Ensure code text always has a visible foreground color
        style = style.fg_color(Some(theme_styles.foreground));
    }
    apply_code_weight(style, theme_styles, weight)
}

/// Recede a code foreground toward the theme background.
///
/// Muted code keeps its hue so syntax-highlighted tokens stay
/// distinguishable; only the intensity drops. The recede never crosses the
/// theme's contrast floor, so evidence stays readable on light and dark
/// backgrounds alike. The result is an explicit color rather than a faint/dim
/// attribute, so it is identical on every terminal.
fn apply_code_weight(style: Style, theme_styles: &ThemeStyles, weight: CodeBlockWeight) -> Style {
    if weight != CodeBlockWeight::Muted {
        return style;
    }
    let Some(foreground) = style.get_fg_color() else {
        return style;
    };
    let receded = crate::theme::recede_toward_background(
        foreground,
        theme_styles.background,
        MUTED_CODE_BLEND_RATIO,
        crate::theme::get_minimum_contrast(),
    );
    style.fg_color(Some(receded))
}

pub(crate) fn normalize_code_indentation(code: &str, language: Option<&str>, preserve_indentation: bool) -> String {
    if preserve_indentation {
        return code.to_string();
    }
    let has_language_hint = language.is_some_and(|hint| {
        matches!(
            hint.to_lowercase().as_str(),
            "rust"
                | "rs"
                | "python"
                | "py"
                | "javascript"
                | "js"
                | "jsx"
                | "typescript"
                | "ts"
                | "tsx"
                | "go"
                | "golang"
                | "java"
                | "cpp"
                | "c"
                | "php"
                | "html"
                | "css"
                | "sql"
                | "csharp"
                | "bash"
                | "sh"
                | "swift"
        )
    });

    if !has_language_hint && language.is_some() {
        return code.to_string();
    }

    let lines: Vec<&str> = code.lines().collect();
    let min_indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| &line[..line.len() - line.trim_start().len()])
        .reduce(|acc, p| {
            let mut len = 0;
            for (c1, c2) in acc.chars().zip(p.chars()) {
                if c1 != c2 {
                    break;
                }
                len += c1.len_utf8();
            }
            &acc[..len]
        })
        .map(|s| s.len())
        .unwrap_or(0);

    let normalized = lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                line
            } else if line.len() >= min_indent {
                &line[min_indent..]
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    if code.ends_with('\n') {
        format!("{normalized}\n")
    } else {
        normalized
    }
}

fn try_highlight(
    code: &str,
    language: Option<&str>,
    config: &SyntaxHighlightingConfig,
) -> Option<Vec<Vec<(Style, String)>>> {
    let max_bytes = config.max_file_size_mb.saturating_mul(1024 * 1024);
    if max_bytes > 0 && code.len() > max_bytes {
        return None;
    }

    if let Some(lang) = language
        && !config.enabled_languages.is_empty()
    {
        let direct_match = config.enabled_languages.iter().any(|entry| entry.eq_ignore_ascii_case(lang));
        if !direct_match {
            let syntax_ref = syntax_highlight::find_syntax_by_token(lang);
            let resolved_match = config
                .enabled_languages
                .iter()
                .any(|entry| entry.eq_ignore_ascii_case(&syntax_ref.name));
            if !resolved_match {
                return None;
            }
        }
    }

    let theme = syntax_highlight::get_active_syntax_theme();
    Some(syntax_highlight::highlight_code_to_anstyle_line_segments(code, language, theme, true))
}

#[derive(Clone, Debug)]
pub struct HighlightedSegment {
    style: Style,
    text: String,
}

pub fn highlight_code_to_segments(
    code: &str,
    language: Option<&str>,
    theme_name: &str,
) -> Vec<Vec<HighlightedSegment>> {
    syntax_highlight::highlight_code_to_anstyle_line_segments(code, language, theme_name, true)
        .into_iter()
        .map(|segments| {
            segments
                .into_iter()
                .map(|(style, text)| HighlightedSegment { style, text })
                .collect()
        })
        .collect()
}

pub fn highlight_code_to_ansi(code: &str, language: Option<&str>, theme_name: &str) -> Vec<String> {
    let segments = highlight_code_to_segments(code, language, theme_name);
    segments
        .into_iter()
        .map(|line_segments| {
            let mut ansi_line = String::new();
            for seg in line_segments {
                let rendered = seg.style.render();
                let _ = write!(ansi_line, "{rendered}{}{}", seg.text, anstyle::Reset);
            }
            ansi_line
        })
        .collect()
}
