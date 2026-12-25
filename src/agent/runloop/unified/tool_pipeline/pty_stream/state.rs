use std::collections::VecDeque;
use std::path::Path;

use vtcode_commons::activity_summary::{RAN, RUNNING};
use vtcode_commons::formatting::{
    RAN_COMMAND_CONTINUATION_WIDTH, RAN_COMMAND_FIRST_WIDTH, wrap_shell_command_with_continuations,
};
use vtcode_commons::preview::{
    format_hidden_lines_summary as shared_hidden_lines_summary, split_head_tail_preview_with_limit,
    summary_window as shared_summary_window,
};
use vtcode_commons::tool_headlines::{
    IN_BACKGROUND, command_headline_single_line, command_headline_with_args, line_count_suffix,
};
use vtcode_core::config::PtyConfig;
use vtcode_core::tools::pty::PtyPreviewRenderer;

use vtcode_ui::tui::app::InlineLinkRange;
use vtcode_ui::tui::app::InlineSegment;

use super::segments::{PtyLineStyles, line_to_segments};
use crate::agent::runloop::unified::tool_summary_helpers::{relativize_command_paths, relativize_workspace_paths};

const LIVE_PREVIEW_HEAD_LINES: usize = 3;
const MAX_BUFFERED_TAIL_LINES: usize = 64;
/// Byte cap per buffered line so a newline-free stream cannot grow memory without bound.
const MAX_BUFFERED_LINE_BYTES: usize = 8 * 1024;
const LINE_TRUNCATION_MARKER: char = '…';

type RenderedPtyPreview = (usize, Vec<Vec<InlineSegment>>, Vec<Vec<InlineLinkRange>>, Option<String>);

struct RenderedPtyOutput {
    lines: Vec<String>,
    last_line: Option<String>,
}

struct LegacyPtyStreamState {
    head_lines: Vec<String>,
    tail_lines: VecDeque<String>,
    current_line: String,
    current_line_truncated: bool,
    total_lines: usize,
}

impl LegacyPtyStreamState {
    fn new() -> Self {
        Self {
            head_lines: Vec::new(),
            tail_lines: VecDeque::new(),
            current_line: String::new(),
            current_line_truncated: false,
            total_lines: 0,
        }
    }

    fn push_char(&mut self, ch: char) {
        if self.current_line_truncated {
            return;
        }
        if self.current_line.len() + ch.len_utf8() > MAX_BUFFERED_LINE_BYTES {
            self.current_line.push(LINE_TRUNCATION_MARKER);
            self.current_line_truncated = true;
            return;
        }
        self.current_line.push(ch);
    }

    fn clear_current_line(&mut self) {
        self.current_line.clear();
        self.current_line_truncated = false;
    }

    fn apply_chunk(&mut self, chunk: &str) {
        let mut chars = chunk.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '\r' => {
                    if matches!(chars.peek(), Some('\n')) {
                        let _ = chars.next();
                        self.push_line();
                    } else {
                        self.clear_current_line();
                    }
                }
                '\n' => self.push_line(),
                _ => self.push_char(ch),
            }
        }
    }

    fn push_line(&mut self) {
        let line = std::mem::take(&mut self.current_line);
        self.current_line_truncated = false;
        if self.head_lines.len() < LIVE_PREVIEW_HEAD_LINES {
            self.head_lines.push(line);
        } else {
            self.tail_lines.push_back(line);
            while self.tail_lines.len() > MAX_BUFFERED_TAIL_LINES {
                let _ = self.tail_lines.pop_front();
            }
        }
        self.total_lines += 1;
    }

    fn render_output(&self, limit: usize) -> RenderedPtyOutput {
        if limit == 0 {
            return RenderedPtyOutput { lines: Vec::new(), last_line: None };
        }

        let has_current = !self.current_line.is_empty();
        let total = self.total_lines + usize::from(has_current);
        if total == 0 {
            return RenderedPtyOutput { lines: Vec::new(), last_line: None };
        }

        let last_line = if has_current {
            Some(self.current_line.clone())
        } else {
            self.tail_lines.back().cloned().or_else(|| self.head_lines.last().cloned())
        };

        let head_len = self.head_lines.len();
        let tail_len = self.tail_lines.len();
        if total <= head_len + tail_len + usize::from(has_current) {
            let mut lines = Vec::with_capacity(total);
            lines.extend(self.head_lines.iter().cloned());
            lines.extend(self.tail_lines.iter().cloned());
            if has_current {
                lines.push(self.current_line.clone());
            }
            return RenderedPtyOutput {
                lines: render_visible_output_lines(&lines, limit),
                last_line,
            };
        }

        let (head_count, tail_count) = shared_summary_window(limit, LIVE_PREVIEW_HEAD_LINES);
        let head_count = head_count.min(head_len);
        let mut tail_preview: Vec<_> = self.tail_lines.iter().rev().take(tail_count).rev().cloned().collect();
        if has_current {
            tail_preview.push(self.current_line.clone());
        }

        let hidden_lines = total.saturating_sub(head_count + tail_preview.len());

        RenderedPtyOutput {
            lines: render_head_tail_lines(&self.head_lines[..head_count], hidden_lines, &tail_preview),
            last_line,
        }
    }
}

