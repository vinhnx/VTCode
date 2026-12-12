use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Line,
    widgets::{Clear, Paragraph, Widget},
};

use crate::tui::config::constants::ui;
use crate::tui::ui::tui::session::{Session, TranscriptLine};
use tui_shimmer::shimmer_spans_with_style_at_phase;
use vtcode_config::constants::tools;

/// Widget for rendering the transcript area with conversation history
///
/// This widget handles:
/// - Scroll viewport management
/// - Content caching and optimization
/// - Text wrapping and overflow
/// - Queue overlay rendering
///
/// # Example
/// ```ignore
/// TranscriptWidget::new(session)
///     .show_scrollbar(true)
///     .custom_style(style)
///     .render(area, buf);
/// ```
pub struct TranscriptWidget<'a> {
    session: &'a mut Session,
    show_scrollbar: bool,
    custom_style: Option<Style>,
}

impl<'a> TranscriptWidget<'a> {
    /// Create a new TranscriptWidget with required parameters
    pub fn new(session: &'a mut Session) -> Self {
        Self { session, show_scrollbar: false, custom_style: None }
    }

    /// Enable or disable scrollbar rendering
    #[must_use]
    pub fn show_scrollbar(mut self, show: bool) -> Self {
        self.show_scrollbar = show;
        self
    }

    /// Set a custom style for the transcript
    #[must_use]
    pub fn custom_style(mut self, style: Style) -> Self {
        self.custom_style = Some(style);
        self
    }
}

impl<'a> Widget for TranscriptWidget<'a> {
    #[cfg_attr(feature = "profiling", hotpath::measure)]
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.session.set_progress_area(None);
        if area.height == 0 || area.width == 0 {
            self.session.set_transcript_area(None);
            self.session.clear_transcript_file_link_targets();
            return;
        }

        let mut inner = transcript_content_area(area);
        if self.session.progress.is_active() && inner.height > 0 && inner.width > 0 {
            let progress_area = Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1);
            self.session.render_progress(progress_area, buf);
            inner.height = inner.height.saturating_sub(1);
        }

        if inner.height == 0 || inner.width == 0 {
            self.session.set_transcript_area(None);
            self.session.clear_transcript_file_link_targets();
            return;
        }
        let layout = self.session.layout_sticky_prompt(inner);
        let scroll_area = layout.body;
        let content_width = scroll_area.width;
        let viewport_rows = usize::from(scroll_area.height);
        let visible_start = layout.source_row;
        if let Some(header) = layout.header {
            let header_area = Rect::new(inner.x, inner.y, inner.width, 1);
            let style = self.session.styles.sticky_prompt_style();
            Clear.render(header_area, buf);
            Paragraph::new(header).style(style).render(header_area, buf);
        }

        // Use cached visible lines to avoid rebuilding on every frame
        let cached_lines = self
            .session
            .collect_transcript_window_cached(content_width, visible_start, viewport_rows);

        // Check if we need to mutate the lines (queue overlay). Bottom padding
        // rows need no mutation — the buffer is already default-styled empty
        // space, so padding the line list only forced a per-frame clone.
        let needs_mutation = !self.session.queued_inputs.is_empty();

        // Fast path: no queue overlay, no live indicator shimmer, no
        // explicit links, and no landing tint — paint cached rows in place
        // without cloning Lines into Paragraph (hotpath: that clone was
        // ~15KB/frame). The tint forces the slow path only while it lives.
        let has_links = cached_lines.iter().any(|line| !line.explicit_links.is_empty());
        let spinner_active = active_indicator_shimmer_phase(self.session).is_some();
        let flash_rows = self.session.transcript_flash_rows(content_width);
        if !needs_mutation && !has_links && !spinner_active && flash_rows.is_none() {
            self.session.clear_transcript_file_link_targets();
            if self.session.transcript_clear_required {
                Clear.render(scroll_area, buf);
                self.session.transcript_clear_required = false;
            }
            let default_style = self.session.styles.default_style();
            let default_bg = default_style.bg;
            paint_pre_wrapped_lines(cached_lines.as_slice(), scroll_area, buf, default_style);
            apply_borrowed_line_backgrounds(buf, scroll_area, cached_lines.as_slice(), default_bg);
            clear_transcript_gutters(area, inner, default_style, buf);
            return;
        }

        let mut visible_lines = if needs_mutation {
            // Need to mutate (queue overlay), so clone, pad to the viewport
            // (overlay paints at the bottom), and modify.
            let mut lines = cached_lines.to_vec();
            let fill_count = viewport_rows.saturating_sub(lines.len());
            if fill_count > 0 {
                let target_len = lines.len() + fill_count;
                lines.resize_with(target_len, TranscriptLine::default);
            }
            self.session.overlay_queue_lines(&mut lines, content_width);
            self.session.decorate_visible_cached_transcript_links(lines, scroll_area)
        } else {
            self.session
                .decorate_borrowed_cached_transcript_links(cached_lines.as_slice(), scroll_area)
        };
        apply_active_file_operation_spinner(self.session, &mut visible_lines);
        if let Some(range) = flash_rows {
            apply_transcript_flash(&mut visible_lines, visible_start, range);
        }

        // Only clear if content actually changed, not on viewport-only scroll
        // This is a significant optimization: avoids expensive Clear operation on most scrolls
        if self.session.transcript_clear_required {
            Clear.render(scroll_area, buf);
            self.session.transcript_clear_required = false;
        }
        // Paint full-width line tints AFTER Paragraph. Paragraph::render
        // first fills the whole area with `default_style` (terminal bg),
        // which would wipe a pre-painted band on cells past the line text.
        // Precompute per-row tints so the owned lines can move into Paragraph
        // without a second clone.
        let default_style = self.session.styles.default_style();
        let default_bg = default_style.bg;
        let row_tints: Vec<Option<Color>> = visible_lines.iter().map(line_background).collect();
        // Lines are already wrapped to `content_width` == `scroll_area.width` in
        // reflow. Re-wrapping in Paragraph every frame was the dominant
        // steady-state render cost (hotpath: ~21KB/frame).
        let paragraph = Paragraph::new(visible_lines).style(default_style);
        paragraph.render(scroll_area, buf);
        apply_precomputed_line_backgrounds(buf, scroll_area, &row_tints, default_bg);
        clear_transcript_gutters(area, inner, default_style, buf);
    }
}

