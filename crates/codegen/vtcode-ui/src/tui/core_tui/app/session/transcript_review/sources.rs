//! Review source collection, and the rows of one block as text or styled lines.

use std::ops::ControlFlow;

use super::*;

pub(crate) fn collect_review_sources(session: &Session) -> Vec<ReviewSource> {
    let core_len = session.core.lines.len();
    let review_revisions = session.core.review_message_revisions();
    let first_core_key = session.core.evicted_message_count;
    let activity_lines = session
        .compact_activity_entries
        .iter()
        .map(|entry| entry.line_index)
        .collect::<HashSet<_>>();
    let tool_source = |block_index: usize| {
        let block = &session.tool_output_blocks[block_index];
        ReviewSource {
            key: ReviewBlockKey::Tool(block.id),
            stamp: ReviewStamp { own: block.id, ..ReviewStamp::default() },
            kind: ReviewSourceKind::Tool(block_index),
        }
    };
    let mut anchored_blocks = HashMap::<usize, Vec<usize>>::with_capacity(session.tool_output_blocks.len());
    let mut positioned_orphans = Vec::<(usize, usize)>::new();

    for (block_index, block) in session.tool_output_blocks.iter().enumerate() {
        let Some(anchor) = block.anchor_line else {
            if let Some(recorded_at_line) = block.recorded_at_line {
                positioned_orphans.push((recorded_at_line, block_index));
            }
            continue;
        };
        // The app session sets this line from a per-call identity marker (or
        // from the live PTY header). Never reverse-match the rendered command
        // text here: identical commands are valid consecutive calls, and rich
        // wrapping can legitimately change their visible text.
        anchored_blocks.entry(anchor).or_default().push(block_index);
    }
    positioned_orphans.sort_unstable();

    let mut used_blocks = HashSet::with_capacity(session.tool_output_blocks.len());
    let mut sources = Vec::with_capacity(core_len + session.tool_output_blocks.len());
    let mut index = 0usize;
    let mut next_positioned_orphan = 0usize;
    while index < core_len {
        while let Some(&(recorded_at_line, block_index)) = positioned_orphans.get(next_positioned_orphan)
            && recorded_at_line <= index
        {
            sources.push(tool_source(block_index));
            used_blocks.insert(block_index);
            next_positioned_orphan += 1;
        }

        if let Some(block_indices) = anchored_blocks.get(&index) {
            for &block_index in block_indices {
                sources.push(tool_source(block_index));
                used_blocks.insert(block_index);
            }
            index = tool_output_body_end(session, index, &anchored_blocks);
        } else {
            let [before, own, after] = review_revisions[index];
            sources.push(ReviewSource {
                key: ReviewBlockKey::Core(first_core_key + index),
                stamp: ReviewStamp {
                    before,
                    own,
                    after,
                    activity: activity_lines.contains(&index),
                },
                kind: ReviewSourceKind::Core(index),
            });
            index += 1;
        }
    }

    for &(_, block_index) in positioned_orphans.iter().skip(next_positioned_orphan) {
        sources.push(tool_source(block_index));
        used_blocks.insert(block_index);
    }

    for block_index in 0..session.tool_output_blocks.len() {
        if !used_blocks.contains(&block_index) {
            sources.push(tool_source(block_index));
        }
    }

    sources
}

pub(crate) fn rendered_message_text(session: &Session, index: usize) -> String {
    let Some(line) = session.core.lines.get(index) else {
        return String::new();
    };
    if let Some(activity) = session.compact_activity_for_line(index) {
        return activity.display_text();
    }
    session
        .core
        .render_message_spans_for_line(line)
        .into_iter()
        .map(|span| strip_ansi_codes(span.content.as_ref()).into_owned())
        .collect()
}