pub(super) struct PtyStreamState {
    pty_config: PtyConfig,
    workspace_root: Option<std::path::PathBuf>,
    command_prompt: Option<String>,
    command_header: Vec<String>,
    /// Compact blocks stay one row high while running: output rows are
    /// buffered for the status line but never painted.
    suppress_output_rows: bool,
    /// Output lines so far, shown after a compact header.
    line_count: usize,
    line_styles: PtyLineStyles,
    finished: bool,
    /// The call returned, but its command still runs.
    pub(super) in_background: bool,
    legacy: LegacyPtyStreamState,
    preview: PtyPreviewRenderer,
    displayed_count: usize,
    /// Tracks whether any applied chunk contained ANSI escape sequences.
    /// When true, the preview path (VT100 terminal emulator) is preferred
    /// because it correctly processes control sequences like screen rewrites
    /// and OSC8 hyperlinks.  When false, the legacy path is preferred because
    /// it preserves raw text formatting (leading indentation).
    input_has_ansi: bool,
}

impl PtyStreamState {
    pub(super) fn new(command_prompt: Option<String>, pty_config: PtyConfig, workspace_root: Option<&Path>) -> Self {
        let preview = PtyPreviewRenderer::from_config(&pty_config);
        let command_prompt = normalize_command_prompt(command_prompt);
        Self {
            pty_config,
            workspace_root: workspace_root.map(Path::to_path_buf),
            command_header: command_prompt
                .as_deref()
                .map(|command| format_command_header_lines(command, workspace_root, false, RAN_COMMAND_FIRST_WIDTH))
                .unwrap_or_default(),
            command_prompt,
            suppress_output_rows: false,
            line_count: 0,
            line_styles: PtyLineStyles::new(),
            finished: false,
            in_background: false,
            legacy: LegacyPtyStreamState::new(),
            preview,
            displayed_count: 0,
            input_has_ansi: false,
        }
    }

    pub(super) fn apply_chunk(&mut self, chunk: &str, limit: usize) {
        if limit == 0 {
            self.reset_output_state();
            return;
        }
        if chunk.is_empty() {
            return;
        }

        // Detect CSI sequences (ESC[) which indicate screen-altering operations
        // like clear screen, cursor positioning.  OSC sequences (ESC]) like
        // OSC8 hyperlinks should NOT trigger the preview path because the
        // terminal emulator strips link metadata from screen contents.
        if chunk.contains("\x1b[") {
            self.input_has_ansi = true;
        }
        self.legacy.apply_chunk(chunk);
        self.preview.push_str(chunk);
    }

    pub(super) fn render_lines(&self, limit: usize) -> Vec<String> {
        let output_limit = if self.suppress_output_rows { 0 } else { limit };
        let mut rendered = self.command_header.clone();
        rendered.extend(self.select_render_output(output_limit).lines);
        // Display-only: workspace-absolute paths in tool output (cargo prints
        // them verbatim) wrap mid-path at terminal width; the recorded
        // capture keeps the raw absolute paths for review.
        rendered
            .into_iter()
            .map(|line| match relativize_workspace_paths(&line, self.workspace_root.as_deref()) {
                std::borrow::Cow::Borrowed(_) => line,
                std::borrow::Cow::Owned(relativized) => relativized,
            })
            .collect()
    }

