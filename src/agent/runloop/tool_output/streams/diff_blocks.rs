//! Split from streams.rs; see module docs there.

use super::*;
use vtcode_ui::tui::utils::diff_syntax::DiffSyntax;

#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
pub(crate) fn render_diff_content_block(
    renderer: &mut AnsiRenderer,
    diff_content: &str,
    file_path: Option<&str>,
    tool_name: Option<&str>,
    git_styles: &GitStyles,
    ls_styles: &LsStyles,
    fallback_style: MessageStyle,
    mode: ToolOutputMode,
    tail_limit: usize,
) -> Result<()> {
    let diff_lines = display_lines_from_unified_diff(diff_content);
    let effective_limit = if renderer.prefers_untruncated_output() || matches!(mode, ToolOutputMode::Full) {
        tail_limit.max(1000)
    } else {
        tail_limit
    };
    let mut bounded_lines = bounded_display_lines(&diff_lines, effective_limit);
    // The omission row takes one of the retained places.
    let omitted_lines = if bounded_lines.len() < diff_lines.len() {
        (diff_lines.len() + 1).saturating_sub(bounded_lines.len())
    } else {
        0
    };
    let line_number_width = diff_display_line_number_width(&bounded_lines);
    let available_width = renderer.diff_content_width(fallback_style);
    let wrap_for_reflow = renderer.prefers_untruncated_output();
    let review_path = file_path
        .filter(|path| !is_generic_diff_review_label(path))
        .map_or_else(|| resolve_diff_review_path(diff_content), str::to_owned);
    // A click finds the stored diff by this text, so the row and the anchor share it.
    let notice =
        vtcode_commons::ui_protocol::diff_review_notice(&review_path, omitted_lines as u64, omitted_lines == 0);
    let pretruncated = is_pretruncated_diff_content(diff_content);
    let has_row_background = git_styles.add.as_ref().is_some_and(|style| style.get_bg_color().is_some());
    let show_gutter_probe = should_show_diff_gutter(
        renderer.capabilities().supports_color(),
        has_row_background,
        available_width,
        line_number_width,
    );
    // Expandable "full diff" is only honest when the function still holds the
    // complete body in `diff_content` and we clipped it for display.
    let can_expand_full = wrap_for_reflow && !pretruncated;
    if can_expand_full && omitted_lines > 0 {
        advertise_full_review(&mut bounded_lines, &notice);
    }
    let lines_slice = bounded_lines.as_slice();
    let syntax = if renderer.capabilities().supports_color() && has_row_background {
        visible_syntax(lines_slice, &review_path, git_styles)
    } else {
        DiffSyntax::default()
    };
    let safety_capped = can_expand_full
        && lines_slice
            .iter()
            .any(|line| line_exceeds_wrap_safety_cap(line, line_number_width, show_gutter_probe));

    let result = if renderer.diff_preview_mode() == vtcode_commons::ui_protocol::DiffPreviewMode::SideBySide
        && diff_side_by_side_fits(available_width)
    {
        render_diff_content_side_by_side(renderer, lines_slice, &syntax, git_styles, fallback_style)
    } else {
        // Without ANSI styling the row tint and foreground fallback disappear,
        // so keep the marker/line-number gutter as the only remaining add/delete
        // distinction even when the content width is narrow.
        render_diff_content_inline(
            renderer,
            lines_slice,
            &syntax,
            tool_name,
            git_styles,
            ls_styles,
            fallback_style,
            line_number_width,
            show_gutter_probe,
        )
    };
    if can_expand_full && (omitted_lines > 0 || safety_capped) {
        renderer.record_diff_review(vtcode_commons::ui_protocol::DiffReviewAnchor {
            file_path: review_path,
            unified: diff_content.to_owned(),
            omitted_lines: omitted_lines as u64,
            notice: notice.clone(),
        });
        if omitted_lines == 0 {
            // Spec S2.1: safety-cap truncation must advertise expand even when
            // the vertical budget retained every logical row.
            renderer.line(MessageStyle::ToolDetail, &notice)?;
        }
    }
    result
}

/// Syntax of the rows about to be printed.
fn visible_syntax(lines: &[DiffDisplayLine], file_path: &str, git_styles: &GitStyles) -> DiffSyntax {
    if lines.iter().map(|line| line.text.len()).sum::<usize>() > MAX_DIFF_SYNTAX_BYTES {
        return DiffSyntax::default();
    }
    let mut syntax = DiffSyntax::highlight(lines, file_path);
    if !git_styles.context_syntax {
        syntax.retain(|index| lines[index].kind == DiffDisplayKind::Addition);
    }
    syntax
}

