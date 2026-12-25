use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{prelude::*, widgets::Clear};
use vtcode_commons::ui_protocol::is_quit_text;

use crate::tui::config::constants::ui;
use crate::tui::core_tui::app::session::transient::TransientSurface;
use crate::tui::core_tui::session::inline_list::{InlineListRow, list_cursor};
use crate::tui::core_tui::session::list_panel::{
    ListPanelLayout, SharedListPanelSections, SharedListPanelStyles, SharedSearchField, StaticRowsListPanelModel,
    fixed_section_rows_with_divider, input_styles_from_theme, render_shared_list_panel, rows_to_u16,
};
use crate::tui::core_tui::session::text_utils::display_width;
use crate::tui::core_tui::session::utils::line_truncation::truncate_line_with_ellipsis_if_overflow;
use crate::tui::core_tui::style::{ratatui_color_from_ansi, ratatui_style_from_inline};

use super::super::types::InlineTextStyle;
use super::{
    Session,
    slash_palette::{self, SlashPaletteUpdate, command_prefix, command_range},
};

/// A longer command name pushes only its own description out of the column.
const SLASH_NAME_COLUMN_MAX_WIDTH: usize = 24;

pub(crate) fn split_inline_slash_area(session: &mut Session, area: Rect) -> (Rect, Option<Rect>) {
    if area.height == 0 || area.width == 0 {
        session.slash_palette.clear_visible_rows();
        return (area, None);
    }

    let Some(layout) = slash_panel_layout(session) else {
        session.slash_palette.clear_visible_rows();
        return (area, None);
    };
    let (transcript_area, panel_area) = layout.split(area);
    if panel_area.is_none() {
        session.slash_palette.clear_visible_rows();
        return (transcript_area, None);
    }
    (transcript_area, panel_area)
}

pub(crate) fn render_slash_palette(session: &mut Session, frame: &mut Frame<'_>, area: Rect) {
    if area.height == 0 || area.width == 0 || !session.slash_palette_visible() || !session.inline_lists_visible() {
        session.slash_palette.clear_visible_rows();
        return;
    }
    let suggestions = session.slash_palette.suggestions();
    if suggestions.is_empty() {
        session.slash_palette.clear_visible_rows();
        return;
    }

    frame.render_widget(Clear, area);

    let rows = slash_rows(session);
    let item_count = rows.len();
    let muted_style = session.core.styles.muted_text_style();
    let highlight_style = slash_highlight_style(session);
    let name_style = slash_name_style(session);
    let description_style = slash_description_style(session);

    let selected = session.slash_palette.selected_index().filter(|index| *index < item_count);

    // Measured over every match, not the visible page, so the column holds
    // still while the list scrolls.
    let name_width = rows
        .iter()
        .map(|row| display_width(&row.name))
        .max()
        .unwrap_or(0)
        .min(SLASH_NAME_COLUMN_MAX_WIDTH);
    let row_width = usize::from(area.width);

    let rendered_rows = rows
        .into_iter()
        .enumerate()
        .map(|(idx, row)| {
            let is_selected = selected == Some(idx);
            let cursor = list_cursor(is_selected);
            let cursor_style = if is_selected { highlight_style } else { muted_style };
            let row_name_style = if is_selected { highlight_style } else { name_style };
            let row_desc_style = if is_selected {
                highlight_style
            } else {
                description_style
            };
            let padding = " ".repeat(name_width.saturating_sub(display_width(&row.name)) + 2);
            let line = Line::from(vec![
                Span::styled(cursor, cursor_style),
                Span::styled(format!("/{}", row.name), row_name_style),
                Span::raw(padding),
                Span::styled(row.description, row_desc_style),
            ]);
            (InlineListRow::single(truncate_line_with_ellipsis_if_overflow(line, row_width), muted_style), 1_u16)
        })
        .collect::<Vec<_>>();
    let offset = session.slash_palette.scroll_offset();
    let search_line =
        command_prefix(session.core.input_manager.content(), session.core.input_manager.cursor()).map(|prefix| {
            let filter = prefix.trim_start_matches('/');
            SharedSearchField {
                label: String::new(),
                placeholder: Some("command name or description".to_owned()),
                query: filter.to_owned(),
            }
        });
    let sections = SharedListPanelSections {
        header: Vec::new(),
        info: slash_palette_instructions(session),
        search: search_line,
    };
    let mut model = StaticRowsListPanelModel {
        rows: rendered_rows,
        selected,
        offset,
        visible_rows: 0,
    };
    render_shared_list_panel(
        frame,
        area,
        sections,
        SharedListPanelStyles {
            base_style: session.core.styles.default_style(),
            selected_style: Some(highlight_style),
            text_style: session.core.styles.default_style(),
            divider_style: Some(session.core.styles.border_style()),
            input_styles: input_styles_from_theme(&session.core.theme),
            show_divider: true,
        },
        &mut model,
    );

    session
        .slash_palette
        .set_visible_rows(model.visible_rows.min(ui::INLINE_LIST_MAX_ROWS));

    session.slash_palette.set_selected(model.selected);
    session.slash_palette.set_scroll_offset(model.offset);
}

