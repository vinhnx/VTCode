use super::*;
use crate::tui::core_tui::ThemeConfigParser;
use crate::tui::core_tui::app::session::local_agents::{LocalAgentsState, PanelRow};
use crate::tui::core_tui::session::cta::CtaCommand;
use crate::tui::core_tui::session::list_panel::{
    SharedListPanelSections, SharedListPanelStyles, input_styles_from_theme, render_shared_list_panel,
};
use crate::tui::core_tui::session::text_utils::wrap_line;
use crate::tui::core_tui::session::{
    inline_list::{InlineListRow, list_cursor},
    list_panel::SharedListWidgetModel,
};
use crate::tui::core_tui::style::ratatui_color_from_ansi;
use crate::tui::core_tui::types::{LocalAgentEntry, LocalAgentKind};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use tui_shimmer::shimmer_spans_with_style_at_phase;

const PANEL_TITLE: &str = "Background";
/// Ends the row it is painted on.
const STOP_BUTTON: &str = " ■ ";
const STOP_BUTTON_WIDTH: u16 = 3;

/// One painted line.
enum PanelLine {
    Heading(String),
    Task {
        label: String,
        state: String,
        stoppable: bool,
    },
}

/// The painted list. `selected` and `offset` count its lines, headings too.
struct LocalAgentsPanelModel {
    lines: Vec<PanelLine>,
    selected: Option<usize>,
    offset: usize,
    visible_rows: usize,
    highlight_style: Style,
    heading_style: Style,
    /// Muted-by-color row style (theme secondary), never `Modifier::DIM` —
    /// ratatui's `Cell::set_style` only inserts modifiers, so a DIM painted
    /// over the panel sticks to every glyph drawn on top of it.
    muted_style: Style,
}

impl SharedListWidgetModel for LocalAgentsPanelModel {
    fn rows(&self, width: u16) -> Vec<(InlineListRow, u16)> {
        let max_chars = width.saturating_sub(3) as usize;
        self.lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let line = match line {
                    PanelLine::Heading(text) => {
                        Line::from(Span::styled(truncate_row(text.clone(), max_chars), self.heading_style))
                    }
                    PanelLine::Task { label, state, stoppable } => {
                        let max_chars = if *stoppable {
                            max_chars.saturating_sub(usize::from(STOP_BUTTON_WIDTH))
                        } else {
                            max_chars
                        };
                        let is_selected = self.selected == Some(index);
                        let style = if is_selected {
                            self.highlight_style
                        } else {
                            self.muted_style
                        };
                        // The label gives way first: a long one must not hide the state.
                        let state = format!(" · {state}");
                        let label_width = max_chars.saturating_sub(state.chars().count()).max(1);
                        let text = truncate_row(truncate_row(label.clone(), label_width) + &state, max_chars);
                        Line::from(vec![Span::styled(list_cursor(is_selected), style), Span::styled(text, style)])
                    }
                };
                (InlineListRow::single(line, self.muted_style), 1_u16)
            })
            .collect()
    }

    fn selected(&self) -> Option<usize> {
        self.selected
    }

    fn set_selected(&mut self, selected: Option<usize>) {
        self.selected = selected;
    }

    fn set_scroll_offset(&mut self, offset: usize) {
        self.offset = offset;
    }

    fn set_viewport_rows(&mut self, rows: u16) {
        self.visible_rows = rows as usize;
    }
}

/// Inline bottom-dock panel for subagents and background commands. Compact by
/// default; `Ctrl+E` (or a title-row click) expands it to ~75% of the available
/// panel space.
pub(crate) fn local_agents_fixed_rows() -> u16 {
    // Top+bottom border (2) + key hints (1).
    3
}

pub(crate) fn local_agents_expanded_panel_height(available_height: u16) -> u16 {
    if available_height == 0 {
        return 0;
    }
    let expanded = ((u32::from(available_height) * 75) / 100) as u16;
    expanded.max(local_agents_fixed_rows().saturating_add(1)).min(available_height)
}

