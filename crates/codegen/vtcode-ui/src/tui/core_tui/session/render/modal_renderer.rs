use super::help::render_help;
use super::*;
use crate::tui::config::constants::ui;
use crate::tui::core_tui::session::list_panel::input_styles_from_theme;
use crate::tui::core_tui::session::transcript_links::decorate_detected_link_lines;
use crate::tui::core_tui::style::ratatui_color_from_ansi;
use crate::tui::core_tui::types::InlineMessageKind;
use crate::tui::ui::tui::session::modal::{
    ModalBodyContext, ModalRenderStyles, PaintedHint, render_modal_body, render_wizard_modal_body,
};
use anstyle::{Ansi256Color, Color as AnsiColorEnum};
use ratatui::widgets::{Block, Clear, Fill, Paragraph, Wrap};
use tracing::warn;

fn modal_base_style(session: &Session) -> Style {
    session.styles.default_style()
}

fn modal_heading_style(session: &Session) -> Style {
    modal_base_style(session)
        .fg(ratatui_color_from_ansi(resolve_modal_chrome_ansi_color(session)))
        .add_modifier(Modifier::BOLD)
}

fn modal_title_text(session: &Session) -> &str {
    session
        .wizard_overlay()
        .map(|wizard| wizard.title.as_str())
        .or_else(|| session.modal_state().map(|modal| modal.title.as_str()))
        .unwrap_or("")
}

fn resolve_modal_chrome_ansi_color(session: &Session) -> AnsiColorEnum {
    session
        .theme
        .tool_accent
        .or(session.theme.primary)
        .or(session.theme.secondary)
        .unwrap_or(AnsiColorEnum::Ansi256(Ansi256Color(ui::SAFE_ANSI_BRIGHT_CYAN)))
}

fn modal_chrome_style(session: &Session) -> Style {
    modal_heading_style(session)
}

fn render_modal_background(frame: &mut Frame<'_>, area: Rect, style: Style) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    frame.render_widget(Clear, area);
    frame.render_widget(Block::default().style(style), area);
}

fn render_modal_divider(frame: &mut Frame<'_>, area: Rect, style: Style) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    frame.render_widget(Fill::new(ui::INLINE_BLOCK_HORIZONTAL).style(style), area);
}

pub(crate) fn floating_modal_area(area: Rect) -> Rect {
    if area.width == 0 || area.height == 0 {
        return area;
    }

    let height = (area.height / 2).max(1);
    let y = area.y.saturating_add(area.height.saturating_sub(height));
    Rect::new(area.x, y, area.width, height)
}

pub(crate) fn clip_transcript_area(transcript_area: Rect, modal_area: Rect) -> Rect {
    if transcript_area.width == 0 || transcript_area.height == 0 || modal_area.width == 0 || modal_area.height == 0 {
        return transcript_area;
    }

    let transcript_right = transcript_area.x.saturating_add(transcript_area.width);
    let transcript_bottom = transcript_area.y.saturating_add(transcript_area.height);
    let modal_right = modal_area.x.saturating_add(modal_area.width);
    let modal_bottom = modal_area.y.saturating_add(modal_area.height);
    let overlaps_horizontally = transcript_area.x < modal_right && modal_area.x < transcript_right;
    let overlaps_vertically = transcript_area.y < modal_bottom && modal_area.y < transcript_bottom;

    if !overlaps_horizontally || !overlaps_vertically {
        return transcript_area;
    }

    let clipped_height = modal_area.y.saturating_sub(transcript_area.y).min(transcript_area.height);
    Rect::new(transcript_area.x, transcript_area.y, transcript_area.width, clipped_height)
}

