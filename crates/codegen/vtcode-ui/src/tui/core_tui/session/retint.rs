//! Recoloring transcript lines whose colors were resolved before the theme or
//! the diff palette changed.

use std::sync::Arc;

use vtcode_commons::diff_theme::{DiffPalette, repaint_diff_bg, repaint_diff_fg};

use super::super::types::{InlineMessageKind, InlineTextStyle, InlineTheme};
use super::Session;
use crate::tui::utils::diff_syntax::readable_diff_fg;

/// Repaint one piece of a printed diff in `palette`; `None` when it holds no
/// color of the other palette.
///
/// Other output may use a marker color too, so without a tint only text that
/// starts like a marker counts (`+3`, `+++ b/file`).
fn repaint_diff_style(text: &str, style: &InlineTextStyle, palette: DiffPalette) -> Option<InlineTextStyle> {
    let background = style.bg_color.and_then(|color| repaint_diff_bg(color, palette));
    // A tint of a syntax theme's own stays, and so does the marker chosen for it.
    let marker = style
        .color
        .filter(|_| background.is_some() || (style.bg_color.is_none() && text.trim_start().starts_with(['+', '-'])))
        .and_then(|color| repaint_diff_fg(color, palette));
    if background.is_none() && marker.is_none() {
        return None;
    }
    let mut repainted = style.clone();
    repainted.bg_color = background.or(style.bg_color);
    repainted.color = marker.or(style.color);
    if let (Some(foreground), Some(background)) = (repainted.color, background) {
        repainted.color = Some(readable_diff_fg(foreground, background));
    }
    Some(repainted)
}

impl Session {
    /// Bring diffs that are already in the transcript to the active diff
    /// palette. Their colors were resolved when they were printed. A theme
    /// change alone leaves them as they are.
    pub(crate) fn repaint_diffs_for_active_palette(&mut self) {
        let palette = DiffPalette::detect();
        if std::mem::replace(&mut self.painted_diff_palette, palette) == palette {
            return;
        }
        let mut changed_indices = Vec::new();
        for (line_index, line) in self.lines.iter_mut().enumerate() {
            let mut line_changed = false;
            for segment in &mut line.segments {
                if let Some(style) = repaint_diff_style(&segment.text, &segment.style, palette) {
                    segment.style = Arc::new(style);
                    line_changed = true;
                }
            }
            if line_changed {
                changed_indices.push(line_index);
            }
        }
        self.refresh_retinted_lines(&changed_indices);
    }

    fn refresh_retinted_lines(&mut self, changed_indices: &[usize]) {
        for &line_index in changed_indices {
            let revision = self.next_revision();
            if let Some(line) = self.lines.get_mut(line_index) {
                line.revision = revision;
            }
        }

        if !changed_indices.is_empty() {
            self.mark_line_dirty(0);
            self.invalidate_transcript_cache();
            self.invalidate_scroll_metrics();
        }
    }

    pub(crate) fn retint_lines_for_theme_change(&mut self, previous_theme: &InlineTheme) {
        let previous_colors = [
            previous_theme.foreground.as_ref(),
            previous_theme.primary.as_ref(),
            previous_theme.secondary.as_ref(),
            previous_theme.tool_accent.as_ref(),
            previous_theme.tool_body.as_ref(),
            previous_theme.pty_body.as_ref(),
        ];

        let mut changed_indices = Vec::with_capacity(self.lines.len());
        for (line_index, line) in self.lines.iter_mut().enumerate() {
            match line.kind {
                InlineMessageKind::Tool | InlineMessageKind::Pty => continue,
                InlineMessageKind::Agent
                | InlineMessageKind::User
                | InlineMessageKind::Policy
                | InlineMessageKind::Error
                | InlineMessageKind::Warning
                | InlineMessageKind::Info => {}
            }

            let mut line_changed = false;
            for segment in &mut line.segments {
                let mut updated_style = (*segment.style).clone();
                if let Some(color) = updated_style.color.as_ref()
                    && previous_colors.iter().flatten().any(|candidate| *candidate == color)
                {
                    updated_style.color = None;
                    line_changed = true;
                }
                if line_changed {
                    segment.style = Arc::new(updated_style);
                }
            }
            if line_changed {
                changed_indices.push(line_index);
            }
        }

        self.refresh_retinted_lines(&changed_indices);
    }
}