/// A group's heading: its name and how many of its rows are in which state.
fn group_heading(entries: &[LocalAgentEntry], commands: bool) -> String {
    let group = || entries.iter().filter(move |entry| entry.kind.is_command() == commands);
    let live = group().filter(|entry| entry.is_loading()).count();
    let failed = group().filter(|entry| entry.status.is_failure()).count();
    let finished = group().count() - live - failed;
    let mut heading = if commands { "Commands" } else { "Subagents" }.to_string();
    for (count, state) in [(live, "running"), (failed, "failed"), (finished, "finished")] {
        if count > 0 {
            heading.push_str(&format!(" · {count} {state}"));
        }
    }
    heading
}

/// The panel's key hints for the selected row.
fn key_hints(session: &Session) -> String {
    let state = &session.local_agents_state;
    let Some(entry) = state.selected_entry() else {
        return "Esc hide".to_string();
    };
    if !session.local_agents_own_shortcuts() {
        return "↑↓ select a task to use its keys · Esc hide".to_string();
    }
    let stop = state
        .stop_step()
        .map(|step| format!("Ctrl+X {} · ", step.label()))
        .unwrap_or_default();
    if session.background_viewer_visible() {
        return format!("↑↓ switch · PgUp/PgDn scroll · {stop}Esc back");
    }
    let file = if entry.transcript_path.is_some() {
        "Alt+O file · "
    } else {
        ""
    };
    let input = if entry.kind == LocalAgentKind::ExecSession && entry.is_loading() {
        "Ctrl+R type to it · "
    } else {
        ""
    };
    format!("↑↓ select · Enter open · {stop}{input}{file}Esc hide")
}