fn transcript_content_area(area: Rect) -> Rect {
    let gutter = transcript_horizontal_gutter(area.width);
    Rect::new(
        area.x.saturating_add(gutter),
        area.y,
        area.width.saturating_sub(gutter.saturating_mul(2)),
        area.height,
    )
}

fn transcript_horizontal_gutter(width: u16) -> u16 {
    if width >= ui::INLINE_TRANSCRIPT_WIDE_GUTTER_MIN_WIDTH {
        ui::INLINE_TRANSCRIPT_WIDE_GUTTER_COLUMNS
    } else if width >= ui::INLINE_TRANSCRIPT_STANDARD_GUTTER_MIN_WIDTH {
        ui::INLINE_TRANSCRIPT_STANDARD_GUTTER_COLUMNS
    } else {
        0
    }
}

fn clear_transcript_gutters(area: Rect, content_area: Rect, style: Style, buf: &mut Buffer) {
    let left_width = content_area.x.saturating_sub(area.x);
    if left_width > 0 {
        let left = Rect::new(area.x, area.y, left_width, area.height);
        Clear.render(left, buf);
        buf.set_style(left, style);
    }

    let right_x = content_area.right();
    let right_width = area.right().saturating_sub(right_x);
    if right_width > 0 {
        let right = Rect::new(right_x, area.y, right_width, area.height);
        Clear.render(right, buf);
        buf.set_style(right, style);
    }
}