pub(crate) fn tool_output_body_end(
    session: &Session,
    anchor: usize,
    anchored_blocks: &HashMap<usize, Vec<usize>>,
) -> usize {
    let Some(anchor_line) = session.core.lines.get(anchor) else {
        return anchor.saturating_add(1);
    };
    let anchor_kind = anchor_line.kind;
    let mut end = anchor.saturating_add(1);
    while let Some(line) = session.core.lines.get(end) {
        // A following PTY/Tool line may be the next command's live output,
        // not detail belonging to this summary. Identity anchors are the
        // unambiguous boundary; text and message kind alone are not.
        if anchored_blocks.contains_key(&end) {
            break;
        }
        let belongs_to_tool = match anchor_kind {
            InlineMessageKind::Pty => line.kind == InlineMessageKind::Pty,
            InlineMessageKind::Tool => matches!(line.kind, InlineMessageKind::Tool | InlineMessageKind::Pty),
            InlineMessageKind::Info => {
                if !matches!(line.kind, InlineMessageKind::Tool | InlineMessageKind::Pty) {
                    // Detail text is only needed for Info-followed-by-Info;
                    // render lazily so a full-transcript pass stays O(n)
                    // without per-line ANSI stripping.
                    if line.kind != InlineMessageKind::Info {
                        break;
                    }
                    let text = rendered_message_text(session, end);
                    if !(text.starts_with("  ") || text.starts_with("    ")) {
                        break;
                    }
                }
                true
            }
            _ => false,
        };
        if !belongs_to_tool {
            break;
        }
        end += 1;
    }
    end
}

/// Lay out one transcript message for review.
pub(crate) fn build_core_body(session: &Session, index: usize, stamp: ReviewStamp, width: u16) -> CoreBody {
    if stamp.activity
        && let Some(activity) = session.compact_activity_for_line(index)
    {
        let display = activity.display_text();
        let text = wrap_rows(&display, usize::from(width)).map(str::to_owned).collect::<Vec<_>>();
        let style =
            ratatui_style_from_inline(&session.core.styles.accent_inline_style().bold(), session.core.theme.foreground);
        let mut rich = text.iter().map(|line| Line::styled(line.clone(), style)).collect::<Vec<_>>();
        if let Some(header) = rich.first_mut() {
            blank_header_marker(header);
        }
        return CoreBody { stamp, text, rich };
    }

    let mut rich = session
        .core
        .reflow_message_lines_for_review(index, width)
        .into_iter()
        .map(|line| line.line)
        .collect::<Vec<_>>();
    if rich.is_empty() {
        rich.push(Line::default());
    }
    // The prompt gutter is chrome: raw text, copies, and exports omit it.
    let is_prompt = session
        .core
        .lines
        .get(index)
        .is_some_and(|line| line.kind == InlineMessageKind::User);
    let text = rich
        .iter()
        .map(|line| {
            if is_prompt {
                without_prompt_gutter(line)
            } else {
                line_text(line)
            }
        })
        .collect();
    CoreBody { stamp, text, rich }
}

/// Visit the wrapped rows of a capture, starting at row `start.1` of source
/// line `start.0`. An empty capture still has one blank row.
pub(crate) fn for_each_capture_row(
    session: &Session,
    index: usize,
    width: u16,
    start: (usize, usize),
    mut visit: impl FnMut(&str) -> ControlFlow<()>,
) {
    let lines = session
        .tool_output_blocks
        .get(index)
        .map_or(&[][..], |block| block.lines.as_slice());
    if lines.is_empty() {
        let _stopped = visit("");
        return;
    }
    let (first_line, mut skipped) = start;
    for line in lines.iter().skip(first_line) {
        let clean = strip_ansi_codes(line);
        for row in wrap_rows(&clean, usize::from(width)).skip(std::mem::take(&mut skipped)) {
            if visit(row).is_break() {
                return;
            }
        }
    }
}

/// Visit every row of a block as the text that `mode` shows.
pub(crate) fn for_each_row_text(
    session: &Session,
    entry: &ReviewEntry,
    width: u16,
    mode: TranscriptRenderMode,
    mut visit: impl FnMut(&str),
) {
    match entry.source.kind {
        ReviewSourceKind::Core(index) => {
            let body = build_core_body(session, index, entry.source.stamp, width);
            match mode {
                TranscriptRenderMode::Rich => {
                    for line in &body.rich {
                        visit(&line_text(line));
                    }
                }
                TranscriptRenderMode::Raw => {
                    for line in &body.text {
                        visit(line);
                    }
                }
            }
        }
        ReviewSourceKind::Tool(index) => {
            let mut header = mode == TranscriptRenderMode::Rich;
            for_each_capture_row(session, index, width, (0, 0), |row| {
                if std::mem::take(&mut header) {
                    visit(&line_text(&rich_capture_row(session, row, true)));
                } else {
                    visit(row);
                }
                ControlFlow::Continue(())
            });
        }
    }
}