fn slash_palette_instructions(session: &Session) -> Vec<Line<'static>> {
    vec![Line::from(vec![Span::styled(
        "↑↓ Navigate · Enter run · Tab complete · Esc dismiss".to_owned(),
        session.core.styles.default_style(),
    )])]
}

pub(crate) fn slash_panel_layout(session: &Session) -> Option<ListPanelLayout> {
    if !session.slash_palette_visible() || !session.inline_lists_visible() || session.slash_palette.is_empty() {
        return None;
    }

    let info_rows = slash_palette_instructions(session).len();
    let has_search_row =
        command_prefix(session.core.input_manager.content(), session.core.input_manager.cursor()).is_some();
    let search_rows = if has_search_row { 1 } else { 0 };
    let fixed_rows = fixed_section_rows_with_divider(0, info_rows, search_rows, true);
    let desired_list_rows = rows_to_u16(ui::INLINE_LIST_MAX_ROWS);
    Some(ListPanelLayout::new(fixed_rows, desired_list_rows))
}

fn handle_slash_palette_change(session: &mut Session) {
    session.core.recalculate_transcript_rows();
    session.core.enforce_scroll_bounds();
    session.core.mark_dirty();
}

pub(super) fn clear_slash_suggestions(session: &mut Session) {
    let changed = session.slash_palette.clear();
    session.close_transient_surface(TransientSurface::SlashPalette);
    if changed {
        handle_slash_palette_change(session);
    }
}

pub(super) fn update_slash_suggestions(session: &mut Session) {
    if !session.core.input_enabled() {
        return;
    }

    let Some(prefix) = command_prefix(session.core.input_manager.content(), session.core.input_manager.cursor()) else {
        clear_slash_suggestions(session);
        return;
    };
    session.ensure_inline_lists_visible_for_trigger();

    match session.slash_palette.update(Some(&prefix)) {
        SlashPaletteUpdate::NoChange => {}
        SlashPaletteUpdate::Cleared | SlashPaletteUpdate::Changed { .. } => {
            if !session.slash_palette.is_empty() {
                session.show_transient_surface(TransientSurface::SlashPalette);
            } else {
                session.close_transient_surface(TransientSurface::SlashPalette);
            }
            handle_slash_palette_change(session);
        }
    }
}

pub(crate) fn slash_navigation_available(session: &Session) -> bool {
    let has_prefix =
        command_prefix(session.core.input_manager.content(), session.core.input_manager.cursor()).is_some();
    session.core.input_enabled() && session.inline_lists_visible() && session.slash_palette_visible() && has_prefix
}

pub(super) fn move_slash_selection_up(session: &mut Session) -> bool {
    let changed = session.slash_palette.move_up();
    handle_slash_selection_change(session, changed)
}

