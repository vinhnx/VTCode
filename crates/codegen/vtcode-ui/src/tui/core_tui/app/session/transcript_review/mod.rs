use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use ratatui::{
    prelude::*,
    widgets::{Block, Borders, Clear, Paragraph},
};
use ratatui_cheese::input::{Input, InputState};

use super::Session;
use crate::tui::config::constants::ui;
use crate::tui::core_tui::session::action::Action;
use crate::tui::core_tui::session::blank_status_marker;
use crate::tui::core_tui::session::cta::{self, CtaCommand};
use crate::tui::core_tui::session::list_panel::input_styles_from_theme;
use crate::tui::core_tui::session::text_utils::strip_ansi_codes;
use crate::tui::core_tui::style::{ratatui_color_from_ansi, ratatui_style_from_inline};
use crate::tui::core_tui::types::InlineMessageKind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TranscriptRenderMode {
    #[default]
    Rich,
    Raw,
}

impl TranscriptRenderMode {
    fn label(self) -> &'static str {
        match self {
            Self::Rich => "rich",
            Self::Raw => "raw",
        }
    }

    fn toggle(self) -> Self {
        match self {
            Self::Rich => Self::Raw,
            Self::Raw => Self::Rich,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ToolOutputSearchState {
    active: bool,
    pending_query: String,
    query: String,
    matches: Vec<usize>,
    current_match: Option<usize>,
    restore_scroll_top: usize,
    restore_query: String,
    restore_match: Option<usize>,
}

/// How long a search jump or focused open tints its landing row.
const REVIEW_FLASH_DURATION: Duration = Duration::from_millis(1500);

/// Transient landing-row tint: which logical row glows and when the glow
/// ends. Re-armed by every search jump and focused open; row indexes are
/// only stable until the next reflow, so rebuilds clear it.
#[derive(Clone, Debug)]
pub(crate) struct ReviewFlash {
    row: usize,
    expires_at: Instant,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum ReviewBlockKey {
    /// Position since the session began, so eviction does not rename it.
    Core(usize),
    /// The capture's id, whether or not a transcript row stands for it: that
    /// row can arrive after the capture and be evicted before it.
    Tool(u64),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ReviewSourceKind {
    Core(usize),
    Tool(usize),
}

/// Everything a block's rows depend on besides width and presentation. The
/// neighbours count because reflow puts gaps and dividers between messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReviewStamp {
    before: u64,
    own: u64,
    after: u64,
    /// The message shows its compact activity instead of its stored text.
    activity: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ReviewSource {
    key: ReviewBlockKey,
    stamp: ReviewStamp,
    kind: ReviewSourceKind,
}

/// A transcript message laid out for review. Held only near the viewport.
#[derive(Clone, Debug)]
pub(crate) struct CoreBody {
    stamp: ReviewStamp,
    /// ANSI-free rows used for search, copying, editor handoff, and raw mode.
    text: Vec<String>,
    /// The same rows, styled for rich mode.
    rich: Vec<Line<'static>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReviewRevision {
    transcript: u64,
    tool_output: u64,
    presentation: u64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ToolOutputViewerState {
    height: u16,
    index: ReviewIndex,
    /// Laid-out messages within one viewport of the screen.
    bodies: HashMap<ReviewBlockKey, CoreBody>,
    window: Option<ReviewWindow>,
    scroll_top: usize,
    search: ToolOutputSearchState,
    flash: Option<ReviewFlash>,
    mode: TranscriptRenderMode,
    focus_target: Option<u64>,
    viewer_area: Rect,
    content_area: Rect,
}

mod index;
mod render;
mod scroll;
mod search;
mod sources;
mod state;

pub(crate) use index::{ReviewEntry, ReviewIndex, wrap_rows};
use render::ReviewWindow;
#[cfg(test)]
pub(crate) use search::next_match_index;
pub(crate) use sources::{
    build_core_body, collect_review_sources, evidence_target, for_each_capture_row, for_each_matching_row,
    for_each_row_text, rich_capture_row,
};

fn rect_contains_or_empty(area: Rect, column: u16, row: u16) -> bool {
    (area.width == 0 || area.height == 0) || area.contains(Position { x: column, y: row })
}

pub(super) fn compact_activity_segments(
    session: &Session,
    metadata: &vtcode_commons::ui_protocol::CompactActivityMetadata,
) -> Vec<crate::tui::core_tui::types::InlineSegment> {
    let styles = crate::tui::ui::shell_syntax::ShellLineStyles::from_session(session);
    crate::tui::ui::shell_syntax::line_to_compact_segments(metadata, &styles)
}

pub(crate) fn render_tool_output_viewer(
    session: &mut Session,
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut ToolOutputViewerState,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let title_prefix = " Transcript Review ";
    let status = format!(" {}", state.status_label());
    let mode_label = format!(" [{}] ", state.mode.label());
    let close_label = if session.core.transcript_review_close_button_visible() {
        " [close] "
    } else {
        ""
    };
    state.set_viewer_area(area);

    let control_style = session.core.header_secondary_style().add_modifier(Modifier::BOLD);
    let title = Line::from(vec![
        Span::styled(title_prefix, session.core.section_title_style().add_modifier(Modifier::BOLD)),
        Span::styled(status, session.core.header_secondary_style()),
        Span::styled(mode_label.clone(), control_style),
        Span::styled(close_label, control_style),
    ]);
    // The title starts right of the corner and is cut at the opposite one.
    let title_text = cta::line_text(&title);
    let title_row = Rect::new(area.x.saturating_add(1), area.y, area.width.saturating_sub(2), 1);
    let block = Block::default().borders(Borders::ALL).title(title);
    frame.render_widget(Clear, area);
    frame.render_widget(block.clone(), area);
    for (label, action) in [
        (mode_label.as_str(), Action::ToggleTranscriptRenderMode),
        (close_label, Action::OpenTranscriptReview),
    ] {
        let label = label.trim();
        if !label.is_empty() {
            session
                .core
                .cta
                .register_text(title_row, &title_text, label, CtaCommand::Action(action));
        }
    }
    let inner = block.inner(area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let show_search = state.search_active();
    let show_footer =
        session.core.transcript_review_shortcut_guide_visible() && inner.height >= if show_search { 3 } else { 2 };
    let mut constraints = Vec::with_capacity(3);
    constraints.push(Constraint::Min(1));
    if show_search {
        constraints.push(Constraint::Length(2));
    }
    if show_footer {
        constraints.push(Constraint::Length(1));
    }
    let chunks = Layout::vertical(constraints).split(inner);
    let content_height = chunks[0].height;
    state.content_area = chunks[0];
    let lines = state.visible_lines(session, usize::from(content_height));
    frame.render_widget(Paragraph::new(lines).style(session.core.styles.default_style()), chunks[0]);

    if show_search && chunks.len() > 1 {
        let input_styles = input_styles_from_theme(&session.core.theme);
        let input_widget = Input::new("Search")
            .placeholder("type to search...")
            .prompt("/")
            .styles(input_styles);

        let mut input_state = InputState::new();
        let query = state.search_query().to_string();
        let cursor_steps = query.chars().count();
        input_state.set_value(query);
        input_state.set_focused(true);
        for _ in 0..cursor_steps {
            input_state.move_right();
        }

        frame.render_stateful_widget(&input_widget, chunks[1], &mut input_state);
    }

    if show_footer {
        if let Some(hint) = transcript_review_shortcut_hint(session, show_search) {
            let footer_index = chunks.len().saturating_sub(1);
            session.core.cta.register_key_hints(chunks[footer_index], &hint);
            frame.render_widget(
                Paragraph::new(Line::styled(hint, session.core.styles.default_style().dim())),
                chunks[footer_index],
            );
        }
    }
}

fn transcript_review_shortcut_hint(session: &Session, searching: bool) -> Option<String> {
    if !session.core.transcript_review_shortcut_guide_visible() {
        return None;
    }

    if searching {
        // While the search input owns keys, `q`/scroll hints don't apply:
        // typing goes to the query, Esc cancels, Enter finds.
        return Some("Esc cancel · Enter find".to_string());
    }

    let mut hints = Vec::with_capacity(5);
    if let Some(binding) = session.core.primary_binding_label(Action::OpenTranscriptReview) {
        hints.push(format!("{binding} open/close"));
    }
    if let Some(binding) = session.core.primary_binding_label(Action::ToggleTranscriptRenderMode) {
        hints.push(format!("{binding} rich/raw"));
    }
    hints.extend(["q/Esc close", "/ search", "↑/↓ scroll"].map(str::to_string));
    Some(hints.join(" · "))
}

pub(crate) fn viewer_content_width(area: Rect) -> u16 {
    area.width.saturating_sub(2).min(ui::TUI_MAX_VIEWPORT_WIDTH)
}

pub(crate) fn viewer_content_height(session: &Session, state: &ToolOutputViewerState, area: Rect) -> u16 {
    let inner_height = area.height.saturating_sub(2);
    let show_search = state.search_active();
    let show_footer =
        session.core.transcript_review_shortcut_guide_visible() && inner_height >= if show_search { 3 } else { 2 };
    let reserved_rows = usize::from(show_search) * 2 + usize::from(show_footer);
    inner_height.saturating_sub(reserved_rows as u16).max(1)
}

#[cfg(test)]
mod tests;
