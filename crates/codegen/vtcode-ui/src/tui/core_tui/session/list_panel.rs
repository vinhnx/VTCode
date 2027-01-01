use ratatui::{
    prelude::*,
    widgets::{Block, Fill, Paragraph, Wrap},
};
use ratatui_cheese::input::{Input, InputState, InputStyles};
use ratatui_cheese::theme::Palette;

use super::inline_list::{InlineListRenderOptions, InlineListRow, render_inline_list_with_options};
use super::styling::muted_color;
use crate::tui::core_tui::style::ratatui_color_from_ansi;
use crate::tui::ui::tui::types::InlineTheme;

pub(crate) trait SharedListWidgetModel {
    fn rows(&self, width: u16) -> Vec<(InlineListRow, u16)>;
    fn selected(&self) -> Option<usize>;
    fn set_selected(&mut self, selected: Option<usize>);
    fn set_scroll_offset(&mut self, offset: usize);
    fn set_viewport_rows(&mut self, _rows: u16) {}
}

pub(crate) struct StaticRowsListPanelModel {
    pub rows: Vec<(InlineListRow, u16)>,
    pub selected: Option<usize>,
    pub offset: usize,
    pub visible_rows: usize,
}

impl SharedListWidgetModel for StaticRowsListPanelModel {
    fn rows(&self, _width: u16) -> Vec<(InlineListRow, u16)> {
        self.rows.clone()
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

pub(crate) fn split_bottom_list_panel(area: Rect, fixed_rows: u16, desired_list_rows: u16) -> (Rect, Option<Rect>) {
    if area.width == 0 || area.height == 0 {
        return (area, None);
    }

    let max_panel_height = area.height.saturating_sub(1);
    if max_panel_height <= fixed_rows {
        return (area, None);
    }

    let desired_height = fixed_rows.saturating_add(desired_list_rows.max(1));
    let panel_height = desired_height.min(max_panel_height);
    let [content_area, panel_area] = area
        .try_layout(&Layout::vertical([Constraint::Min(1), Constraint::Length(panel_height)]))
        // Unreachable: `panel_height <= max_panel_height = height - 1`, so the
        // split always fits. Fail closed (empty panel) instead of letting both
        // halves claim the full area and overdraw.
        .unwrap_or([area, Rect::ZERO]);
    (content_area, Some(panel_area))
}

pub(crate) fn rows_to_u16(rows: usize) -> u16 {
    rows.min(u16::MAX as usize) as u16
}

pub(crate) fn fixed_section_rows(header_rows: usize, info_rows: usize, search_rows: u16) -> u16 {
    fixed_section_rows_with_divider(header_rows, info_rows, search_rows, false)
}

pub(crate) fn fixed_section_rows_with_divider(
    header_rows: usize,
    info_rows: usize,
    search_rows: u16,
    has_divider: bool,
) -> u16 {
    rows_to_u16(header_rows)
        .saturating_add(rows_to_u16(info_rows))
        .saturating_add(search_rows)
        .saturating_add(u16::from(has_divider))
}

/// Rows reserved by the search field: 0 when absent, 1 when the label is empty
/// (prompt-only, no title row), 2 when a title label is rendered above the input.
fn search_field_rows(field: Option<&SharedSearchField>) -> u16 {
    match field {
        Some(field) if field.label.is_empty() => 1,
        Some(_) => 2,
        None => 0,
    }
}

/// Row budget of a panel: fixed rows above the list, the list itself, and the
/// key hints below it.
pub(crate) struct ListPanelLayout {
    leading_rows: u16,
    footer_rows: u16,
    desired_list_rows: u16,
}

impl ListPanelLayout {
    pub(crate) fn new(leading_rows: u16, footer_rows: usize, desired_list_rows: u16) -> Self {
        Self {
            leading_rows,
            footer_rows: rows_to_u16(footer_rows),
            desired_list_rows,
        }
    }

    fn fixed_rows(&self) -> u16 {
        self.leading_rows.saturating_add(self.footer_rows)
    }

    pub(crate) fn split(&self, area: Rect) -> (Rect, Option<Rect>) {
        split_bottom_list_panel(area, self.fixed_rows(), self.desired_list_rows)
    }

    pub(crate) fn visible_list_rows(&self, panel_area: Rect) -> usize {
        panel_area.height.saturating_sub(self.fixed_rows()).into()
    }

    pub(crate) fn row_index(&self, panel_area: Rect, column: u16, row: u16) -> Option<usize> {
        if row < panel_area.y
            || row >= panel_area.y.saturating_add(panel_area.height)
            || column < panel_area.x
            || column >= panel_area.x.saturating_add(panel_area.width)
        {
            return None;
        }

        let relative_row = row.saturating_sub(panel_area.y);
        if relative_row < self.leading_rows {
            return None;
        }

        let list_row = usize::from(relative_row - self.leading_rows);
        let visible_rows = self.visible_list_rows(panel_area);
        (list_row < visible_rows).then_some(list_row)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SharedSearchField {
    pub label: String,
    pub placeholder: Option<String>,
    pub query: String,
}

#[derive(Default)]
pub(crate) struct SharedListPanelSections {
    pub header: Vec<Line<'static>>,
    pub info: Vec<Line<'static>>,
    pub search: Option<SharedSearchField>,
    /// Key hints, drawn after the list so content comes before instructions.
    pub footer: Vec<Line<'static>>,
}

#[derive(Clone)]
pub(crate) struct SharedListPanelStyles {
    pub base_style: Style,
    pub text_style: Style,
    pub divider_style: Option<Style>,
    pub input_styles: InputStyles,
    pub show_divider: bool,
}

/// Build `InputStyles` from the app's `InlineTheme`.
pub(crate) fn input_styles_from_theme(theme: &InlineTheme) -> InputStyles {
    let muted = muted_color(theme).map_or(Color::Gray, ratatui_color_from_ansi);
    let surface = theme.background.map_or(Color::Reset, ratatui_color_from_ansi);
    let palette = Palette {
        foreground: theme.foreground.map_or(Color::White, ratatui_color_from_ansi),
        muted,
        faint: muted,
        primary: theme.primary.map_or(Color::Cyan, ratatui_color_from_ansi),
        secondary: theme.secondary.map_or(Color::Gray, ratatui_color_from_ansi),
        surface,
        border: muted,
        highlight: theme.primary.map_or(Color::Cyan, ratatui_color_from_ansi),
        on_highlight: Color::Black,
        error: Color::Red,
        success: Color::Green,
    };
    InputStyles::from_palette(&palette)
}

/// Draw a filter field with the cursor after the query.
pub(crate) fn render_search_field(
    frame: &mut Frame<'_>,
    area: Rect,
    (label, placeholder, query): (&str, Option<&str>, &str),
    input_styles: &InputStyles,
) {
    if area.is_empty() {
        return;
    }
    let input_widget = Input::new(label)
        .prompt(">")
        .placeholder(placeholder.unwrap_or("Type to filter..."))
        .styles(input_styles.clone());

    let mut input_state = InputState::new();
    input_state.set_value(query.to_owned());
    input_state.set_focused(true);
    for _ in query.chars() {
        input_state.move_right();
    }

    frame.render_stateful_widget(&input_widget, area, &mut input_state);
}

/// Returns the area of the footer lines, empty when there are none.
pub(crate) fn render_shared_list_panel<M: SharedListWidgetModel>(
    frame: &mut Frame<'_>,
    area: Rect,
    sections: SharedListPanelSections,
    styles: SharedListPanelStyles,
    model: &mut M,
) -> Rect {
    if area.width == 0 || area.height == 0 {
        return Rect::ZERO;
    }
    let inner = area;
    frame.render_widget(Block::default().style(styles.base_style), inner);

    let mut constraints = Vec::new();
    let header_rows = rows_to_u16(sections.header.len());
    if header_rows > 0 {
        constraints.push(Constraint::Length(header_rows));
    }

    let info_rows = rows_to_u16(sections.info.len());
    if info_rows > 0 {
        constraints.push(Constraint::Length(info_rows));
    }

    let search_rows = search_field_rows(sections.search.as_ref());
    if search_rows > 0 {
        constraints.push(Constraint::Length(search_rows));
    }
    let divider_style = styles
        .divider_style
        .filter(|_| styles.show_divider && (header_rows > 0 || info_rows > 0 || search_rows > 0));
    if divider_style.is_some() {
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Min(1));
    let footer_rows = rows_to_u16(sections.footer.len());
    if footer_rows > 0 {
        constraints.push(Constraint::Length(footer_rows));
    }

    let chunks = Layout::vertical(constraints).split(inner);
    if chunks.is_empty() {
        return Rect::ZERO;
    }
    // Section text keeps the caller's `text_style` verbatim: adding `DIM`
    // here double-dims modal footers/hints (ratatui's `Cell::set_style`
    // only inserts modifiers, so it also clings to any span patched on
    // top). Muted receding is expressed as a color, not an intensity.
    let section_text_style = styles.text_style;

    let mut idx = 0usize;
    if header_rows > 0 {
        frame.render_widget(Paragraph::new(sections.header).style(section_text_style), chunks[idx]);
        idx += 1;
    }

    if info_rows > 0 {
        frame.render_widget(
            Paragraph::new(sections.info)
                .style(section_text_style)
                .wrap(Wrap { trim: true }),
            chunks[idx],
        );
        idx += 1;
    }

    if let Some(search) = sections.search.as_ref()
        && idx < chunks.len()
    {
        render_search_field(
            frame,
            chunks[idx],
            (&search.label, search.placeholder.as_deref(), &search.query),
            &styles.input_styles,
        );
        idx += 1;
    }

    if let Some(divider_style) = divider_style
        && idx < chunks.len()
    {
        frame.render_widget(
            Fill::new(crate::tui::config::constants::ui::INLINE_BLOCK_HORIZONTAL).style(divider_style),
            chunks[idx],
        );
        idx += 1;
    }

    if idx >= chunks.len() {
        return Rect::ZERO;
    }

    let list_area = chunks[idx];
    let footer_area = chunks.get(idx + 1).copied().unwrap_or(Rect::ZERO);
    if footer_rows > 0 {
        frame.render_widget(Paragraph::new(sections.footer).style(section_text_style), footer_area);
    }
    model.set_viewport_rows(list_area.height);

    let rows = model.rows(list_area.width);
    if rows.is_empty() {
        model.set_selected(None);
        model.set_scroll_offset(0);
    } else {
        let selected = model.selected().filter(|index| *index < rows.len());
        // A row of the next item helps scrolling, but not at the cost of the
        // selected item's own text in a short panel.
        let peek_rows = crate::tui::config::constants::ui::INLINE_LIST_SCROLL_PADDING;
        let selected_rows = selected.map_or(0, |index| rows[index].1);
        let peek_fits = selected_rows.saturating_add(peek_rows.saturating_mul(2)) <= list_area.height;
        let widget_state = render_inline_list_with_options(
            frame,
            list_area,
            rows,
            selected,
            InlineListRenderOptions {
                base_style: styles.base_style,
                scroll_padding: if peek_fits { peek_rows } else { 0 },
            },
        );
        model.set_selected(widget_state.selected);
        model.set_scroll_offset(widget_state.scroll_offset_index());
    }
    footer_area
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::config::constants::ui;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn shared_list_panel_renders_divider_before_list_when_enabled() {
        let backend = TestBackend::new(40, 6);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        let mut model = StaticRowsListPanelModel {
            rows: vec![(
                InlineListRow::single(
                    Line::from(Span::styled("Item A".to_string(), Style::default())),
                    Style::default(),
                ),
                1,
            )],
            selected: Some(0),
            offset: 0,
            visible_rows: 0,
        };

        terminal
            .draw(|frame| {
                render_shared_list_panel(
                    frame,
                    Rect::new(0, 0, 40, 6),
                    SharedListPanelSections {
                        header: vec![Line::from("Header")],
                        info: vec![Line::from("Info")],
                        search: Some(SharedSearchField {
                            label: "Search".to_string(),
                            placeholder: Some("query".to_string()),
                            query: String::new(),
                        }),
                        footer: Vec::new(),
                    },
                    SharedListPanelStyles {
                        base_style: Style::default(),
                        text_style: Style::default(),
                        divider_style: Some(Style::default()),
                        input_styles: InputStyles::default(),
                        show_divider: true,
                    },
                    &mut model,
                );
            })
            .expect("list panel render");

        let buffer = terminal.backend().buffer();
        let divider_row = (0..buffer.area.width)
            .filter_map(|x| buffer.cell((x, 4)).map(|cell| cell.symbol().to_string()))
            .collect::<String>()
            .trim_end()
            .to_string();

        assert_eq!(divider_row, ui::INLINE_BLOCK_HORIZONTAL.repeat(buffer.area.width as usize));
    }

    #[test]
    fn hints_follow_the_list_and_only_list_rows_take_clicks() {
        let rows = (0..9)
            .map(|index| (InlineListRow::single(Line::from(format!("Item {index}")), Style::default()), 1))
            .collect();
        let mut model = StaticRowsListPanelModel {
            rows,
            selected: Some(0),
            offset: 0,
            visible_rows: 0,
        };
        // Two rows above the list, one below, and room for only three items.
        let layout = ListPanelLayout::new(fixed_section_rows(1, 1, 0), 1, 9);
        let area = Rect::new(0, 4, 12, 6);
        let mut terminal = Terminal::new(TestBackend::new(12, 10)).expect("test terminal");
        terminal
            .draw(|frame| {
                render_shared_list_panel(
                    frame,
                    area,
                    SharedListPanelSections {
                        header: vec![Line::from("Header")],
                        info: vec![Line::from("Info")],
                        footer: vec![Line::from("Esc close")],
                        ..Default::default()
                    },
                    SharedListPanelStyles {
                        base_style: Style::default(),
                        text_style: Style::default(),
                        divider_style: None,
                        input_styles: InputStyles::default(),
                        show_divider: false,
                    },
                    &mut model,
                );
            })
            .expect("list panel render");

        let buffer = terminal.backend().buffer();
        let text = |row| {
            let line: String = (0..12).map(|x| buffer[(x, row)].symbol()).collect();
            line.trim_end().to_owned()
        };
        assert_eq!([4, 5, 6, 8, 9].map(text), ["Header", "Info", "Item 0", "Item 2", "Esc close"]);
        assert_eq!(model.visible_rows, layout.visible_list_rows(area));
        assert_eq!([5, 6, 8, 9].map(|row| layout.row_index(area, 0, row)), [None, Some(0), Some(2), None]);
    }

    #[test]
    fn a_short_panel_shows_the_selected_item_before_peeking_at_the_next() {
        let item = |name: &str| {
            let lines = (1..=4).map(|part| Line::from(format!("{name}{part}"))).collect();
            (InlineListRow { lines, style: Style::default() }, 4)
        };
        let mut model = StaticRowsListPanelModel {
            rows: vec![item("a"), item("b"), item("c")],
            selected: Some(1),
            offset: 0,
            visible_rows: 0,
        };
        let mut terminal = Terminal::new(TestBackend::new(4, 4)).expect("test terminal");
        terminal
            .draw(|frame| {
                let styles = SharedListPanelStyles {
                    base_style: Style::default(),
                    text_style: Style::default(),
                    divider_style: None,
                    input_styles: InputStyles::default(),
                    show_divider: false,
                };
                render_shared_list_panel(frame, frame.area(), SharedListPanelSections::default(), styles, &mut model);
            })
            .expect("list panel render");

        let buffer = terminal.backend().buffer();
        let shown = [0, 1, 2, 3].map(|row| format!("{}{}", buffer[(0, row)].symbol(), buffer[(1, row)].symbol()));
        assert_eq!(shown, ["b1", "b2", "b3", "b4"]);
    }
}
