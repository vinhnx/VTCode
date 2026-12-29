use ratatui::prelude::*;
use vtcode_commons::diff_paths::{is_diff_addition_line, is_diff_deletion_line};

use super::super::super::style::{ratatui_color_from_ansi, ratatui_pty_style_from_inline, ratatui_style_from_inline};
use super::super::super::types::{InlineLinkRange, InlineMessageKind};
use super::super::message::RenderedTranscriptLink;
use super::super::{Session, TranscriptLine, render, text_utils};
use super::helpers::{
    diff_row_bg, has_summary_prefix, is_diff_row_spans, is_tree_detail_text, parse_tool_call_prefix,
    push_spacing_blanks, push_spacing_transcript_lines, split_tool_spans,
};
use crate::tui::config::constants::ui;

/// Whether spans form a diff row (header or body), including the
/// foreground-only fallback.
/// Shared via `helpers::is_diff_row_spans` so reflow and formatting agree.
fn is_diff_row(spans: &[Span<'_>]) -> bool {
    is_diff_row_spans(spans)
}
/// Pad a tinted diff row with bg-colored spaces to the full viewport width.
///
/// Non-diff rows are left at exact content width (no right border/padding).
/// Foreground-only fallback rows (no bg) need no padding by design.
fn pad_diff_row_to_width(line: &mut Line<'static>, max_width: usize) {
    let Some(bg) = diff_row_bg(&line.spans) else {
        return;
    };
    let width: usize = line.spans.iter().map(Span::width).sum();
    let padding = max_width.saturating_sub(width);
    if padding == 0 {
        return;
    }
    line.spans.push(Span::styled(" ".repeat(padding), Style::default().bg(bg)));
}

/// Narrowest source column a wrapped diff row may have: one wide glyph.
const MIN_WRAPPED_DIFF_BODY_WIDTH: usize = 2;

/// Byte offset at which the source text of a diff row starts.
///
/// Covers the numbered gutter (`+12 │ `, also on untinted context rows), the
/// separated `12 + ` form, the marker-only shape, and the blank marker cell of
/// compact tinted rows.
/// `None` for rows that are not part of a diff.
fn diff_source_offset(spans: &[Span<'_>], line_text: &str) -> Option<usize> {
    let trimmed = line_text.trim_start_matches(' ');
    let unmarked = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    let numbered = unmarked.trim_start_matches(' ');
    let after_number = numbered.trim_start_matches(|character: char| character.is_ascii_digit());
    if after_number.len() < numbered.len() {
        if let Some(source) = after_number.strip_prefix(" │ ") {
            return Some(line_text.len() - source.len());
        }
        let separated = after_number.trim_start_matches(' ');
        if separated.len() < after_number.len()
            && let Some(source) = separated.strip_prefix(['+', '-']).filter(|source| source.starts_with(' '))
        {
            return Some(line_text.len() - source.trim_start_matches(' ').len());
        }
    }
    if !is_diff_row(spans) {
        return None;
    }
    if is_diff_addition_line(trimmed) || is_diff_deletion_line(trimmed) {
        return Some(line_text.len() - unmarked.len());
    }
    (line_text.starts_with(' ') && diff_row_bg(spans).is_some()).then_some(1)
}

/// Split `spans` at byte `offset` of their joined text.
///
/// `offset` must be a character boundary of that text.
fn split_spans_at(spans: Vec<Span<'static>>, offset: usize) -> (Vec<Span<'static>>, Vec<Span<'static>>) {
    let mut head = Vec::new();
    let mut tail = Vec::new();
    let mut start = 0usize;
    for span in spans {
        let end = start + span.content.len();
        if end <= offset {
            head.push(span);
        } else if start >= offset {
            tail.push(span);
        } else {
            let (before, after) = span.content.split_at(offset - start);
            head.push(Span::styled(before.to_owned(), span.style));
            tail.push(Span::styled(after.to_owned(), span.style));
        }
        start = end;
    }
    (head, tail)
}

impl Session {
    /// Wrap content without block borders (no leading/trailing `│`).
    ///
    /// Tool blocks render borderless so task trees and command summaries never
    /// show trailing/leading pipe framing; tree `│` inside task content is
    /// semantic hierarchy and is preserved.
    fn wrap_block_lines_no_right_border(
        &self,
        first_prefix: &str,
        continuation_prefix: &str,
        content: Vec<Span<'static>>,
        max_width: usize,
        border_style: Style,
    ) -> Vec<Line<'static>> {
        if max_width < 2 {
            return vec![Line::from(first_prefix.to_string()).style(border_style)];
        }

        let first_prefix_width = text_utils::display_width(first_prefix);
        let continuation_prefix_width = text_utils::display_width(continuation_prefix);
        let prefix_width = first_prefix_width.max(continuation_prefix_width);
        let content_width = max_width.saturating_sub(prefix_width);

        if max_width == usize::MAX {
            let mut spans = vec![Span::styled(first_prefix.to_owned(), border_style)];
            spans.extend(content);
            return vec![Line::from(spans)];
        }

        // Wrapping removes the original marker from continuation fragments,
        // so keep the source row's tint before turning the spans into lines.
        let content_diff_bg = diff_row_bg(&content);

        let line_text = content.iter().map(|span| span.content.as_ref()).collect::<String>();
        // Wrap only the source text of a diff row, with the gutter width
        // reserved, so continuation rows hang under the source and never grow
        // past the viewport, where their last cells would be clipped.
        let diff_hang = diff_source_offset(&content, &line_text).and_then(|offset| {
            let gutter_width = text_utils::display_width(&line_text[..offset]);
            let body_width = max_width.saturating_sub(first_prefix_width + gutter_width);
            (body_width >= MIN_WRAPPED_DIFF_BODY_WIDTH).then_some((offset, gutter_width, body_width))
        });
        let (mut diff_gutter, content, content_width) = match diff_hang {
            Some((offset, _, body_width)) => {
                let (gutter, body) = split_spans_at(content, offset);
                (gutter, body, body_width)
            }
            // A row that fits has no continuation to reserve a prefix for.
            None if first_prefix_width + text_utils::display_width(&line_text) <= max_width => {
                (Vec::new(), content, max_width.saturating_sub(first_prefix_width))
            }
            None => (Vec::new(), content, content_width),
        };
        let diff_continuation = diff_hang.map(|(_, width, _)| " ".repeat(first_prefix_width + width));
        let continuation_prefix = diff_continuation.as_deref().unwrap_or(continuation_prefix);
        let tree_continuation_prefix = diff_hang
            .is_none()
            .then(|| text_utils::compact_tree_continuation_prefix(&line_text))
            .flatten();
        let content_line = Line::from(content);
        // URL-aware wrapping historically reused the first span's style for
        // every fragment. That makes a path-bearing command header inherit
        // the status-colored bullet. Preserve header spans through the normal
        // style-aware wrapper; URL-aware wrapping remains useful for output.
        let mut wrapped = if let Some(prefix) = tree_continuation_prefix {
            text_utils::wrap_line_with_hanging_prefix(content_line, content_width, &prefix)
        } else if line_is_tool_command_header(&content_line) {
            text_utils::wrap_line(content_line, content_width)
        } else {
            self.wrap_line(content_line, content_width)
        };
        if wrapped.is_empty() {
            wrapped.push(Line::default());
        }

        // Add the gutter prefix to each wrapped line
        for (idx, line) in wrapped.iter_mut().enumerate() {
            // Diff rows keep their tinted band edge-to-edge: paint the gutter
            // prefixes with the row bg so wrapped rows don't start with an
            // unpainted strip.
            let row_diff_bg = content_diff_bg.or_else(|| diff_row_bg(&line.spans));
            let mut gutter_style = border_style;
            if let Some(bg) = row_diff_bg {
                gutter_style = gutter_style.bg(bg);
            }
            let active_prefix = if idx == 0 { first_prefix } else { continuation_prefix };
            let mut new_spans = vec![Span::styled(active_prefix.to_owned(), gutter_style)];

            // The gutter was held back from wrapping; it belongs to the first row.
            if idx == 0 {
                new_spans.append(&mut diff_gutter);
            }

            new_spans.append(&mut line.spans);
            line.spans = new_spans;
        }

        // Diff rows extend their tinted band to the full viewport width so
        // short rows don't end mid-line. Non-diff rows keep exact content
        // width (no right border/padding by design).
        if max_width != usize::MAX {
            for line in wrapped.iter_mut() {
                pad_diff_row_to_width(line, max_width);
            }
        }

        wrapped
    }

    /// Reflow tool output lines with appropriate formatting
    ///
    /// Tool blocks are visually grouped with:
    /// - Consistent indentation (2 spaces)
    /// - Dimmed styling for less visual weight
    /// - Optional spacing after tool block ends
    pub(super) fn reflow_tool_lines(&self, index: usize, width: u16) -> Vec<Line<'static>> {
        let Some(line) = self.lines.get(index) else {
            return vec![Line::default()];
        };

        let max_width = if width == 0 { usize::MAX } else { width as usize };

        let border_style = self.styles.border_style();

        // Check if this is the start of a tool block
        let prev_is_tool = if index > 0 {
            self.lines
                .get(index - 1)
                .map(|prev| prev.kind == InlineMessageKind::Tool)
                .unwrap_or(false)
        } else {
            false
        };
        let is_start = !prev_is_tool;

        let next_is_tool = self.lines.get(index + 1).is_some_and(|next| {
            if next.kind == InlineMessageKind::Tool {
                return true;
            }
            // A Tool header followed by its Info tree details (e.g. "• Search code"
            // -> "  └ File types:") should be treated as a single visual block
            // without an extra blank line between header and details.
            if next.kind == InlineMessageKind::Info {
                let text: String = next.segments.iter().map(|s| s.text.as_str()).collect();
                if is_tree_detail_text(&text) {
                    return true;
                }
            }
            false
        });
        let is_end = !next_is_tool;

        let mut lines = Vec::new();

        // Visual separator at the start of a tool block. Single ownership: the
        // previous block suppresses its trailing gap before tool blocks (see
        // `next_is_tool_block`), so this top gap is the only one.
        if is_start && self.should_add_tool_block_top_spacing(index) {
            push_spacing_blanks(&mut lines, self.tool_block_spacing());
        }

        let content = render::render_tool_segments(self, line);
        let split_lines = split_tool_spans(content);
        let summary_prefix = ui::INLINE_TOOL_HEADER_GUTTER;
        let summary_continuation = ui::INLINE_TOOL_HEADER_CONTINUATION;
        let detail_prefix = ui::INLINE_TOOL_DETAIL_GUTTER;
        let detail_continuation = ui::INLINE_TOOL_DETAIL_CONTINUATION;
        let detail_border_style = border_style.add_modifier(Modifier::DIM);

        for line_spans in split_lines {
            let line_text: String = line_spans.iter().map(|span| span.content.as_ref()).collect();
            let is_summary = has_summary_prefix(&line_text);
            if is_summary {
                // Style the tool call prefix ("• <Action>") with tool-specific ANSI color + bold.
                let mut styled_spans = Vec::with_capacity(line_spans.len() + 1);
                for (i, span) in line_spans.into_iter().enumerate() {
                    if i == 0 {
                        let text = span.content.clone().into_owned();
                        let style = span.style;
                        if let Some((action, prefix)) = parse_tool_call_prefix(&text) {
                            let mut bullet_style = style.remove_modifier(Modifier::DIM);
                            if bullet_style.fg.is_none() {
                                if let Some(c) = self.theme.foreground.map(ratatui_color_from_ansi) {
                                    bullet_style = bullet_style.fg(c);
                                }
                            }
                            if bullet_style.bg.is_none() {
                                if let Some(c) = self.theme.background.map(ratatui_color_from_ansi) {
                                    bullet_style = bullet_style.bg(c);
                                }
                            }
                            let action_start = prefix.len() - action.len();
                            styled_spans.push(Span::styled(prefix[..action_start].to_owned(), bullet_style));
                            styled_spans.push(Span::styled(action.to_owned(), self.tool_header_verb_style(style)));
                            let rest = &text[prefix.len()..];
                            if !rest.is_empty() {
                                styled_spans.push(Span::styled(rest.to_owned(), self.tool_header_body_style()));
                            }
                        } else {
                            styled_spans.push(Span::styled(text, style.remove_modifier(Modifier::DIM)));
                        }
                    } else {
                        styled_spans.push(Span::styled(
                            span.content.into_owned(),
                            self.opaque_tool_header_text_style(span.style),
                        ));
                    }
                }
                lines.extend(self.wrap_block_lines_no_right_border(
                    summary_prefix,
                    summary_continuation,
                    styled_spans,
                    max_width,
                    border_style,
                ));
            } else {
                // Detail rows are nested under their header with an extra indent,
                // and wrapped lines keep the tree marker aligned via hanging
                // indent. No right-side padding borders.
                let mut detail_spans = line_spans;
                // Task-tree rows stay subdued so hierarchy reads as secondary to
                // the tool header and its command output; ordinary exec output
                // renders at normal intensity. Diff rows keep their explicit
                // base/chip styling untouched.
                let is_tree_row = {
                    let trimmed = line_text.trim_start();
                    trimmed.starts_with("└ ") || trimmed.starts_with("├ ") || trimmed.starts_with("│ ")
                };
                if is_tree_row && !is_diff_row(&detail_spans) {
                    for span in &mut detail_spans {
                        span.style = span.style.add_modifier(Modifier::DIM);
                    }
                }
                for span in &mut detail_spans {
                    if let Some(style) = self.exit_status_row_style(span.content.as_ref()) {
                        span.style = style;
                    }
                }
                lines.extend(self.wrap_block_lines_no_right_border(
                    detail_prefix,
                    detail_continuation,
                    detail_spans,
                    max_width,
                    detail_border_style,
                ));
            }
        }

        // Spacing after a tool block for clean separation (single ownership:
        // the next tool-block start suppresses its own top gap inside chains).
        if is_end {
            push_spacing_blanks(&mut lines, self.tool_block_spacing());
        }

        if lines.is_empty() {
            lines.push(Line::default());
        }

        lines
    }

    /// Contiguous PTY-block range containing `index`, or `None` when `index`
    /// is not a PTY line.
    fn pty_block_range(&self, index: usize) -> Option<(usize, usize)> {
        if self.lines.get(index)?.kind != InlineMessageKind::Pty {
            return None;
        }

        let mut start = index;
        while start > 0 {
            let Some(previous) = self.lines.get(start - 1) else {
                break;
            };
            if previous.kind != InlineMessageKind::Pty {
                break;
            }
            start -= 1;
        }

        let mut end = index;
        while end + 1 < self.lines.len() {
            let Some(next) = self.lines.get(end + 1) else {
                break;
            };
            if next.kind != InlineMessageKind::Pty {
                break;
            }
            end += 1;
        }

        Some((start, end))
    }

    /// Check whether any line in `[start, end]` carries non-blank text.
    fn pty_block_has_content_in(&self, start: usize, end: usize) -> bool {
        let Some(range) = self.lines.get(start..=end) else {
            tracing::warn!("invalid range: start={start}, end={end}, len={}", self.lines.len());
            return false;
        };
        range
            .iter()
            .any(|line| line.segments.iter().any(|segment| !segment.text.trim().is_empty()))
    }

    /// Check if a PTY block has actual content.
    ///
    /// The answer is identical for every line of the same block. A non-blank
    /// line answers for its whole block without scanning, which keeps per-line
    /// reflow of large captures near-linear instead of quadratic.
    fn pty_block_has_content(&self, index: usize) -> bool {
        if self
            .lines
            .get(index)
            .is_some_and(|line| line.segments.iter().any(|segment| !segment.text.trim().is_empty()))
        {
            return true;
        }

        let Some((start, end)) = self.pty_block_range(index) else {
            return false;
        };
        self.pty_block_has_content_in(start, end)
    }

    /// Whether the PTY line at `index` is a `│` continuation of a command
    /// header (`• Ran ...` wrapped across `│` lines).
    ///
    /// Continuations render with the uniform header body style so a wrapped
    /// multiline command matches single-line Tool headers instead of
    /// inheriting shell token colors. The backward chain stops at output rows
    /// so genuine `│`-prefixed program output keeps its PTY styling.
    fn pty_is_header_continuation(&self, index: usize) -> bool {
        let line = match self.lines.get(index) {
            Some(line) if line.kind == InlineMessageKind::Pty => line,
            _ => return false,
        };
        let mut text = String::new();
        for segment in &line.segments {
            text.push_str(&render::strip_ansi_codes(&segment.text));
        }
        // Header wrapping uses the exact `  │ ` prefix. A later program
        // output row may itself begin with `│` after the four-space output
        // gutter; accepting any trimmed pipe would misclassify that output
        // when it follows a wrapped header.
        if !text.starts_with("  │ ") {
            return false;
        }
        let mut cursor = index;
        loop {
            cursor = match cursor.checked_sub(1) {
                Some(previous) => previous,
                None => return false,
            };
            let previous = match self.lines.get(cursor) {
                Some(previous) if previous.kind == InlineMessageKind::Pty => previous,
                _ => return false,
            };
            let mut previous_text = String::new();
            for segment in &previous.segments {
                previous_text.push_str(&render::strip_ansi_codes(&segment.text));
            }
            if parse_tool_call_prefix(&previous_text).is_some() {
                return true;
            }
            if !previous_text.starts_with("  │ ") {
                return false;
            }
        }
    }

    /// Reflow PTY output lines with appropriate borders and formatting
    pub(crate) fn reflow_pty_lines(&self, index: usize, width: u16) -> Vec<TranscriptLine> {
        let Some(line) = self.lines.get(index) else {
            return vec![TranscriptLine::default()];
        };

        let max_width = if width == 0 { usize::MAX } else { width as usize };

        let prev_is_pty = index
            .checked_sub(1)
            .and_then(|prev| self.lines.get(prev))
            .map(|prev| prev.kind == InlineMessageKind::Pty)
            .unwrap_or(false);
        let is_start = !prev_is_pty;

        // A non-blank block start proves the block has content, so the full
        // block scan below can be skipped on the hottest path.
        let line_is_blank = line.segments.iter().all(|segment| segment.text.trim().is_empty());
        if (line_is_blank || !is_start) && !self.pty_block_has_content(index) {
            return Vec::new();
        }

        let border_style = self.styles.border_style();

        let is_end = !self
            .lines
            .get(index + 1)
            .is_some_and(|next| next.kind == InlineMessageKind::Pty);

        let mut lines = Vec::with_capacity(line.segments.len());

        let mut combined = String::with_capacity(line.segments.iter().map(|s| s.text.len()).sum());
        for segment in &line.segments {
            combined.push_str(segment.text.as_str());
        }
        if is_start && combined.trim().is_empty() {
            return Vec::new();
        }

        // Render body content - strip ANSI codes to ensure plain text output.
        // Use the session PTY fallback chain (pty_body -> tool_body -> foreground)
        // and apply a consistent dimmed style for terminal output.
        let pty_fallback = self.text_fallback(InlineMessageKind::Pty).or(self.theme.foreground);

        // Command headers (`• Ran ...`) and their wrapped `│` continuations
        // render like single-line Tool headers: a bold verb that carries a
        // failure or warning color, and a uniform non-bold body. Shell token
        // colors never leak in, so a
        // wrapped multiline command matches a single-line row instead of
        // going bold on continuations.
        // Every PTY line can begin a new tool command. `is_start` only marks
        // the beginning of the surrounding PTY block, so using it here would
        // incorrectly dim commands that follow an earlier command's output.
        let is_command_header = parse_tool_call_prefix(&combined).is_some();
        let is_header_continuation = !is_command_header && self.pty_is_header_continuation(index);

        let mut body_spans = Vec::with_capacity(line.segments.len() + 1);
        if is_command_header {
            // A streamed header can arrive as one status-colored segment or
            // as shell-highlighted `•`/verb/body segments. Split the full
            // text once so the body is always uniform: keep the status color
            // on the verb and never let it leak into the command.
            let mut header_text = String::with_capacity(combined.len());
            for segment in &line.segments {
                header_text.push_str(&render::strip_ansi_codes(&segment.text));
            }
            if let Some((action, prefix)) = parse_tool_call_prefix(&header_text) {
                let fg = self.theme.foreground.map(ratatui_color_from_ansi);
                let bg = self.theme.background.map(ratatui_color_from_ansi);

                let mut bullet_style = line
                    .segments
                    .first()
                    .map(|segment| {
                        ratatui_style_from_inline(&segment.style, pty_fallback).remove_modifier(Modifier::DIM)
                    })
                    .unwrap_or_default();
                if bullet_style.fg.is_none() {
                    if let Some(c) = fg {
                        bullet_style = bullet_style.fg(c);
                    }
                }
                if bullet_style.bg.is_none() {
                    if let Some(c) = bg {
                        bullet_style = bullet_style.bg(c);
                    }
                }
                let bullet = &prefix[..prefix.len() - action.len()];
                body_spans.push(Span::styled(bullet.to_owned(), bullet_style));

                body_spans.push(Span::styled(action.to_owned(), self.tool_header_verb_style(bullet_style)));

                let rest = &header_text[prefix.len()..];
                if !rest.is_empty() {
                    body_spans.push(Span::styled(rest.to_owned(), self.tool_header_body_style()));
                }
            } else {
                for segment in &line.segments {
                    let stripped_text = render::strip_ansi_codes(&segment.text);
                    body_spans.push(Span::styled(
                        stripped_text.into_owned(),
                        self.opaque_tool_header_text_style(ratatui_style_from_inline(&segment.style, pty_fallback)),
                    ));
                }
            }
        } else {
            let header_body = is_header_continuation.then(|| self.tool_header_body_style());
            for segment in &line.segments {
                let stripped_text = render::strip_ansi_codes(&segment.text);
                let style = match header_body {
                    Some(body) => body,
                    None => ratatui_pty_style_from_inline(&segment.style, pty_fallback),
                };
                body_spans.push(Span::styled(stripped_text.into_owned(), style));
            }
        }

        let body_prefix = ui::INLINE_PTY_BODY_GUTTER;
        let continuation_prefix = text_utils::pty_wrapped_continuation_prefix(body_prefix, combined.as_str());
        lines.extend(self.wrap_block_lines_no_right_border(
            body_prefix,
            continuation_prefix.as_str(),
            body_spans,
            max_width,
            border_style,
        ));

        if lines.is_empty() {
            lines.push(Line::default());
        }

        if is_end {
            push_spacing_blanks(&mut lines, self.tool_block_spacing());
        }

        let mut transcript_lines =
            build_pty_transcript_lines(lines, &line.link_ranges, body_prefix, continuation_prefix.as_str());
        // Single ownership, as for tool blocks above: the previous block
        // suppresses its trailing gap before PTY blocks, so this top gap is
        // the only one.
        if is_start && self.should_add_tool_block_top_spacing(index) {
            let spacing = self.tool_block_spacing();
            let mut spaced = Vec::with_capacity(transcript_lines.len() + spacing);
            push_spacing_transcript_lines(&mut spaced, spacing);
            spaced.append(&mut transcript_lines);
            transcript_lines = spaced;
        }
        transcript_lines
    }
}