/// Turns the omission row into the notice that opens the full review.
fn advertise_full_review(lines: &mut [DiffDisplayLine], notice: &str) {
    for line in lines.iter_mut().filter(|line| line.kind == DiffDisplayKind::Metadata) {
        if parse_omitted_line_count(&line.text).is_some() {
            notice.clone_into(&mut line.text);
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
fn render_diff_content_inline(
    renderer: &mut AnsiRenderer,
    lines_slice: &[DiffDisplayLine],
    syntax: &DiffSyntax,
    tool_name: Option<&str>,
    git_styles: &GitStyles,
    ls_styles: &LsStyles,
    fallback_style: MessageStyle,
    line_number_width: usize,
    show_gutter: bool,
) -> Result<()> {
    let color_enabled = renderer.capabilities().supports_color();
    let target_width = renderer.diff_content_width(fallback_style);
    // Inline TUI sinks word-wrap transcript rows with a hanging gutter indent,
    // so emit logical bodies whole instead of ellipsis-truncating to the
    // measured width. CLI/no-sink renders keep the bounded preview cap.
    let wrap_for_reflow = renderer.prefers_untruncated_output();
    let max_line_width = if wrap_for_reflow {
        DIFF_WRAP_SOURCE_MAX_WIDTH
    } else {
        target_width.map_or(MAX_LINE_LENGTH, |width| width.min(MAX_LINE_LENGTH))
    };
    let mut formatted_buffer = String::with_capacity(256);
    let mut display_buffer = String::with_capacity(256);
    for (index, line) in lines_slice.iter().enumerate() {
        display_buffer.clear();
        let raw_line = diff_display_text(line, line_number_width, show_gutter);
        if raw_line.is_empty() {
            continue;
        }
        if display_width(&raw_line) > max_line_width {
            display_buffer.push_str(&truncate_with_ellipsis(&raw_line, max_line_width, "..."));
        } else {
            display_buffer.push_str(&raw_line);
        }

        if let Some(summary_line) =
            colorize_diff_summary_line(&display_buffer, renderer.capabilities().supports_color())
        {
            render_preview_line(
                renderer,
                &display_buffer,
                Some(&summary_line),
                None,
                false,
                fallback_style,
                Some(fallback_style.style()),
            )?;
            continue;
        }

        let line_style = select_render_line_style(line, &display_buffer, tool_name, git_styles, ls_styles);
        let word_bg = match line.kind {
            DiffDisplayKind::Addition => git_styles.add_word.and_then(|s| s.get_bg_color()),
            DiffDisplayKind::Deletion => git_styles.remove_word.and_then(|s| s.get_bg_color()),
            _ => None,
        };
        // Route add/delete rows through the shared formatter; compact layouts
        // omit the visible gutter while prose falls back to the solid tint.
        let rendered_owned = if color_enabled
            && (!show_gutter || target_width.is_none_or(|width| width >= diff_gutter_width(line_number_width)))
        {
            Some(format_diff_line_with_gutter_to_width(
                line,
                line_style,
                line_number_width,
                word_bg,
                git_styles,
                RowSyntax { segments: syntax.line(index), offset: 0 },
                target_width,
                show_gutter,
                wrap_for_reflow,
                &mut formatted_buffer,
            ))
        } else {
            None
        };

        render_preview_line(
            renderer,
            &display_buffer,
            rendered_owned.filter(|r| {
                // Expandable omission copy in `display_buffer` is authoritative
                // when present; do not let the raw numbered formatter replace it
                // with a path-less variant.
                if display_buffer.contains("review full diff") {
                    false
                } else {
                    *r != display_buffer.as_str()
                }
            }),
            None,
            false,
            fallback_style,
            line_style,
        )?;
    }

    Ok(())
}

/// Render diff display lines as dual-pane (old | new) rows.
///
/// Context lines appear on both sides. Consecutive deletion/addition runs are
/// zipped index-wise. Hunk headers and metadata span the full width.
#[allow(
    clippy::too_many_arguments,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]
fn render_diff_content_side_by_side(
    renderer: &mut AnsiRenderer,
    lines_slice: &[DiffDisplayLine],
    syntax: &DiffSyntax,
    git_styles: &GitStyles,
    fallback_style: MessageStyle,
) -> Result<()> {
    // The right pane shows every unchanged and added line, in order.
    let mut new_side = lines_slice
        .iter()
        .enumerate()
        .filter(|(_, line)| matches!(line.kind, DiffDisplayKind::Context | DiffDisplayKind::Addition))
        .map(|(index, _)| index);
    let rows = side_by_side_rows(lines_slice);
    let line_number_width = diff_display_line_number_width(lines_slice);
    let color_enabled = renderer.capabilities().supports_color();
    let wrap_for_reflow = renderer.prefers_untruncated_output();
    let mut formatted_buffer = String::with_capacity(512);
    let mut display_buffer = String::with_capacity(512);

    // Target pane width: leave room for gutter + divider within the actual
    // content width when terminal sizing is available. Keep the bounded
    // fallback for non-terminal tests and redirected output.
    let total_width = renderer.diff_content_width(fallback_style).unwrap_or(MAX_LINE_LENGTH);
    let pane_width = ((total_width.saturating_sub(3)) / 2).max(20);
    let full_width_limit = if wrap_for_reflow {
        DIFF_WRAP_SOURCE_MAX_WIDTH
    } else {
        total_width.min(MAX_LINE_LENGTH)
    };
    let body_width = pane_width.saturating_sub(pane_gutter_width(line_number_width));
    let rows = rows.into_iter().flat_map(|row| {
        let segments = row
            .right
            .as_ref()
            .and_then(|_| new_side.next())
            .and_then(|index| syntax.line(index));
        let parts = if wrap_for_reflow {
            wrap_side_by_side_row(row, body_width)
        } else {
            vec![row]
        };
        let mut next_offset = 0usize;
        parts.into_iter().map(move |part| {
            let offset = next_offset;
            next_offset += part.right.as_ref().map_or(0, |line| line.text.len());
            (part, RowSyntax { segments, offset })
        })
    });
    for (row, row_syntax) in rows {
        display_buffer.clear();
        let raw_line = format_side_by_side_row_plain_to_width(&row, line_number_width, pane_width);
        if raw_line.is_empty() {
            continue;
        }
        // Source rows are already bounded independently by `pane_width`; do
        // not apply the single-line preview cap to the combined panes on a
        // wide terminal or the right pane would be clipped before styling.
        let was_truncated = row.is_full_width() && display_width(&raw_line) > full_width_limit;
        if was_truncated {
            display_buffer.push_str(&truncate_with_ellipsis(&raw_line, full_width_limit, "..."));
        } else {
            display_buffer.push_str(&raw_line);
        }

        if let Some(summary_line) =
            colorize_diff_summary_line(&display_buffer, renderer.capabilities().supports_color())
        {
            render_preview_line(
                renderer,
                &display_buffer,
                Some(&summary_line),
                None,
                false,
                fallback_style,
                Some(fallback_style.style()),
            )?;
            continue;
        }

        // Side-by-side rows carry their own per-pane ANSI backgrounds.
        // Pass a bg-less override so an empty left/right cell cannot inherit
        // the sibling pane's tint via the line-level style.
        let rendered_owned = if color_enabled && !was_truncated {
            Some(format_side_by_side_row_ansi(
                &row,
                row_syntax,
                line_number_width,
                pane_width,
                git_styles,
                &mut formatted_buffer,
            ))
        } else {
            None
        };

        render_preview_line(
            renderer,
            &display_buffer,
            rendered_owned.filter(|r| *r != display_buffer.as_str()),
            None,
            false,
            fallback_style,
            Some(AnsiStyle::new()),
        )?;
    }

    Ok(())
}

/// Marker, line number, and `│` in front of a pane's source text.
fn pane_gutter_width(number_width: usize) -> usize {
    1 + number_width + 1
}

/// Splits a row whose text is wider than its pane. The transcript cannot reflow
/// paired panes later, so each pane has to wrap before the row is emitted.
fn wrap_side_by_side_row(row: SideBySideRow, body_width: usize) -> Vec<SideBySideRow> {
    let fits =
        |line: &Option<DiffDisplayLine>| line.as_ref().is_none_or(|line| display_width(&line.text) <= body_width);
    if row.is_full_width() || (fits(&row.left) && fits(&row.right)) {
        return vec![row];
    }
    let wrap = |line: Option<DiffDisplayLine>| line.map_or_else(Vec::new, |line| wrap_pane_line(&line, body_width));
    let mut left = wrap(row.left).into_iter();
    let mut right = wrap(row.right).into_iter();
    std::iter::from_fn(|| match (left.next(), right.next()) {
        (None, None) => None,
        (left, right) => Some(SideBySideRow { left, right }),
    })
    .collect()
}

/// Hard-wraps one source line, up to the safety cap. Only the first part keeps
/// the line numbers: a part without a number is a continuation.
pub(super) fn wrap_pane_line(line: &DiffDisplayLine, width: usize) -> Vec<DiffDisplayLine> {
    let text = truncate_chars_to_width(&line.text, DIFF_WRAP_SOURCE_MAX_WIDTH);
    let mut parts = Vec::new();
    let mut rest = text.as_str();
    let mut start = 0usize;
    loop {
        let fitting = truncate_chars_to_width(rest, width).len();
        // A glyph wider than the pane still has to advance.
        let taken = fitting.max(rest.chars().next().map_or(0, char::len_utf8));
        let (chunk, tail) = rest.split_at(taken);
        let end = start + taken;
        let first = start == 0;
        let mut part = DiffDisplayLine::body(
            line.kind,
            line.old_line.filter(|_| first),
            line.new_line.filter(|_| first),
            chunk.to_owned(),
        );
        part.changed = line
            .changed
            .iter()
            .map(|&(from, to)| (from.max(start), to.min(end)))
            .filter(|(from, to)| from < to)
            .map(|(from, to)| (from - start, to - start))
            .collect();
        parts.push(part);
        start = end;
        rest = tail;
        if rest.is_empty() {
            return parts;
        }
    }
}

/// Marker and number shown in a pane's gutter; both blank on a continuation.
fn pane_gutter(line: &DiffDisplayLine) -> (char, String) {
    let (marker, number) = match line.kind {
        DiffDisplayKind::Addition => ('+', line.new_line),
        DiffDisplayKind::Deletion => ('-', line.old_line),
        _ => (' ', line.new_line.or(line.old_line)),
    };
    number.map_or((' ', String::new()), |number| (marker, number.to_string()))
}

/// Plain-text dual-pane row for fallback / truncation.
fn format_side_by_side_row_plain_to_width(row: &SideBySideRow, number_width: usize, pane_width: usize) -> String {
    if row.is_full_width() {
        return row.left.as_ref().map(|l| l.text.clone()).unwrap_or_default();
    }
    let left = pane_cell_plain(row.left.as_ref(), number_width, pane_width);
    let right = pane_cell_plain(row.right.as_ref(), number_width, pane_width);
    format!("{left}│{right}")
}

fn pane_cell_plain(line: Option<&DiffDisplayLine>, number_width: usize, pane_width: usize) -> String {
    let Some(line) = line else {
        return " ".repeat(pane_width);
    };
    let (marker, no) = pane_gutter(line);
    let body_width = pane_width.saturating_sub(pane_gutter_width(number_width));
    let body = truncate_chars_to_width(&line.text, body_width);
    let pad = body_width.saturating_sub(display_width(&body));
    format!("{marker}{no:>number_width$}│{body}{}", " ".repeat(pad))
}

/// ANSI-styled dual-pane row with per-pane backgrounds.
pub(crate) fn format_side_by_side_row_ansi<'a>(
    row: &SideBySideRow,
    syntax: RowSyntax<'_>,
    number_width: usize,
    pane_width: usize,
    git_styles: &GitStyles,
    out: &'a mut String,
) -> &'a str {
    out.clear();
    use std::fmt::Write as _;
    let reset_background = diff_background_reset(git_styles);

    if row.is_full_width() {
        let text = row.left.as_ref().map(|l| l.text.as_str()).unwrap_or("");
        let _ = write!(out, "{Reset}");
        let style = row.left.as_ref().and_then(|line| match line.kind {
            DiffDisplayKind::HunkHeader => git_styles.hunk,
            DiffDisplayKind::Metadata if line.text.starts_with("--- ") => git_styles.file_old,
            DiffDisplayKind::Metadata if line.text.starts_with("+++ ") => git_styles.file_new,
            DiffDisplayKind::Metadata => git_styles.header,
            _ => None,
        });
        if let Some(style) = style {
            let _ = write!(out, "{style}");
        }
        out.push_str(text);
        let _ = write!(out, "{Reset}");
        return out.as_str();
    }

    let left = format_side_by_side_pane_ansi(row.left.as_ref(), syntax, number_width, pane_width, git_styles);
    let right = format_side_by_side_pane_ansi(row.right.as_ref(), syntax, number_width, pane_width, git_styles);
    // Start the row with a full reset + default bg so nothing carries over
    // from the previous line.
    out.push_str(reset_background);
    out.push_str(&left);
    let divider = AnsiStyle::new().fg_color(Some(anstyle::Color::Ansi(AnsiColor::BrightBlack)));
    let _ = write!(out, "{divider}│{reset_background}");
    out.push_str(&right);
    // End with full reset so the next line starts clean.
    let _ = write!(out, "\x1b[0m");
    out.as_str()
}

