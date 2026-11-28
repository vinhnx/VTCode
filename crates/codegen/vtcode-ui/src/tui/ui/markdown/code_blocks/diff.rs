//! Diff code-block rendering: line normalization, gutters with old/new
//! numbers, word-level emphasis, and per-line syntax highlighting.

use super::*;

pub(crate) fn normalize_diff_lines(code: &str) -> Vec<String> {
    #[derive(Default)]
    struct DiffBlock {
        header: String,
        path: String,
        lines: Vec<String>,
        additions: usize,
        deletions: usize,
    }

    let mut preface = Vec::new();
    let mut blocks = Vec::new();
    let mut current: Option<DiffBlock> = None;
    let mut fallback_additions = 0usize;
    let mut fallback_deletions = 0usize;
    let mut fallback_path: Option<String> = None;
    let mut summary_insert_index: Option<usize> = None;

    for line in code.lines() {
        if fallback_path.is_none() {
            fallback_path = parse_diff_marker_path(line);
        }
        if summary_insert_index.is_none() && is_diff_new_file_marker_line(line.trim_start()) {
            summary_insert_index = Some(preface.len());
        }
        bump_diff_counters(line, &mut fallback_additions, &mut fallback_deletions);

        if let Some(path) = parse_diff_git_path(line) {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
            current = Some(DiffBlock {
                header: line.to_string(),
                path,
                lines: Vec::new(),
                additions: 0,
                deletions: 0,
            });
            continue;
        }

        let rewritten = rewrite_diff_line(line);
        if let Some(block) = current.as_mut() {
            bump_diff_counters(line, &mut block.additions, &mut block.deletions);
            block.lines.push(rewritten);
        } else {
            preface.push(rewritten);
        }
    }

    if let Some(block) = current {
        blocks.push(block);
    }

    if blocks.is_empty() {
        let path = fallback_path.unwrap_or_else(|| "file".to_string());
        let summary = format_diff_summary(path.as_str(), fallback_additions, fallback_deletions);

        let mut output = Vec::with_capacity(preface.len() + 1);
        if let Some(idx) = summary_insert_index {
            output.extend(preface[..=idx].iter().cloned());
            output.push(summary);
            output.extend(preface[idx + 1..].iter().cloned());
        } else {
            output.push(summary);
            output.extend(preface);
        }
        return output;
    }

    let mut output = Vec::new();
    output.extend(preface);
    for block in blocks {
        output.push(block.header);
        output.push(format_diff_summary(block.path.as_str(), block.additions, block.deletions));
        output.extend(block.lines);
    }
    output
}

pub(super) fn render_diff_code_block(
    code: &str,
    theme_styles: &ThemeStyles,
    base_style: Style,
    prefix_segments: &[MarkdownSegment],
) -> Vec<MarkdownLine> {
    render_diff_code_block_with_context(
        code,
        theme_styles,
        base_style,
        prefix_segments,
        current_diff_render_style_context(),
    )
}

