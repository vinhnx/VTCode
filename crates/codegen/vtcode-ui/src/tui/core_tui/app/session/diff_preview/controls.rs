//! Key hints under the diff: painting, and registration as click targets.

use super::*;
use crate::tui::core_tui::session::cta::{CtaCommand, CtaRegistry, line_text};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

pub(super) fn render_controls(frame: &mut Frame<'_>, area: Rect, preview: &DiffPreviewState, remaining_rows: usize) {
    let mut lines = control_lines(preview);
    if remaining_rows > 0 {
        lines.push(Line::from(Span::styled(format!(" +{remaining_rows} more"), Style::default().fg(Color::DarkGray))));
    }

    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::TOP)
                .border_style(Style::default().fg(Color::DarkGray)),
        ),
        area,
    );
}

pub(super) fn control_lines(preview: &DiffPreviewState) -> Vec<Line<'static>> {
    let style_context = current_diff_render_style_context();
    let confirm_key = style_file_header_new(style_context);
    let cancel_key = style_file_header_old(style_context);
    let other_key = style_hunk_header(style_context);

    match preview.mode {
        DiffPreviewMode::EditApproval => {
            let trust = match preview.trust_mode {
                TrustMode::Once => "Once",
                TrustMode::Session => "Session",
                TrustMode::Always => "Always",
                TrustMode::AutoTrust => "Auto",
            };

            vec![
                Line::from(vec![
                    Span::styled("Enter", confirm_key),
                    Span::raw(" Apply  "),
                    Span::styled("Esc", cancel_key),
                    Span::raw(" Reject  "),
                    Span::styled("Tab", other_key),
                    Span::raw("/"),
                    Span::styled("S-Tab", other_key),
                    Span::raw(" Nav"),
                ]),
                Line::from(vec![
                    Span::styled("1", other_key),
                    Span::raw("-Once "),
                    Span::styled("2", other_key),
                    Span::raw("-Sess "),
                    Span::styled("3", other_key),
                    Span::raw("-Always "),
                    Span::styled("4", other_key),
                    Span::raw("-Auto "),
                    Span::styled(format!("[{trust}]"), Style::default().add_modifier(Modifier::BOLD)),
                ]),
            ]
        }
        DiffPreviewMode::FileConflict => vec![
            Line::from(vec![
                Span::styled("Enter", confirm_key),
                Span::raw(" Proceed  "),
                Span::styled("r", other_key),
                Span::raw(" Reload  "),
                Span::styled("Esc", cancel_key),
                Span::raw(" Abort"),
            ]),
            Line::from(vec![
                Span::styled("Tab", other_key),
                Span::raw("/"),
                Span::styled("S-Tab", other_key),
                Span::raw(" Nav"),
            ]),
        ],
        DiffPreviewMode::ReadonlyReview => vec![
            Line::from(vec![
                Span::styled("Enter", confirm_key),
                Span::raw(" Back  "),
                Span::styled("Esc", cancel_key),
                Span::raw(" Back"),
            ]),
            Line::from(vec![
                Span::styled("Tab", other_key),
                Span::raw("/"),
                Span::styled("S-Tab", other_key),
                Span::raw(" Nav"),
            ]),
        ],
    }
}

/// Make the lines of [`render_controls`] clickable, below its top border.
pub(super) fn register_controls(cta: &mut CtaRegistry, area: Rect, lines: &[Line<'_>]) {
    const COMPACT_LABELS: [(&str, KeyCode, KeyModifiers); 6] = [
        ("Tab", KeyCode::Tab, KeyModifiers::NONE),
        ("S-Tab", KeyCode::BackTab, KeyModifiers::SHIFT),
        ("1-Once", KeyCode::Char('1'), KeyModifiers::NONE),
        ("2-Sess", KeyCode::Char('2'), KeyModifiers::NONE),
        ("3-Always", KeyCode::Char('3'), KeyModifiers::NONE),
        ("4-Auto", KeyCode::Char('4'), KeyModifiers::NONE),
    ];
    for (row, line) in area.rows().skip(1).zip(lines) {
        let text = line_text(line);
        cta.register_key_hints(row, &text);
        for (label, code, modifiers) in COMPACT_LABELS {
            cta.register_text(row, &text, label, CtaCommand::Key(code, modifiers));
        }
    }
}