    pub(super) fn last_display_line(&self, limit: usize) -> Option<String> {
        self.select_render_output(limit)
            .last_line
            .map(|line| relativize_workspace_paths(&line, self.workspace_root.as_deref()).into_owned())
    }

    #[cfg(test)]
    pub(super) fn render_segments(&mut self, chunk: &str, tail_limit: usize) -> RenderedPtyPreview {
        self.apply_chunk(chunk, tail_limit);
        self.render_current_segments(tail_limit)
    }

    pub(super) fn render_current_segments(&mut self, tail_limit: usize) -> RenderedPtyPreview {
        let rendered = self.render_lines(tail_limit);
        let rendered_lines = rendered
            .into_iter()
            .map(|line| line_to_segments(&line, &self.line_styles))
            .collect::<Vec<_>>();
        let (mut segments, link_ranges): (Vec<_>, Vec<_>) = rendered_lines.into_iter().unzip();
        if !self.finished
            && let Some(verb) = segments
                .first_mut()
                .and_then(|header| header.iter_mut().find(|part| part.text == RAN))
        {
            verb.text = RUNNING.to_owned();
        }
        if self.suppress_output_rows
            && self.line_count > 0
            && let Some(header) = segments.first_mut()
        {
            header.push(InlineSegment {
                text: line_count_suffix(self.line_count),
                style: std::sync::Arc::clone(&self.line_styles.truncation),
            });
        }
        if self.in_background
            && let Some(last_row) = self.command_header.len().checked_sub(1)
            && let Some(header) = segments.get_mut(last_row)
        {
            header.push(InlineSegment {
                text: format!(" · {IN_BACKGROUND}"),
                style: std::sync::Arc::clone(&self.line_styles.truncation),
            });
        }
        let replace_count = self.displayed_count;
        self.displayed_count = segments.len();
        let last_line = self.last_display_line(tail_limit);
        (replace_count, segments, link_ranges, last_line)
    }

    /// Compact display collapses this block to a one-line activity row on
    /// completion, so the running block stays one row high from birth: a
    /// single-line header capped to the terminal width and no output rows.
    /// Output is still buffered so the status line keeps updating.
    pub(super) fn set_compact_command_header(&mut self, compact: bool, header_max_len: usize) {
        self.suppress_output_rows = compact;
        self.command_header = self
            .command_prompt
            .as_deref()
            .map(|command| {
                format_command_header_lines(command, self.workspace_root.as_deref(), compact, header_max_len)
            })
            .unwrap_or_default();
    }

    /// Show `count` after the compact header, which shrinks to `header_max_len`
    /// so the row keeps its one line.
    pub(super) fn set_line_count(&mut self, count: usize, header_max_len: usize) {
        self.line_count = count;
        self.set_compact_command_header(true, header_max_len);
    }

    /// Mark the call as returned: the header changes from "Running" to "Ran",
    /// and its verb takes the status color unless the command succeeded.
    /// `in_background` tells that the command itself still runs.
    pub(super) fn finish(&mut self, color: anstyle::Color, in_background: bool) {
        self.finished = true;
        self.in_background = in_background;
        if color != vtcode_core::utils::style_helpers::ColorPalette::default().success {
            self.line_styles.verb =
                std::sync::Arc::new(vtcode_ui::tui::core::convert_style(anstyle::Style::new().fg_color(Some(color))));
        }
    }

    fn reset_output_state(&mut self) {
        self.legacy = LegacyPtyStreamState::new();
        self.preview = PtyPreviewRenderer::from_config(&self.pty_config);
        self.displayed_count = 0;
        self.input_has_ansi = false;
    }

    fn select_render_output(&self, limit: usize) -> RenderedPtyOutput {
        let preview = self.render_preview_output(limit);
        let legacy = self.legacy.render_output(limit);
        if should_use_legacy_output(&legacy, &preview, self.input_has_ansi) {
            legacy
        } else {
            preview
        }
    }