pub(crate) fn render_diff_code_block_with_context(
    code: &str,
    theme_styles: &ThemeStyles,
    base_style: Style,
    prefix_segments: &[MarkdownSegment],
    style_context: crate::tui::utils::diff_styles::DiffRenderStyleContext,
) -> Vec<MarkdownLine> {
    let mut lines = Vec::new();
    // Diffs carry their own semantic palette (add/delete tints and chips), so
    // they keep the primary code weight even on muted surfaces.
    let context_style = code_block_style(theme_styles, base_style, CodeBlockWeight::Primary);
    let metadata_style = Style::new()
        .fg_color(Some(anstyle::Color::Ansi(anstyle::AnsiColor::BrightBlack)))
        .effects(Effects::DIMMED);
    let hunk_style = style_hunk_header_ansi(style_context);
    let added_style = style_content_ansi(DiffLineType::Insert, style_context);
    let removed_style = style_content_ansi(DiffLineType::Delete, style_context);
    let added_marker_style = style_sign_ansi(DiffLineType::Insert, style_context);
    let removed_marker_style = style_sign_ansi(DiffLineType::Delete, style_context);
    let file_old_style = style_file_header_old_ansi(style_context);
    let file_new_style = style_file_header_new_ansi(style_context);
    let added_background = added_style.get_bg_color();
    let removed_background = removed_style.get_bg_color();
    let added_word = style_context.add_word_bg();
    let removed_word = style_context.del_word_bg();
    let mut current_language: Option<String> = None;
    let normalized = normalize_diff_lines(code);
    let word_ranges_by_line = word_level_ranges_for_normalized(&normalized);

    for (line_index, line) in normalized.iter().enumerate() {
        let trimmed = line.trim_end_matches('\n');
        let trimmed_start = trimmed.trim_start();
        if let Some(path) = diff_path_for_language(trimmed_start) {
            current_language = language_hint_from_path(&path);
        }
        if let Some((path, additions, deletions)) = parse_diff_summary_line(trimmed_start) {
            let leading_len = trimmed.len().saturating_sub(trimmed_start.len());
            let leading = &trimmed[..leading_len];
            let mut line = prefixed_line(prefix_segments);
            if !leading.is_empty() {
                line.push_segment(context_style, leading);
            }
            // Summary counts keep accessible red/green foregrounds without
            // the body tint.
            let count_style = |kind: DiffLineType| {
                let fg = match kind {
                    DiffLineType::Insert => Some(diff_add_fg(style_context.theme(), style_context.level())),
                    DiffLineType::Delete => Some(diff_del_fg(style_context.theme(), style_context.level())),
                    DiffLineType::Context => None,
                };
                Style::new().fg_color(fg)
            };
            line.push_segment(context_style, &format!("{DIFF_SUMMARY_PREFIX}{path} ("));
            line.push_segment(count_style(DiffLineType::Insert), &format!("+{additions}"));
            line.push_segment(context_style, " ");
            line.push_segment(count_style(DiffLineType::Delete), &format!("-{deletions}"));
            line.push_segment(context_style, ")");
            lines.push(line);
            continue;
        }

        let mut line = prefixed_line(prefix_segments);
        if !trimmed.is_empty() {
            if trimmed_start.starts_with("diff --git ") || trimmed_start.starts_with("index ") {
                line.push_segment(metadata_style, trimmed);
            } else if trimmed_start.starts_with("--- ") || trimmed_start.starts_with("*** Delete File:") {
                line.push_segment(file_old_style, trimmed);
            } else if trimmed_start.starts_with("+++ ") || trimmed_start.starts_with("*** Add File:") {
                line.push_segment(file_new_style, trimmed);
            } else if is_diff_header_line(trimmed_start) {
                line.push_segment(hunk_style, trimmed);
            } else if is_diff_addition_line(trimmed_start) {
                line.push_segment(added_marker_style, "+");
                let body = &trimmed_start[1..];
                if body.is_empty() {
                    line.push_segment(added_style, " ");
                } else {
                    let word_ranges = word_ranges_by_line.get(line_index).map(Vec::as_slice).unwrap_or(&[]);
                    push_highlighted_diff_body(
                        &mut line,
                        body,
                        current_language.as_deref(),
                        added_style,
                        added_background,
                        word_ranges,
                        added_word,
                    );
                }
                paint_line_background(&mut line, added_background);
                line.set_line_background(added_background);
            } else if trimmed_start.starts_with("*** Update File:") {
                line.push_segment(added_marker_style, "+");
                line.push_segment(added_style, trimmed_start);
                paint_line_background(&mut line, added_background);
                line.set_line_background(added_background);
            } else if is_diff_deletion_line(trimmed_start) {
                line.push_segment(removed_marker_style, "-");
                let body = &trimmed_start[1..];
                if body.is_empty() {
                    line.push_segment(removed_style, " ");
                } else {
                    let word_ranges = word_ranges_by_line.get(line_index).map(Vec::as_slice).unwrap_or(&[]);
                    push_highlighted_diff_body(
                        &mut line,
                        body,
                        current_language.as_deref(),
                        removed_style,
                        removed_background,
                        word_ranges,
                        removed_word,
                    );
                }
                paint_line_background(&mut line, removed_background);
                line.set_line_background(removed_background);
            } else if let Some(context_body) = trimmed.strip_prefix(' ') {
                line.push_segment(context_style, " ");
                line.push_segment(context_style, context_body);
            } else {
                line.push_segment(context_style, trimmed);
            }
        }
        lines.push(line);
    }

    lines
}