pub fn render_local_agents(session: &mut Session, frame: &mut Frame<'_>, panel_area: Rect) {
    if panel_area.height == 0
        || panel_area.width == 0
        || !session.inline_lists_visible()
        || !session.local_agents_visible()
    {
        session.local_agents_state.set_visible_rows(0);
        session.local_agents_state.set_panel_area(None);
        return;
    }

    let panel = panel_area;
    session.local_agents_state.set_panel_area(Some(panel));
    frame.render_widget(Clear, panel);

    let default_style = default_style(session);
    // Muted by explicit color (theme secondary), never `Modifier::DIM`: DIM
    // doubles as a sticky area style in this pipeline and renders
    // near-invisible on several terminals.
    let muted_style = session.core.styles.muted_text_style();
    let highlight_style = modal_list_highlight_style(session);

    let expand_hint = if session.local_agents_state.is_expanded() {
        "Ctrl+E collapse"
    } else {
        "Ctrl+E expand"
    };
    let mut block = Block::bordered()
        .border_set(crate::tui::core_tui::session::terminal_capabilities::border_set_with_fallback(
            BorderType::Plain.to_border_set(),
        ))
        .border_style(local_agents_divider_style(session))
        .title(Span::styled(PANEL_TITLE, highlight_style));
    let hint_width = expand_hint.len() as u16;
    if session.local_agents_own_shortcuts() && usize::from(panel.width) > PANEL_TITLE.len() + expand_hint.len() + 4 {
        block = block.title(Line::from(Span::styled(expand_hint, muted_style)).right_aligned());
        let hint_area = Rect::new(panel.right() - 1 - hint_width, panel.y, hint_width, 1);
        session.core.cta.register_key_hints(hint_area, expand_hint);
    }
    let inner = block.inner(panel);
    frame.render_widget(block, panel);
    if inner.is_empty() {
        return;
    }
    let hint_area = Rect { height: 1, ..inner };
    let body = Rect { y: inner.y + 1, height: inner.height - 1, ..inner };

    let question = session.local_agents_state.stop_question();
    let (hint_line, hint_style, clickable) = match question {
        // An agent chooses its own label, so only the fixed part is clickable.
        Some((answers, label)) => {
            (format!("{answers} · {label} is still running"), highlight_style, answers.to_string())
        }
        None => {
            let hints = key_hints(session);
            (hints.clone(), muted_style, hints)
        }
    };
    session.core.cta.register_key_hints(hint_area, &clickable);
    let hint_line = truncate_row(hint_line, usize::from(hint_area.width));
    frame.render_widget(Paragraph::new(Line::styled(hint_line, hint_style)), hint_area);

    let state = &session.local_agents_state;
    let Some(selected_entry) = state.selected_entry() else {
        let empty = [
            "No background work yet.",
            "Subagents and background commands show here while they run.",
            "Ctrl+B sends a running command here. /subprocesses starts a background agent.",
        ];
        let lines = empty.map(|line| Line::styled(line, muted_style)).to_vec();
        frame.render_widget(Paragraph::new(lines), body);
        return;
    };

    // The open viewer shows the selected row in full above the panel.
    let (list_area, preview_area) = if session.background_viewer_visible() {
        (body, None)
    } else {
        let [list, _, preview] = body
            .try_layout(&Layout::horizontal([Constraint::Percentage(45), Constraint::Length(1), Constraint::Fill(1)]))
            .unwrap_or([body, Rect::ZERO, Rect::ZERO]);
        (list, Some(preview))
    };
    if let Some(preview_area) = preview_area.filter(|area| !area.is_empty()) {
        let preview = format_local_agent_preview(session, selected_entry, preview_area);
        frame.render_widget(Paragraph::new(preview).style(default_style), preview_area);
    }

    let rows = state.panel_rows();
    // The button needs a mouse, and room beside the row it belongs to.
    let stop_buttons = session.core.cta.is_enabled() && list_area.width > 4 * STOP_BUTTON_WIDTH;
    let mut list_model = LocalAgentsPanelModel {
        lines: rows.iter().map(|row| panel_line(state, *row, stop_buttons)).collect(),
        selected: rows
            .iter()
            .position(|row| state.selected().is_some_and(|index| *row == PanelRow::Entry(index))),
        offset: 0,
        visible_rows: 0,
        highlight_style,
        heading_style: default_style.add_modifier(Modifier::BOLD),
        muted_style,
    };
    render_shared_list_panel(
        frame,
        list_area,
        SharedListPanelSections::default(),
        SharedListPanelStyles {
            base_style: default_style,
            text_style: default_style,
            divider_style: None,
            input_styles: input_styles_from_theme(&session.core.theme),
            show_divider: false,
        },
        &mut list_model,
    );

    session.local_agents_state.set_visible_rows(list_model.visible_rows);
    for (row, area) in rows.iter().skip(list_model.offset).zip(list_area.rows()) {
        let PanelRow::Entry(index) = row else {
            continue;
        };
        let live = session
            .local_agents_state
            .entries()
            .get(*index)
            .is_some_and(LocalAgentEntry::is_loading);
        let mut label = area;
        if stop_buttons && live {
            label.width -= STOP_BUTTON_WIDTH;
            let button = Rect { x: label.right(), width: STOP_BUTTON_WIDTH, ..area };
            frame.render_widget(Paragraph::new(Span::styled(STOP_BUTTON, default_style)), button);
            session.core.cta.register(button, CtaCommand::StopLocalAgent(*index));
        }
        session.core.cta.register(label, CtaCommand::LocalAgentRow(*index));
    }
}

fn panel_line(state: &LocalAgentsState, row: PanelRow, stop_buttons: bool) -> PanelLine {
    match row {
        PanelRow::Heading { commands } => PanelLine::Heading(group_heading(state.entries(), commands)),
        PanelRow::Entry(index) => {
            let entry = state.entries().get(index);
            PanelLine::Task {
                // Commands may span lines; a row has one.
                label: entry
                    .map(|entry| entry.display_label.split_whitespace().collect::<Vec<_>>().join(" "))
                    .unwrap_or_default(),
                state: entry.map(|entry| state.status_text(entry)).unwrap_or_default(),
                stoppable: stop_buttons && entry.is_some_and(LocalAgentEntry::is_loading),
            }
        }
    }
}