/// Paint pre-wrapped transcript rows by writing spans directly into the buffer.
/// Avoids cloning `Line`s into `Paragraph` on the common no-link path.
/// Span styles patch `default_style` (same merge order as Paragraph).
fn paint_pre_wrapped_lines(lines: &[TranscriptLine], area: Rect, buf: &mut Buffer, default_style: Style) {
    buf.set_style(area, default_style);
    let max_rows = usize::from(area.height).min(lines.len());
    for (row, transcript_line) in lines.iter().take(max_rows).enumerate() {
        let y = area.y + row as u16;
        let mut x = area.x;
        for span in &transcript_line.line.spans {
            if x >= area.right() {
                break;
            }
            let remaining = area.right().saturating_sub(x);
            if remaining == 0 {
                break;
            }
            let merged = default_style.patch(span.style);
            let (end_x, _end_y) = buf.set_stringn(x, y, span.content.as_ref(), remaining as usize, merged);
            x = end_x;
        }
    }
}

/// Fill untinted cells on a diff row using `line_background` from borrowed rows.
fn apply_borrowed_line_backgrounds(buf: &mut Buffer, area: Rect, lines: &[TranscriptLine], default_bg: Option<Color>) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let max_rows = usize::from(area.height).min(lines.len());
    for (row, transcript_line) in lines.iter().take(max_rows).enumerate() {
        let Some(bg) = line_background(&transcript_line.line) else {
            continue;
        };
        let y = area.y + row as u16;
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            if cell.bg == Color::Reset || Some(cell.bg) == default_bg {
                cell.bg = bg;
            }
        }
    }
}

const FILE_OPERATION_STATUS_TOOLS: &[&str] = &[
    tools::WRITE_FILE,
    tools::CREATE_FILE,
    tools::EDIT_FILE,
    tools::APPLY_PATCH,
    tools::SEARCH_REPLACE,
    tools::DELETE_FILE,
    tools::UNIFIED_FILE,
];

/// File-operation verbs in verb callouts (`Running Read …`, lowercased with
/// the status line). `Ran` runs never shimmer the transcript row.
const FILE_OPERATION_VERBS: &[&str] = &["read", "edited"];

const FILE_OPERATION_INDICATORS: &[&str] = &[
    "❋ Writing ",
    "❋ Editing ",
    "❋ Applying patch to ",
    "❋ Search/replace in ",
    "❋ Deleting ",
    "❋ Drafting plan",
    "❋ Validating plan",
    "❋ Persisting plan",
    "❋ Preparing approval",
];

