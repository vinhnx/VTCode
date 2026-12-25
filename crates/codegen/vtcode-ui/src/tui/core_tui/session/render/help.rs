//! Keyboard help: one binding table, laid out for the width at hand.
//!
//! The overlay is shorter than the table on small terminals, so the body
//! scrolls and its last row says how to reach the rest.

use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

use crate::tui::core_tui::session::modal::ModalRenderStyles;
use crate::tui::core_tui::session::text_utils::display_width;

struct HelpGroup {
    title: &'static str,
    /// `(keys, action)` pairs, most used first.
    bindings: &'static [(&'static str, &'static str)],
}

const HELP_GROUPS: &[HelpGroup] = &[
    HelpGroup {
        title: "Prompt",
        bindings: &[
            ("Enter", "run / steer busy turn"),
            ("Tab", "queue for next turn"),
            ("Ctrl+Enter", "queue for next turn"),
            ("Shift+Enter", "new line"),
            ("Ctrl+C", "interrupt / copy"),
            ("Esc Esc", "clear / open rewind"),
            ("Ctrl+D", "exit"),
            ("@path", "file reference"),
            ("!cmd", "shell mode"),
            ("Alt+P", "prompt suggest"),
            ("Ctrl+P/N", "history"),
            ("Ctrl+R/S", "history search"),
        ],
    },
    HelpGroup {
        title: "Commands and views",
        bindings: &[
            ("/", "commands"),
            ("?", "shortcuts"),
            ("Shift+Tab", "switch agent"),
            ("Ctrl+M", "model picker"),
            ("PgUp/PgDn", "scroll"),
            ("Ctrl+T", "open/close review"),
            ("Alt+O", "review alias"),
            ("r", "rich/raw review"),
            ("Alt+T", "toggle tool summaries"),
            ("Alt+S", "subprocesses"),
            ("Ctrl+O", "copy response"),
            ("Ctrl+L", "clear screen"),
            ("Ctrl+I", "lists"),
            ("Alt+I", "focus input"),
        ],
    },
    HelpGroup {
        title: "Editing",
        bindings: &[
            ("Ctrl+G", "editor"),
            ("Ctrl+Z/Y", "undo/redo"),
            ("Ctrl+A/E", "line start/end"),
            ("Cmd+Left/Right", "line start/end"),
            ("Ctrl+F/B", "char move"),
            ("Alt+F/B", "word move"),
            ("Alt+Left/Right", "word move"),
            ("Ctrl+W", "delete prev word"),
            ("Alt+D", "delete next word"),
            ("Ctrl+U/K", "clear line/delete end"),
            ("Cmd+A/Backspace", "clear line"),
            ("Alt+U/L/C", "case change"),
        ],
    },
];

const KEY_COLUMN_WIDTH: usize = 17;
const BINDING_COLUMN_WIDTH: usize = 40;

fn column_count(width: u16) -> usize {
    (usize::from(width) / BINDING_COLUMN_WIDTH).max(1)
}

/// Rows the whole table needs at `width`, plus the hint row.
pub(super) fn help_rows(width: u16) -> usize {
    let columns = column_count(width);
    let bindings: usize = HELP_GROUPS.iter().map(|group| group.bindings.len().div_ceil(columns)).sum();
    // One title per group and one blank row between groups.
    bindings + HELP_GROUPS.len() * 2 - 1 + 1
}

fn help_lines(width: u16, styles: &ModalRenderStyles) -> Vec<Line<'static>> {
    let columns = column_count(width);
    let mut lines = Vec::with_capacity(help_rows(width));
    for group in HELP_GROUPS {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line::styled(group.title, styles.header));
        for row in group.bindings.chunks(columns) {
            let mut spans = Vec::with_capacity(row.len() * 2);
            for (index, (keys, action)) in row.iter().enumerate() {
                spans.push(Span::styled(pad_to(keys, KEY_COLUMN_WIDTH), styles.selectable));
                let action = if index + 1 < row.len() {
                    pad_to(action, BINDING_COLUMN_WIDTH - KEY_COLUMN_WIDTH)
                } else {
                    (*action).to_owned()
                };
                spans.push(Span::styled(action, styles.detail));
            }
            lines.push(Line::from(spans));
        }
    }
    lines
}

fn pad_to(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(display_width(text))))
}

/// Draw the table from row `scroll` and return the scroll offset actually
/// used, clamped so the last page stays full.
pub(super) fn render_help(frame: &mut Frame<'_>, area: Rect, scroll: usize, styles: &ModalRenderStyles) -> usize {
    let lines = help_lines(area.width, styles);
    let visible = usize::from(area.height.saturating_sub(1)).max(1);
    let scroll = scroll.min(lines.len().saturating_sub(visible));
    let end = (scroll + visible).min(lines.len());
    let hint = if visible < lines.len() {
        format!("Up/Down scroll · Esc close · {}-{end} of {}", scroll + 1, lines.len())
    } else {
        "Esc close".to_owned()
    };

    let mut page = lines[scroll..end].to_vec();
    if area.height > 1 {
        page.resize_with(visible, Line::default);
        page.push(Line::styled(hint, styles.detail));
    }
    frame.render_widget(Paragraph::new(page), area);
    scroll
}