/// The selected row in brief: what it is, then the newest lines that fit.
fn format_local_agent_preview(session: &Session, entry: &LocalAgentEntry, area: Rect) -> Vec<Line<'static>> {
    let mut lines = vec![local_agent_title_line(session, entry)];

    if let Some(summary) = entry.summary.as_deref().filter(|summary| !summary.trim().is_empty()) {
        lines.push(local_agent_status_line(session, summary, entry.is_loading()));
    }

    let preview = if entry.preview.trim().is_empty() {
        "Waiting for output..."
    } else {
        entry.preview.trim_end()
    };
    let room = usize::from(area.height).saturating_sub(lines.len());
    // Each source line fills at least one row, so earlier ones cannot show.
    let first_line = preview.lines().count().saturating_sub(room);
    let mut tail = preview
        .lines()
        .skip(first_line)
        .flat_map(|line| wrap_line(Line::from(line.to_string()), usize::from(area.width)))
        .collect::<Vec<_>>();
    lines.extend(tail.drain(tail.len().saturating_sub(room)..));
    lines
}

fn local_agent_title_line(session: &Session, entry: &LocalAgentEntry) -> Line<'static> {
    let base = default_style(session);
    let muted = session.core.styles.muted_text_style();
    let mut spans = vec![
        Span::styled(entry.display_label.clone(), base),
        Span::styled(" · ".to_string(), muted),
    ];

    let status_label = session.local_agents_state.status_text(entry);
    if entry.is_loading() && session.core.appearance.should_animate_progress_status() {
        spans.extend(shimmer_spans_with_style_at_phase(
            &status_label,
            accent_style(session),
            session.core.shimmer_state.phase(),
        ));
    } else {
        spans.push(Span::styled(status_label, accent_style(session)));
    }

    Line::from(spans)
}

fn local_agent_status_line(session: &Session, text: &str, shimmer: bool) -> Line<'static> {
    let style = session.core.styles.muted_text_style();
    if shimmer && session.core.appearance.should_animate_progress_status() {
        Line::from(shimmer_spans_with_style_at_phase(text, style, session.core.shimmer_state.phase()))
    } else {
        Line::from(Span::styled(text.to_string(), style))
    }
}

fn truncate_row(text: String, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text;
    }
    vtcode_commons::formatting::truncate_within(&text, max_chars, "…")
}

fn local_agents_divider_style(session: &Session) -> Style {
    let fallback = session.styles.accent_style().add_modifier(Modifier::BOLD);
    let Some(color_spec) = session
        .local_agents_state
        .selected_entry()
        .and_then(|entry| entry.color.as_deref())
        .filter(|value| !value.trim().is_empty())
    else {
        return fallback;
    };

    let parser = ThemeConfigParser::default();
    let Some(parsed) = parser.parse_flexible(color_spec).ok() else {
        return fallback;
    };
    let Some(color) = parsed.get_bg_color().or(parsed.get_fg_color()) else {
        return fallback;
    };

    fallback.fg(ratatui_color_from_ansi(color))
}

#[cfg(test)]
mod tests {
    use super::{
        Rect, Session, format_local_agent_preview, group_heading, local_agent_status_line, local_agent_title_line,
        local_agents_expanded_panel_height,
    };
    use crate::tui::core_tui::types::{InlineTheme, LocalAgentEntry, LocalAgentKind, LocalAgentStatus};
    use std::time::Duration;

    fn sample_entry(status: LocalAgentStatus) -> LocalAgentEntry {
        LocalAgentEntry {
            program_status: vtcode_commons::program_status::ProgramState::Idle,
            updated_at: 0,
            started_at: None,
            id: "thread-1".to_string(),
            display_label: "rust-engineer".to_string(),
            agent_name: "rust-engineer".to_string(),
            color: Some("cyan".to_string()),
            kind: LocalAgentKind::Delegated,
            status,
            summary: Some("Reviewing the workspace".to_string()),
            preview: "assistant: reviewing the workspace".to_string(),
            transcript_path: None,
            session_id: None,
        }
    }

    #[test]
    fn loading_preview_shimmers_status_lines() {
        let mut session = Session::new(InlineTheme::default(), None, 14);
        std::thread::sleep(Duration::from_millis(100));
        assert!(session.core.shimmer_state.update());

        let animated = local_agent_status_line(&session, "Reviewing the workspace", true);
        let static_line = local_agent_status_line(&session, "Reviewing the workspace", false);

        assert_ne!(animated.spans, static_line.spans);
    }