pub(super) fn move_slash_selection_down(session: &mut Session) -> bool {
    let changed = session.slash_palette.move_down();
    handle_slash_selection_change(session, changed)
}

fn select_first_slash_suggestion(session: &mut Session) -> bool {
    let changed = session.slash_palette.select_first();
    handle_slash_selection_change(session, changed)
}

fn select_last_slash_suggestion(session: &mut Session) -> bool {
    let changed = session.slash_palette.select_last();
    handle_slash_selection_change(session, changed)
}

fn page_up_slash_suggestion(session: &mut Session) -> bool {
    let changed = session.slash_palette.page_up();
    handle_slash_selection_change(session, changed)
}

fn page_down_slash_suggestion(session: &mut Session) -> bool {
    let changed = session.slash_palette.page_down();
    handle_slash_selection_change(session, changed)
}

fn handle_slash_selection_change(session: &mut Session, changed: bool) -> bool {
    if changed {
        preview_selected_slash_suggestion(session);
        session.core.recalculate_transcript_rows();
        session.core.enforce_scroll_bounds();
        session.core.mark_dirty();
        true
    } else {
        false
    }
}

pub(super) fn select_slash_suggestion_index(session: &mut Session, index: usize) -> bool {
    let changed = session.slash_palette.select_index(index);
    handle_slash_selection_change(session, changed)
}

fn preview_selected_slash_suggestion(session: &mut Session) {
    let Some(command) = session.slash_palette.selected_command() else {
        return;
    };
    let Some(range) = command_range(session.core.input_manager.content(), session.core.input_manager.cursor()) else {
        return;
    };

    let current_input = session.core.input_manager.content();
    let prefix = &current_input[..range.start];
    let suffix = &current_input[range.end..];

    let mut new_input = String::new();
    new_input.push_str(prefix);
    new_input.push('/');
    new_input.push_str(command.name.as_str());
    let cursor_position = new_input.len();

    if !suffix.is_empty() {
        if !suffix.chars().next().is_some_and(char::is_whitespace) {
            new_input.push(' ');
        }
        new_input.push_str(suffix);
    }

    let cursor = cursor_position.min(new_input.len());
    session.core.input_manager.set_content(new_input);
    session.core.input_manager.set_cursor(cursor);
    session.mark_dirty();
}

pub(super) fn apply_selected_slash_suggestion(session: &mut Session) -> bool {
    let Some(command) = session.slash_palette.selected_command() else {
        return false;
    };

    let command_name = command.name.to_owned();

    let input_content = session.core.input_manager.content();
    let cursor_pos = session.core.input_manager.cursor();
    let Some(range) = command_range(input_content, cursor_pos) else {
        return false;
    };

    let suffix = input_content[range.end..].to_owned();
    let mut new_input = format!("/{command_name}");

    let cursor_position = if suffix.is_empty() {
        new_input.push(' ');
        new_input.len()
    } else {
        if !suffix.chars().next().is_some_and(char::is_whitespace) {
            new_input.push(' ');
        }
        let position = new_input.len();
        new_input.push_str(&suffix);
        position
    };

    session.core.input_manager.set_content(new_input);
    session.core.input_manager.set_cursor(cursor_position);

    clear_slash_suggestions(session);
    session.mark_dirty();

    true
}

fn autocomplete_slash_suggestion(session: &mut Session) -> bool {
    // Tab only completes the highlighted suggestion into the composer (with
    // a trailing space) and dismisses the palette so the user can review,
    // type args, or cancel before submitting with Enter.
    apply_selected_slash_suggestion(session)
}