/// Fill unpainted holes on a tinted diff row, including any blockquote/list
/// prefix that was added before the diff marker.
pub(super) fn paint_line_background(line: &mut MarkdownLine, background: Option<AnstyleColor>) {
    let Some(background) = background else {
        return;
    };
    for segment in &mut line.segments {
        if segment.style.get_bg_color().is_none() {
            segment.style = segment.style.bg_color(Some(background));
        }
    }
}

/// Push a `+`/`-` diff body while preserving syntax foregrounds and applying
/// the stronger background only to changed intraline ranges.
pub(super) fn push_highlighted_diff_body(
    line: &mut MarkdownLine,
    body: &str,
    language: Option<&str>,
    fallback: Style,
    row_background: Option<AnstyleColor>,
    word_ranges: &[(usize, usize)],
    word_background: Option<AnstyleColor>,
) {
    let segments = render_diff_content_segments(body, language, fallback);
    if segments.is_empty() {
        line.push_segment(fallback.bg_color(row_background), " ");
        return;
    }

    let mut cursor = 0usize;
    for segment in segments {
        let segment_len = segment.text.len();
        let segment_end = cursor.saturating_add(segment_len);
        let mut boundaries = vec![0, segment_len];
        for &(start, end) in word_ranges {
            if start < segment_end && end > cursor {
                boundaries.push(start.max(cursor).saturating_sub(cursor).min(segment_len));
                boundaries.push(end.min(segment_end).saturating_sub(cursor).min(segment_len));
            }
        }
        boundaries.sort_unstable();
        boundaries.dedup();

        for pair in boundaries.windows(2) {
            let start = pair[0];
            let end = pair[1];
            if start >= end {
                continue;
            }
            let global_start = cursor.saturating_add(start);
            let global_end = cursor.saturating_add(end);
            let changed = word_background.is_some()
                && word_ranges
                    .iter()
                    .any(|&(range_start, range_end)| global_start < range_end && global_end > range_start);
            let background = if changed { word_background } else { row_background };
            let mut style = segment.style.bg_color(background);
            if style.get_fg_color().is_none() {
                style = style.fg_color(fallback.get_fg_color());
            }
            line.push_segment(style, &segment.text[start..end]);
        }
        cursor = segment_end;
    }
}

/// Map each normalized body line to byte-safe word-level ranges against its
/// consecutive opposite-side line.
pub(super) fn word_level_ranges_for_normalized(normalized: &[String]) -> Vec<Vec<(usize, usize)>> {
    let mut display = Vec::with_capacity(normalized.len());
    for line in normalized {
        let trimmed = line.trim_end_matches('\n');
        let trimmed_start = trimmed.trim_start();
        let kind = if is_diff_addition_line(trimmed_start) {
            DiffDisplayKind::Addition
        } else if is_diff_deletion_line(trimmed_start) {
            DiffDisplayKind::Deletion
        } else {
            DiffDisplayKind::Context
        };
        let body = match kind {
            DiffDisplayKind::Addition | DiffDisplayKind::Deletion => {
                trimmed_start.strip_prefix(['+', '-']).unwrap_or("").to_owned()
            }
            DiffDisplayKind::Context | DiffDisplayKind::Metadata | DiffDisplayKind::HunkHeader => trimmed.to_owned(),
        };
        display.push(DiffDisplayLine::body(kind, None, None, body));
    }
    annotate_word_level_diffs(&mut display);
    display.into_iter().map(|line| line.changed).collect()
}