    #[test]
    fn terminal_preview_keeps_status_lines_static() {
        let session = Session::new(InlineTheme::default(), None, 14);
        let area = Rect::new(0, 0, 60, 5);
        let lines = format_local_agent_preview(&session, &sample_entry(LocalAgentStatus::Completed), area);

        assert_eq!(lines[1].spans.len(), 1);
    }

    #[test]
    fn the_preview_ends_with_the_newest_output_that_fits() {
        let session = Session::new(InlineTheme::default(), None, 14);
        let mut entry = sample_entry(LocalAgentStatus::Running);
        entry.preview = "tick 1\ntick 2\ntick 3\nlast words\n".to_string();
        let texts = |area| {
            format_local_agent_preview(&session, &entry, area)
                .iter()
                .skip(2)
                .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect::<String>())
                .collect::<Vec<_>>()
        };

        assert_eq!(texts(Rect::new(0, 0, 40, 4)), ["tick 3", "last words"]);
        // Wrapping the newest line leaves no room for the one above it.
        assert_eq!(texts(Rect::new(0, 0, 6, 4)), ["last", "words"]);
        assert!(texts(Rect::new(0, 0, 40, 2)).is_empty());
    }

    #[test]
    fn reduce_motion_keeps_loading_agent_status_static_and_visible() {
        let mut session = Session::new(InlineTheme::default(), None, 14);
        session.core.appearance.reduce_motion_mode = true;
        let mut entry = sample_entry(LocalAgentStatus::Running);
        entry.summary = Some("Reviewing the workspace".to_string());

        let title = local_agent_title_line(&session, &entry);
        let title_text = title.spans.iter().map(|span| span.content.as_ref()).collect::<String>();
        let summary = local_agent_status_line(&session, "Reviewing the workspace", true);
        let static_summary = local_agent_status_line(&session, "Reviewing the workspace", false);

        assert!(title_text.ends_with("running"), "loading status should remain visible: {title_text}");
        assert_eq!(title.spans.len(), 3, "loading status should use one static label span");
        assert_eq!(summary.spans, static_summary.spans);
        assert_eq!(summary.spans[0].content.as_ref(), "Reviewing the workspace");
    }

    #[test]
    fn headings_count_their_own_group_by_state() {
        let entry = |kind, status| LocalAgentEntry { kind, ..sample_entry(status) };
        let entries = [
            entry(LocalAgentKind::Delegated, LocalAgentStatus::Running),
            entry(LocalAgentKind::Delegated, LocalAgentStatus::Failed),
            entry(LocalAgentKind::Background, LocalAgentStatus::Error),
            entry(LocalAgentKind::Delegated, LocalAgentStatus::Completed),
            entry(LocalAgentKind::ExecSession, LocalAgentStatus::Exited { code: Some(0) }),
            entry(LocalAgentKind::ExecSession, LocalAgentStatus::Exited { code: Some(2) }),
        ];

        assert_eq!(group_heading(&entries, false), "Subagents · 1 running · 2 failed · 1 finished");
        assert_eq!(group_heading(&entries, true), "Commands · 1 failed · 1 finished");
    }

    #[test]
    fn expanded_height_is_three_quarters_with_bounds() {
        assert_eq!(local_agents_expanded_panel_height(0), 0);
        // 40 rows -> 30 rows (75%), above the 5-row minimum.
        assert_eq!(local_agents_expanded_panel_height(40), 30);
        // 13 rows -> 9 rows (75% floor), still above minimum.
        assert_eq!(local_agents_expanded_panel_height(13), 9);
        // Tiny space clamps to available, never zero-height panel.
        assert_eq!(local_agents_expanded_panel_height(4), 4);
        // Asymmetric: 39 vs 40 differ by truncation, 100 scales linearly.
        assert_eq!(local_agents_expanded_panel_height(39), 29);
        assert_eq!(local_agents_expanded_panel_height(100), 75);
    }
}