pub(super) fn try_handle_slash_navigation(
    session: &mut Session,
    key: &KeyEvent,
    has_control: bool,
    has_alt: bool,
    has_command: bool,
) -> bool {
    if !slash_navigation_available(session) {
        return false;
    }

    // Block Control modifier
    if has_control {
        return false;
    }

    // Block Alt unless combined with Command for Up/Down navigation
    if has_alt && !matches!(key.code, KeyCode::Up | KeyCode::Down) {
        return false;
    }

    let handled = match key.code {
        KeyCode::Up => {
            if has_alt && !has_command {
                return false;
            }
            if has_command {
                select_first_slash_suggestion(session)
            } else {
                move_slash_selection_up(session)
            }
        }
        KeyCode::Down => {
            if has_alt && !has_command {
                return false;
            }
            if has_command {
                select_last_slash_suggestion(session)
            } else {
                move_slash_selection_down(session)
            }
        }
        KeyCode::PageUp => page_up_slash_suggestion(session),
        KeyCode::PageDown => page_down_slash_suggestion(session),
        KeyCode::Tab => autocomplete_slash_suggestion(session),
        KeyCode::BackTab => move_slash_selection_up(session),
        KeyCode::Enter => {
            // Only plain Enter accepts the highlighted suggestion. Modified
            // Enter (Shift/Ctrl/Alt/Cmd) falls through to the normal handler
            // for newline or queue behavior.
            if has_control || has_alt || has_command || key.modifiers.contains(KeyModifiers::SHIFT) {
                return false;
            }

            // Single-Enter ergonomics: complete the highlighted suggestion
            // into the composer, then fall through to the normal Enter
            // submit path in the same keypress so the command runs
            // immediately. Returning false lets `process_key` continue to
            // the generic Enter arm (busy-queue/block/help-modal
            // checks + Submit). Tab remains the complete-without-run
            // path for editing args before submitting.
            // A typed `/quit` is complete: the palette lists only `/exit`, and
            // its closest match would run an unrelated command.
            if is_quit_text(session.core.input_manager.content()) {
                clear_slash_suggestions(session);
            } else {
                let _ = apply_selected_slash_suggestion(session);
            }
            return false;
        }
        KeyCode::Esc => {
            clear_slash_suggestions(session);
            session.mark_dirty();
            true
        }
        _ => return false,
    };

    if handled {
        session.mark_dirty();
    }

    handled
}

/// Slash commands that submit directly on Enter, without requiring a
/// follow-up confirmation or argument prompt.
///
/// Enter completes the highlighted suggestion into the composer
/// (`/command `) and falls through to the normal submit path in the same
/// keypress. Tab remains complete-without-run for editing args. This set
/// decides the submit path — immediate commands submit even while busy,
/// others go through the queue/block handling.
///
/// Kept as a single source of truth so the matcher cannot drift from the set
/// of commands that behave this way.
const IMMEDIATE_SUBMIT_COMMANDS: &[&str] = &[
    "/model",
    "/files",
    "/status",
    "/stop",
    "/pause",
    "/checkup",
    "/doctor",
    "/mcp",
    "/skills",
    "/new",
    "/review",
    "/git",
    "/docs",
    "/feedback",
    "/copy",
    "/help",
    "/clear",
    "/compact",
    "/login",
    "/logout",
    "/auth",
    "/refresh-oauth",
    "/resume",
    "/continue",
    "/fork",
    "/history",
    "/transcript",
    "/exit",
    "/quit",
];

pub(crate) fn should_submit_immediately_from_palette(session: &Session) -> bool {
    let Some(command) = session.core.input_manager.content().split_whitespace().next() else {
        return false;
    };

    IMMEDIATE_SUBMIT_COMMANDS.contains(&command)
}

#[derive(Clone)]
struct SlashRow {
    name: String,
    description: String,
}

fn slash_rows(session: &Session) -> Vec<SlashRow> {
    session
        .slash_palette
        .suggestions()
        .iter()
        .map(|suggestion| match suggestion {
            slash_palette::SlashPaletteSuggestion::Static(command) => SlashRow {
                name: command.name.to_owned(),
                description: trim_redundant_usage_command(&command.description, &command.name),
            },
        })
        .collect()
}