pub fn render_modal(session: &mut Session, frame: &mut Frame<'_>, area: Rect) {
    if !session.has_active_overlay() || area.width == 0 || area.height == 0 {
        session.set_modal_list_area(None);
        session.set_modal_text_areas(Vec::new());
        session.set_modal_link_targets(Vec::new());
        return;
    }

    let styles = modal_render_styles(session);
    let input_styles = input_styles_from_theme(&session.theme);
    // A modal owns the keyboard, so hints outside it would not run.
    session.cta.occlude(frame.area());
    session.occlude_progress_feedback(area);
    render_modal_background(frame, area, styles.background);
    let link_style = session.styles.transcript_link_style().add_modifier(Modifier::UNDERLINED);
    let hovered_link_style = link_style.patch(session.styles.hover_style());
    let workspace_root = session.workspace_root.clone();
    let last_mouse_position = session.last_mouse_position;
    let title = modal_title_text(session).trim().to_owned();
    let mut title_link_targets = Vec::new();
    let (body_area, title_area) = if title.is_empty() {
        (area, None)
    } else {
        let [title_area, top_divider_area, body_area, bottom_divider_area] = area
            .try_layout(&Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(0),
                Constraint::Length(1),
            ]))
            .unwrap_or_else(|_| {
                warn!(target: "vtcode::tui", height = area.height, "modal layout fallback to zero rects");
                [Rect::ZERO; 4]
            });
        let title_line = Line::from(Span::styled(title, styles.title));
        let (decorated_title, link_targets) = decorate_detected_link_lines(
            vec![title_line],
            title_area,
            workspace_root.as_deref(),
            last_mouse_position,
            link_style,
            hovered_link_style,
        );
        title_link_targets = link_targets;
        render_modal_background(frame, title_area, styles.background);
        frame.render_widget(Paragraph::new(decorated_title).style(styles.title).wrap(Wrap { trim: true }), title_area);
        render_modal_divider(frame, top_divider_area, styles.border);
        render_modal_divider(frame, bottom_divider_area, styles.border);
        (body_area, Some(title_area))
    };

    if let Some(wizard) = session.wizard_overlay_mut() {
        render_modal_background(frame, body_area, styles.background);
        if body_area.width == 0 || body_area.height == 0 {
            session.set_modal_list_area(None);
            session.set_modal_text_areas(Vec::new());
            session.set_modal_link_targets(Vec::new());
            return;
        }
        let mut outcome = render_wizard_modal_body(
            frame,
            body_area,
            wizard,
            &styles,
            &input_styles,
            workspace_root.as_deref(),
            last_mouse_position,
            link_style,
            hovered_link_style,
        );
        if let Some(title_area) = title_area {
            outcome.push_text_area(title_area);
            outcome.link_targets.extend(title_link_targets.clone());
        }
        session.set_modal_list_area(outcome.list_area);
        session.set_modal_text_areas(outcome.text_areas);
        session.set_modal_link_targets(outcome.link_targets);
        register_modal_hints(session, &outcome.hints);
        return;
    }

    let help_scroll = session
        .modal_state()
        .filter(|modal| modal.is_help_modal)
        .map(|modal| modal.help_scroll);
    if let Some(scroll) = help_scroll {
        render_modal_background(frame, body_area, styles.background);
        let scroll = render_help(session, frame, body_area, scroll, &styles);
        if let Some(modal) = session.modal_state_mut() {
            modal.help_scroll = scroll;
        }
        // The body owns the wheel while help is open, so it scrolls the table.
        session.set_modal_list_area(Some(body_area));
        session.set_modal_text_areas(Vec::new());
        session.set_modal_link_targets(Vec::new());
        return;
    }

    let input = session.input_manager.content().to_owned();
    let cursor = session.input_manager.cursor();
    let Some(modal) = session.modal_state_mut() else {
        session.set_modal_list_area(None);
        session.set_modal_text_areas(Vec::new());
        session.set_modal_link_targets(Vec::new());
        return;
    };

    render_modal_background(frame, body_area, styles.background);
    if body_area.width == 0 || body_area.height == 0 {
        session.set_modal_list_area(None);
        session.set_modal_text_areas(Vec::new());
        session.set_modal_link_targets(Vec::new());
        return;
    }

    let mut outcome = render_modal_body(
        frame,
        body_area,
        ModalBodyContext {
            instructions: &modal.lines,
            footer_hint: modal.footer_hint.as_deref(),
            status: modal.status.as_ref(),
            list: modal.list.as_mut(),
            styles: &styles,
            secure_prompt: modal.secure_prompt.as_ref(),
            search: modal.search.as_ref(),
            input: &input,
            cursor,
            input_styles: &input_styles,
        },
        workspace_root.as_deref(),
        last_mouse_position,
        link_style,
        hovered_link_style,
    );
    if let Some(title_area) = title_area {
        outcome.push_text_area(title_area);
        outcome.link_targets.extend(title_link_targets);
    }
    session.set_modal_list_area(outcome.list_area);
    session.set_modal_text_areas(outcome.text_areas);
    session.set_modal_link_targets(outcome.link_targets);
    register_modal_hints(session, &outcome.hints);
}

fn register_modal_hints(session: &mut Session, hints: &[PaintedHint]) {
    for hint in hints {
        session.cta.register_key_hints(hint.row, &hint.text);
    }
}

pub(crate) fn modal_render_styles(session: &Session) -> ModalRenderStyles {
    let default_style = modal_base_style(session);
    let header_style = modal_heading_style(session);
    let chrome_style = modal_chrome_style(session);
    let muted_style = session.styles.muted_text_style();
    // Secondary text (labels, subtitles, hints, dividers, badges) recedes via
    // an explicit muted color — never `Modifier::DIM`: ratatui's
    // `Cell::set_style` only inserts modifiers, so any DIM painted as an area
    // background clings to every glyph drawn on top (the whole popup used to
    // render dimmed). Option titles stay at full foreground so every choice
    // reads; the selected row pops through `highlight` (accent + bold).
    ModalRenderStyles {
        border: session.styles.border_style(),
        highlight: modal_list_highlight_style(session),
        badge: muted_style.add_modifier(Modifier::BOLD),
        header: header_style,
        selectable: default_style,
        detail: muted_style,
        search_match: header_style.add_modifier(Modifier::UNDERLINED),
        title: chrome_style,
        divider: muted_style,
        background: default_style,
        instruction_bullet: header_style,
        instruction_body: default_style,
        hint: muted_style.add_modifier(Modifier::ITALIC),
        success: session.styles.accent_style().add_modifier(Modifier::BOLD),
        warning: session.styles.warning_style().add_modifier(Modifier::BOLD),
        danger: {
            let color = session.styles.text_fallback(InlineMessageKind::Error);
            let mut style = session.styles.default_style();
            if let Some(color) = color {
                style = style.fg(ratatui_color_from_ansi(color));
            }
            style.add_modifier(Modifier::BOLD)
        },
        accent: session.styles.modal_list_highlight_style(),
    }
}

#[cfg(test)]
mod tests;