/// Visit the block-local rows that contain `needle`, which must be ASCII
/// lowercase. Matching ignores ASCII case.
pub(crate) fn for_each_matching_row(
    session: &Session,
    entry: &ReviewEntry,
    width: u16,
    mode: TranscriptRenderMode,
    needle: &str,
    mut found: impl FnMut(usize),
) {
    let mut lowered = String::new();
    let mut lower = |text: &str| {
        lowered.clear();
        lowered.push_str(text);
        lowered.make_ascii_lowercase();
        lowered.contains(needle)
    };
    let ReviewSourceKind::Tool(index) = entry.source.kind else {
        let mut row = 0;
        for_each_row_text(session, entry, width, mode, |text| {
            if lower(text) {
                found(row);
            }
            row += 1;
        });
        return;
    };
    let Some(block) = session.tool_output_blocks.get(index) else {
        return;
    };
    for (line_index, line) in block.lines.iter().enumerate() {
        let clean = strip_ansi_codes(line);
        // A row can only match if its whole line does, so most lines are
        // rejected without wrapping. The painted header differs from its text.
        let header = line_index == 0 && mode == TranscriptRenderMode::Rich;
        if !header && !lower(&clean) {
            continue;
        }
        let first_row = entry.first_row_of_line(line_index);
        for (offset, row) in wrap_rows(&clean, usize::from(width)).enumerate() {
            let matched = if header && offset == 0 {
                lower(&line_text(&rich_capture_row(session, row, true)))
            } else {
                lower(row)
            };
            if matched {
                found(first_row + offset);
            }
        }
    }
}

/// One capture row as the rich mode paints it.
pub(crate) fn rich_capture_row(session: &Session, text: &str, is_header: bool) -> Line<'static> {
    let mut line = Line::styled(text.to_owned(), tool_output_line_style(session, text));
    if is_header {
        blank_header_marker(&mut line);
    }
    line
}

/// Text of one prompt row without the gutter span reflow puts in front of it.
fn without_prompt_gutter(line: &Line<'static>) -> String {
    let has_gutter = line
        .spans
        .first()
        .is_some_and(|span| matches!(span.content.as_ref(), ui::USER_MESSAGE_MARKER | ui::USER_MESSAGE_CONTINUATION));
    let spans = &line.spans[usize::from(has_gutter)..];
    spans.iter().map(|span| strip_ansi_codes(span.content.as_ref())).collect()
}

/// Paint the header row without its marker, as the transcript does. Raw text
/// and exports keep it: without color it is what separates one call from the
/// next. Later rows are output and keep their bullets.
fn blank_header_marker(header: &mut Line<'static>) {
    let _bytes = blank_status_marker(header);
}

pub(crate) fn line_text(line: &Line<'static>) -> String {
    line.spans
        .iter()
        .map(|span| strip_ansi_codes(span.content.as_ref()).into_owned())
        .collect()
}

pub(crate) fn tool_output_line_style(session: &Session, line: &str) -> Style {
    let trimmed = line.trim_start();
    if trimmed.starts_with("• ") {
        return session.core.styles.accent_style().add_modifier(Modifier::BOLD);
    }

    let lowercase = trimmed.to_ascii_lowercase();
    let kind = if lowercase.contains("run error") || lowercase.contains("exit code") {
        InlineMessageKind::Error
    } else if lowercase.contains("warning") {
        InlineMessageKind::Warning
    } else {
        InlineMessageKind::Pty
    };
    let mut style = session.core.styles.default_style();
    if let Some(color) = session.core.text_fallback(kind) {
        style = style.fg(ratatui_color_from_ansi(color));
    }
    if kind == InlineMessageKind::Pty {
        style = style.add_modifier(Modifier::DIM);
    }
    style
}

pub(crate) fn evidence_target(line: &str) -> Option<std::sync::Arc<str>> {
    let (_, suffix) = line.split_once("[evidence](vtcode-evidence:")?;
    let (reference, _) = suffix.split_once(')')?;
    let mut parts = reference.split(':');
    let session = parts.next()?;
    if session.is_empty()
        || session.len() > 256
        || !session
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return None;
    }
    parts.next()?.parse::<u64>().ok()?;
    let digest = parts.next()?;
    if parts.next().is_some() || digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("vtcode-evidence:{reference}").into())
}