/// Drop the redundant `/command-name` token inside a `(usage: /name …)` hint —
/// the command name is already shown at the start of the row, so repeating it
/// in the usage hint is clutter. Only strip when `/name` is followed by a space
/// (an argument signature follows), so multi-form hints like
/// `/skills, /skills manager` and the no-arg `/foo)` case are left intact.
fn trim_redundant_usage_command(description: &str, name: &str) -> String {
    const USAGE_MARKER: &str = "(usage: ";
    let Some(marker_start) = description.find(USAGE_MARKER) else {
        return description.to_owned();
    };
    let token = format!("/{name} ");
    let after_marker = marker_start + USAGE_MARKER.len();
    let Some(stripped) = description[after_marker..].strip_prefix(token.as_str()) else {
        return description.to_owned();
    };
    format!("{}{stripped}", &description[..after_marker])
}

fn slash_highlight_style(session: &Session) -> Style {
    let mut style = Style::default().add_modifier(Modifier::BOLD);
    if let Some(primary) = session.core.theme.primary.or(session.core.theme.secondary) {
        style = style.fg(ratatui_color_from_ansi(primary));
    }
    style
}

fn slash_name_style(session: &Session) -> Style {
    // Unselected command names stay bright (bold for hierarchy against the
    // muted description) in the text color: only the selected row takes the
    // accent. No `Modifier::DIM`: SGR 2 attenuation is terminal-dependent and
    // made unselected rows hard to read.
    let style = InlineTextStyle::default().bold().with_color(session.core.theme.foreground);
    ratatui_style_from_inline(&style, session.core.theme.foreground)
}

fn slash_description_style(session: &Session) -> Style {
    session.core.styles.muted_text_style()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::ui::tui::InlineTheme;

    #[test]
    fn immediate_submit_matcher_accepts_immediate_commands() {
        let mut session = Session::new(InlineTheme::default(), None, 20);
        session.set_input("/files".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("   /status   ".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/history".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/mcp".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/skills".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/review".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/resume".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/fork".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/stop".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/pause".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/login".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/logout".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/auth".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/refresh-oauth".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/compact".to_string());
        assert!(should_submit_immediately_from_palette(&session));

        session.set_input("/feedback".to_string());
        assert!(should_submit_immediately_from_palette(&session));
    }

    #[test]
    fn immediate_submit_matcher_rejects_argument_driven_commands() {
        let mut session = Session::new(InlineTheme::default(), None, 20);
        session.set_input("/command echo hello".to_string());
        assert!(!should_submit_immediately_from_palette(&session));

        session.set_input("/review-template src/lib.rs".to_string());
        assert!(!should_submit_immediately_from_palette(&session));

        session.set_input(format!("/{name}", name = "mode"));
        assert!(!should_submit_immediately_from_palette(&session));
    }

    #[test]
    fn slash_palette_instructions_hide_filter_hint_row() {
        let session = Session::new(InlineTheme::default(), None, 20);
        let instructions = slash_palette_instructions(&session);

        assert_eq!(instructions.len(), 1);
        let text: String = instructions[0]
            .spans
            .iter()
            .map(|span| span.content.clone().into_owned())
            .collect();
        assert!(text.contains("↑↓ Navigate"));
        assert!(text.contains("Esc dismiss"));
        assert!(!text.contains("Type to filter slash commands"));
    }

    #[test]
    fn trim_redundant_usage_command_strips_command_name_before_args() {
        let result = trim_redundant_usage_command("Guided workspace setup (usage: /init [--force])", "init");
        assert_eq!(result, "Guided workspace setup (usage: [--force])");
    }

    #[test]
    fn trim_redundant_usage_command_leaves_multiform_hints_intact() {
        // "/skills, /skills manager" — the comma form must not become ", /skills manager".
        let result =
            trim_redundant_usage_command("Open interactive skills manager (usage: /skills, /skills manager)", "skills");
        assert_eq!(result, "Open interactive skills manager (usage: /skills, /skills manager)");
    }

    #[test]
    fn trim_redundant_usage_command_leaves_descriptions_without_usage_intact() {
        let result = trim_redundant_usage_command("Review current diff", "review");
        assert_eq!(result, "Review current diff");
    }
}