/// Bold the spans of every visible line inside the jump-landing row range.
/// Operates on the owned slow-path lines only; the cached rows are never
/// mutated, so the tint vanishes without a trace once it expires.
fn apply_transcript_flash(lines: &mut [Line<'static>], visible_start: usize, range: (usize, usize)) {
    for (offset, line) in lines.iter_mut().enumerate() {
        let row = visible_start.saturating_add(offset);
        if row < range.0 || row >= range.1 {
            continue;
        }
        for span in line.spans.iter_mut() {
            span.style = span.style.add_modifier(Modifier::BOLD);
        }
    }
}

fn apply_active_file_operation_spinner(session: &Session, lines: &mut [Line<'static>]) {
    let Some(phase) = active_indicator_shimmer_phase(session) else {
        return;
    };

    // Sweep a shimmer across the whole indicator line (icon + verb + target)
    // at the shared shimmer phase, so the transcript pulses in sync with the
    // footer. Only the newest indicator row animates and only while its work
    // is live; the cached transcript is never mutated, so the static `❋`
    // row (with its links/colors) returns untouched when activity ends.
    for line in lines.iter_mut().rev() {
        if !is_file_operation_indicator_line(line) {
            continue;
        }
        let text = line.spans.iter().map(|span| span.content.as_ref()).collect::<String>();
        let base_style = line.spans.first().map(|span| span.style).unwrap_or_default();
        line.spans = shimmer_spans_with_style_at_phase(&text, base_style, phase);
        break;
    }
}

/// Shimmer phase for the active transcript indicator row, if any.
///
/// Returns `None` when animation is suppressed (reduced motion, screen
/// reader) or nothing is live, so idle frames skip the span rebuild
/// entirely. File tools key off `Running tool: <name>`; planning phases key
/// off their footer statuses (`Drafting/Validating/Persisting plan...`,
/// `Preparing approval...`), which the runloop keeps live while the long
/// synthesis runs.
fn active_indicator_shimmer_phase(session: &Session) -> Option<f32> {
    if !session.appearance.should_animate_progress_status() {
        return None;
    }

    let left = session.input_status_left.as_deref()?.to_ascii_lowercase();
    if let Some(tool_name) = left.strip_prefix("running tool: ") {
        return FILE_OPERATION_STATUS_TOOLS
            .contains(&tool_name)
            .then(|| session.shimmer_state.phase());
    }
    // Verb callouts (`Running Read main.rs`) carry the verb where the raw
    // name used to: file verbs read like edits, `Ran` never does.
    if let Some(verb) = left.strip_prefix("running ").and_then(|rest| rest.split_whitespace().next()) {
        if FILE_OPERATION_VERBS.contains(&verb) {
            return Some(session.shimmer_state.phase());
        }
    }

    let is_planning_status = left.contains("drafting plan")
        || left.contains("validating plan")
        || left.contains("persisting plan")
        || left.contains("preparing approval");
    is_planning_status.then(|| session.shimmer_state.phase())
}

fn is_file_operation_indicator_line(line: &Line<'_>) -> bool {
    let text = line.spans.iter().map(|span| span.content.as_ref()).collect::<String>();
    FILE_OPERATION_INDICATORS.iter().any(|pattern| text.contains(pattern))
}

/// Full-row tint for a diff line.
///
/// Uses the marker/gutter background rather than a changed-word chip so a row
/// with several syntax spans does not extend the stronger chip across padding.
///
/// Returns `None` for side-by-side rows — those mix coloured panes with an
/// uncoloured sibling (or two different colours), and full-width fill would
/// paint the empty pane with the other side's tint.
fn line_background(line: &Line<'_>) -> Option<Color> {
    // Fast reject: plain prose has no tinted spans and no side-by-side divider.
    if !line.spans.iter().any(|span| span.style.bg.is_some()) {
        return None;
    }
    let mut first_background = None;
    let mut marker_background = None;
    let mut has_uncolored_divider = false;
    for span in &line.spans {
        match span.style.bg {
            Some(Color::Reset) if span.content.trim() == "│" => has_uncolored_divider = true,
            Some(Color::Reset) => {}
            Some(bg) => {
                first_background.get_or_insert(bg);
                if marker_background.is_none() && matches!(span.content.chars().next(), Some('+' | '-')) {
                    marker_background = Some(bg);
                }
            }
            None if span.content.trim() == "│" => has_uncolored_divider = true,
            None => {}
        }
    }
    // Side-by-side rows carry an uncoloured divider. Full-width fill would
    // bleed one pane's tint into the other. Do not inspect every later span
    // for a marker: a changed word can legitimately begin with `+` or `-`
    // (for example `--last`) without turning a unified row into two panes.
    if has_uncolored_divider {
        return None;
    }
    marker_background.or(first_background)
}

/// Fill untinted cells on a diff row with the line tint.
///
/// Only cells still on the terminal default background are painted. Word-chip
/// cells (stronger red/green) must keep their colour so the two-level band
/// survives the full-width fill.
fn apply_precomputed_line_backgrounds(
    buf: &mut Buffer,
    area: Rect,
    row_tints: &[Option<Color>],
    default_bg: Option<Color>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let max_rows = usize::from(area.height).min(row_tints.len());
    for (row, bg) in row_tints.iter().take(max_rows).enumerate() {
        let Some(bg) = bg else {
            continue;
        };
        let y = area.y + row as u16;
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            // Reset / terminal default → line tint. Any explicit paint
            // (word chip, already-tinted span, etc.) is left alone.
            if cell.bg == Color::Reset || Some(cell.bg) == default_bg {
                cell.bg = *bg;
            }
        }
    }
}

/// Fill untinted cells on a diff row with the line tint (test helper).
#[cfg(test)]
fn apply_full_width_line_backgrounds(buf: &mut Buffer, area: Rect, lines: &[Line<'_>], default_bg: Option<Color>) {
    let row_tints: Vec<Option<Color>> = lines.iter().map(line_background).collect();
    apply_precomputed_line_backgrounds(buf, area, &row_tints, default_bg);
}

#[cfg(test)]
mod tests;