    fn render_preview_output(&self, limit: usize) -> RenderedPtyOutput {
        if limit == 0 {
            return RenderedPtyOutput { lines: Vec::new(), last_line: None };
        }

        let snapshot = self.preview.snapshot_text();
        let lines = if snapshot.is_empty() {
            Vec::new()
        } else {
            snapshot.lines().map(ToString::to_string).collect::<Vec<_>>()
        };
        let last_line = last_non_empty_line(&lines).or_else(|| lines.last().cloned());

        RenderedPtyOutput {
            lines: render_visible_output_lines(&lines, limit),
            last_line,
        }
    }
}

fn should_use_legacy_output(legacy: &RenderedPtyOutput, preview: &RenderedPtyOutput, input_has_ansi: bool) -> bool {
    if preview.lines.is_empty() {
        return true;
    }
    if legacy.lines.is_empty() {
        return false;
    }
    // When input contained ANSI escape sequences (screen rewrites, OSC8
    // hyperlinks, cursor moves), the preview path — which processes through
    // a VT100 terminal emulator — produces the correct rendered output.
    // For plain text the legacy path preserves raw formatting (leading
    // indentation) that the terminal emulator strips, so prefer legacy.
    !input_has_ansi
}

fn render_visible_output_lines(lines: &[String], limit: usize) -> Vec<String> {
    if limit == 0 || lines.is_empty() {
        return Vec::new();
    }

    if lines.len() <= limit {
        return prefix_all_lines(lines);
    }

    let preview = split_head_tail_preview_with_limit(lines, limit, LIVE_PREVIEW_HEAD_LINES);
    render_head_tail_lines(preview.head, preview.hidden_count, preview.tail)
}

fn prefix_all_lines(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .enumerate()
        .map(|(index, line)| prefix_stream_line(line, index == 0))
        .collect()
}

fn render_head_tail_lines(head: &[String], hidden_lines: usize, tail: &[String]) -> Vec<String> {
    let mut rendered = Vec::with_capacity(head.len() + tail.len() + usize::from(hidden_lines > 0));
    let mut first_output_line = true;

    for line in head {
        rendered.push(prefix_stream_line(line, first_output_line));
        first_output_line = false;
    }

    if hidden_lines > 0 {
        rendered.push(format_hidden_lines_summary(hidden_lines));
    }

    for line in tail {
        rendered.push(prefix_stream_line(line, first_output_line));
        first_output_line = false;
    }

    rendered
}

fn last_non_empty_line(lines: &[String]) -> Option<String> {
    lines.iter().rev().find(|line| !line.trim().is_empty()).cloned()
}

fn format_hidden_lines_summary(hidden: usize) -> String {
    format!("    {}", shared_hidden_lines_summary(hidden))
}

fn normalize_command_prompt(command_prompt: Option<String>) -> Option<String> {
    command_prompt.and_then(|value| {
        let collapsed = vtcode_commons::formatting::collapse_whitespace(&value);
        if collapsed.is_empty() { None } else { Some(collapsed) }
    })
}

fn format_command_header_lines(
    command: &str,
    workspace_root: Option<&Path>,
    compact_header: bool,
    header_max_len: usize,
) -> Vec<String> {
    // Show the executed command with its arguments: a bare program name does
    // not tell the user what actually ran. Long commands keep their full text
    // across shell-aware continuation lines and in the output viewer.
    let relative = relativize_command_paths(command, workspace_root);
    if compact_header {
        // The completed compact row is a count form, so the running header
        // is the single-line headline (both ends kept) and nothing more.
        let preview = command_headline_single_line(&relative, header_max_len);
        if preview.is_empty() {
            return vec!["• Ran command".to_string()];
        }
        return vec![format!("• Ran {preview}")];
    }
    let preview = command_headline_with_args(&relative);
    let wrapped =
        wrap_shell_command_with_continuations(&preview, RAN_COMMAND_FIRST_WIDTH, RAN_COMMAND_CONTINUATION_WIDTH);
    if wrapped.is_empty() {
        return vec!["• Ran command".to_string()];
    }

    let mut lines = Vec::with_capacity(wrapped.len());
    lines.push(format!("• Ran {}", wrapped[0]));
    for segment in wrapped.iter().skip(1) {
        lines.push(format!("  │ {segment}"));
    }
    lines
}

fn prefix_stream_line(line: &str, is_first_output_line: bool) -> String {
    if is_first_output_line {
        format!("  └ {line}")
    } else {
        format!("    {line}")
    }
}