pub(super) fn rewrite_diff_line(line: &str) -> String {
    // Preserve the authored hunk header (including range counts). Rewriting to
    // start-only form made partial hunks such as `@@ -65,19 +65,0 @@` read as a
    // one-line change, contradicting the enclosing `• Diff … (+0 -19)` summary.
    line.to_string()
}

pub(super) fn bump_diff_counters(line: &str, additions: &mut usize, deletions: &mut usize) {
    let trimmed = line.trim_start();
    if is_diff_addition_line(trimmed) {
        *additions += 1;
    } else if is_diff_deletion_line(trimmed) {
        *deletions += 1;
    }
}

pub fn highlight_line_for_diff(line: &str, language: Option<&str>) -> Option<Vec<(Style, String)>> {
    syntax_highlight::highlight_line_to_anstyle_segments(
        line,
        language,
        syntax_highlight::get_active_syntax_theme(),
        true,
    )
    .map(|segments| {
        segments
            .into_iter()
            .map(|(style, text)| {
                let fg = style.get_fg_color().map(|c| match c {
                    anstyle::Color::Rgb(rgb) => {
                        let brighten = |v: u8| (v as u16 * 120 / 100).min(255) as u8;
                        anstyle::Color::Rgb(anstyle::RgbColor(brighten(rgb.0), brighten(rgb.1), brighten(rgb.2)))
                    }
                    anstyle::Color::Ansi(ansi) => match ansi {
                        anstyle::AnsiColor::Black => anstyle::Color::Ansi(anstyle::AnsiColor::BrightWhite),
                        anstyle::AnsiColor::Red => anstyle::Color::Ansi(anstyle::AnsiColor::BrightRed),
                        anstyle::AnsiColor::Green => anstyle::Color::Ansi(anstyle::AnsiColor::BrightGreen),
                        anstyle::AnsiColor::Yellow => anstyle::Color::Ansi(anstyle::AnsiColor::BrightYellow),
                        anstyle::AnsiColor::Blue => anstyle::Color::Ansi(anstyle::AnsiColor::BrightBlue),
                        anstyle::AnsiColor::Magenta => anstyle::Color::Ansi(anstyle::AnsiColor::BrightMagenta),
                        anstyle::AnsiColor::Cyan => anstyle::Color::Ansi(anstyle::AnsiColor::BrightCyan),
                        anstyle::AnsiColor::White => anstyle::Color::Ansi(anstyle::AnsiColor::BrightWhite),
                        other => anstyle::Color::Ansi(other),
                    },
                    other => other,
                });
                let bg = style.get_bg_color();
                let new_style = style.fg_color(fg).bg_color(bg);
                (new_style, text)
            })
            .collect()
    })
}

pub(crate) fn render_diff_content_segments(
    content: &str,
    language: Option<&str>,
    fallback_style: Style,
) -> Vec<MarkdownSegment> {
    let text = content.trim_end_matches('\n');
    if text.is_empty() {
        return vec![MarkdownSegment::new(fallback_style, " ")];
    }

    // Prose diffs render as solid fallback: syntax colors on tinted diff
    // backgrounds hurt contrast and obscure add/del semantics.
    if is_prose_language_hint(language) {
        return vec![MarkdownSegment::new(fallback_style, text)];
    }

    // Unknown/missing languages must stay solid so the diff add/del color
    // (green/red) is preserved. Syntect falls back to "Plain Text" with a
    // single default-style span, which would drop the diff foreground.
    let hint = language.map(str::trim).filter(|hint| !hint.is_empty());
    let Some(hint) = hint else {
        return vec![MarkdownSegment::new(fallback_style, text)];
    };
    if std::ptr::eq(syntax_highlight::find_syntax_by_token(hint), syntax_highlight::find_syntax_plain_text()) {
        return vec![MarkdownSegment::new(fallback_style, text)];
    }

    if let Some(segments) = highlight_line_for_diff(text, Some(hint))
        && !segments.is_empty()
    {
        return segments
            .into_iter()
            .map(|(style, text)| MarkdownSegment::new(style, text))
            .collect();
    }

    vec![MarkdownSegment::new(fallback_style, text)]
}