fn build_pty_transcript_lines(
    lines: Vec<Line<'static>>,
    link_ranges: &[InlineLinkRange],
    first_prefix: &str,
    continuation_prefix: &str,
) -> Vec<TranscriptLine> {
    let mut combined_offset = 0usize;
    let mut transcript_lines = Vec::with_capacity(lines.len());

    for (index, line) in lines.into_iter().enumerate() {
        let prefix = if index == 0 { first_prefix } else { continuation_prefix };
        let full_text: String = line.spans.iter().map(|span| span.content.as_ref()).collect();
        let body_text = full_text.trim_prefix(prefix);
        let body_end = combined_offset + body_text.len();
        let mut explicit_links = Vec::new();

        for link in link_ranges {
            let start = link.start.max(combined_offset);
            let end = link.end.min(body_end);
            if start >= end {
                continue;
            }

            let local_start = start - combined_offset;
            let local_end = end - combined_offset;
            let start_col = text_utils::display_width(prefix) + text_utils::display_width(&body_text[..local_start]);
            let width = text_utils::display_width(&body_text[local_start..local_end]);
            if width == 0 {
                continue;
            }

            explicit_links.push(RenderedTranscriptLink {
                start: prefix.len() + local_start,
                end: prefix.len() + local_end,
                start_col,
                width,
                target: link.target.clone(),
            });
        }

        transcript_lines.push(TranscriptLine { line, explicit_links });
        combined_offset = body_end;
    }

    transcript_lines
}

fn line_is_tool_command_header(line: &Line<'_>) -> bool {
    let text: String = line.spans.iter().map(|span| span.content.as_ref()).collect();
    let stripped = text_utils::strip_ansi_codes(&text);
    parse_tool_call_prefix(stripped.trim_start()).is_some()
}

#[cfg(test)]
mod tests;