fn diff_background_reset(git_styles: &GitStyles) -> &'static str {
    if git_styles.add.as_ref().is_some_and(|style| style.get_bg_color().is_some()) {
        "\x1b[0m\x1b[49m"
    } else {
        "\x1b[0m"
    }
}

fn format_side_by_side_pane_ansi(
    line: Option<&DiffDisplayLine>,
    syntax: RowSyntax<'_>,
    number_width: usize,
    pane_width: usize,
    git_styles: &GitStyles,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(pane_width + 16);
    let Some(line) = line else {
        // SGR 49 = default background. More reliable than SGR 0 (full reset)
        // for clearing an inherited tint in color-capable terminal parsers;
        // ANSI16 stays foreground-only and needs only the full reset.
        out.push_str(diff_background_reset(git_styles));
        out.push_str(&" ".repeat(pane_width));
        return out;
    };
    let base_style = select_line_style_for_kind(line, git_styles);
    let bg = base_style.and_then(|s| s.get_bg_color());
    let word_bg = match line.kind {
        DiffDisplayKind::Addition => git_styles.add_word.and_then(|s| s.get_bg_color()),
        DiffDisplayKind::Deletion => git_styles.remove_word.and_then(|s| s.get_bg_color()),
        _ => None,
    };
    let (marker, no) = pane_gutter(line);

    // One continuous tint through the whole pane: marker + number + │ + body
    // + pad. No Reset between cells — that would carve out an unstyled gutter
    // strip next to the coloured body.
    let marker_style = match marker {
        '+' => AnsiStyle::new().fg_color(Some(git_styles.addition_fg)).bg_color(bg),
        '-' => AnsiStyle::new().fg_color(Some(git_styles.deletion_fg)).bg_color(bg),
        _ => AnsiStyle::new().fg_color(Some(git_styles.gutter_fg)).bg_color(bg),
    };
    // Avoid DIM: its attenuation is terminal-dependent and can fail contrast
    // against the stronger intraline background.
    let gutter_style = AnsiStyle::new().fg_color(Some(git_styles.gutter_fg)).bg_color(bg);
    // The syntax belongs to the new side; deleted text stays neutral.
    let syntax = match line.kind {
        DiffDisplayKind::Deletion => RowSyntax::default(),
        _ => syntax,
    };
    let body_style = match line.kind {
        DiffDisplayKind::Addition => git_styles.add.unwrap_or_default(),
        DiffDisplayKind::Deletion => git_styles.remove.unwrap_or_default(),
        _ => AnsiStyle::new().bg_color(bg),
    };

    let _ = write!(out, "{marker_style}{marker}");
    let _ = write!(out, "{gutter_style}{no:>number_width$}│");
    let body_width = pane_width.saturating_sub(pane_gutter_width(number_width));
    let truncated = display_width(&line.text) > body_width;
    let body = truncate_chars_to_width(&line.text, body_width);
    // Skip chips on truncated rows — `changed` offsets are into the original
    // text and would highlight the wrong slice after truncation.
    let word_ranges: &[(usize, usize)] = if truncated { &[] } else { &line.changed };
    match highlight_diff_content(&body, body_style, syntax, word_ranges, word_bg) {
        Some(hl) => {
            out.push_str(&hl);
        }
        None => {
            let _ = write!(out, "{body_style}{body}");
        }
    }
    // Pad to exact remaining cells so the pane stays aligned.
    // Track used width in display cells, not chars, to handle wide glyphs.
    let mut used = pane_gutter_width(number_width);
    for ch in body.chars() {
        used += vtcode_commons::display_width::char_display_width_or(ch, 1);
    }
    let pad = pane_width.saturating_sub(used);
    if pad > 0 {
        let _ = write!(out, "{body_style}{}", " ".repeat(pad));
    }
    // End the pane with a reset so the next pane starts clean.
    let _ = write!(out, "{Reset}");
    out
}

/// Truncate to at most `max_width` display cells without an ellipsis marker.
fn truncate_chars_to_width(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    let mut out = String::with_capacity(text.len());
    let mut used = 0usize;
    for ch in text.chars() {
        let w = vtcode_commons::display_width::char_display_width_or(ch, 1);
        if used + w > max_width {
            break;
        }
        out.push(ch);
        used += w;
    }
    out
}

pub(crate) fn select_line_style_for_kind(line: &DiffDisplayLine, git_styles: &GitStyles) -> Option<AnsiStyle> {
    match line.kind {
        DiffDisplayKind::Addition => git_styles.add,
        DiffDisplayKind::Deletion => git_styles.remove,
        _ => None,
    }
}
