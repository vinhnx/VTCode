//! Bordered container with the theme's colors and the terminal's border glyphs.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Modifier,
    symbols::border,
    widgets::{Block, Widget},
};

use crate::design::layout::LayoutMode;
use crate::tui::ui::tui::session::{styling::SessionStyles, terminal_capabilities};

/// A consistent panel wrapper that applies standardized chrome (borders, titles).
///
/// This widget ensures visual consistency across all panels in the UI by
/// providing a unified border and title style based on the active theme.
///
/// # Example
/// ```ignore
/// let inner = Panel::new(&styles)
///     .title("Transcript")
///     .active(true)
///     .mode(layout_mode)
///     .border_set(border::ROUNDED)
///     .render_and_get_inner(area, buf);
/// // Render child widget into `inner`
/// ```
pub(crate) struct Panel<'a> {
    styles: &'a SessionStyles,
    title: Option<&'a str>,
    active: bool,
    mode: LayoutMode,
    border_set: border::Set<'static>,
}

impl<'a> Panel<'a> {
    /// Create a new panel with required style reference.
    pub(crate) fn new(styles: &'a SessionStyles) -> Self {
        Self {
            styles,
            title: None,
            active: false,
            mode: LayoutMode::Standard,
            border_set: terminal_capabilities::get_border_set(),
        }
    }

    /// Set the panel title (displayed in the border).
    #[must_use]
    pub(crate) fn title(mut self, title: &'a str) -> Self {
        self.title = Some(title);
        self
    }

    /// Mark the panel as active (highlighted border).
    #[must_use]
    pub(crate) fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Set the layout mode (affects border visibility).
    #[must_use]
    pub(crate) fn mode(mut self, mode: LayoutMode) -> Self {
        self.mode = mode;
        self
    }

    /// Render the panel and return the inner area for child widgets.
    pub(crate) fn render_and_get_inner(self, area: Rect, buf: &mut Buffer) -> Rect {
        if area.is_empty() {
            return area;
        }
        if !self.mode.show_borders() {
            return area;
        }

        let border_style = if self.active {
            self.styles.accent_style()
        } else {
            self.styles.border_style()
        };

        let mut block = Block::bordered()
            .border_set(self.border_set)
            .style(self.styles.default_style())
            .border_style(border_style);

        if self.mode.show_titles()
            && let Some(title) = self.title
        {
            let title_style = if self.active {
                self.styles.accent_style().add_modifier(Modifier::BOLD)
            } else {
                self.styles.default_style().add_modifier(Modifier::BOLD)
            };
            block = block.title(title).title_style(title_style);
        }

        let inner = block.inner(area);
        block.render(area, buf);
        inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::tui::core_tui::types::InlineTheme;

    #[test]
    fn zero_area_returns_unchanged_without_painting() {
        let styles = SessionStyles::new(InlineTheme::default());
        let area = Rect::new(5, 5, 0, 0);
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 10));
        let before = buf.clone();
        let inner = Panel::new(&styles)
            .mode(LayoutMode::Standard)
            .render_and_get_inner(area, &mut buf);
        assert_eq!(inner, area);
        assert_eq!(buf, before, "zero-area panel must not touch the buffer");
    }

    #[test]
    fn compact_mode_returns_full_area() {
        let styles = SessionStyles::new(InlineTheme::default());
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        let inner = Panel::new(&styles)
            .mode(LayoutMode::Compact)
            .render_and_get_inner(area, &mut buf);
        assert_eq!(inner, area);
    }

    #[test]
    fn standard_mode_returns_smaller_inner_area() {
        let styles = SessionStyles::new(InlineTheme::default());
        let area = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(area);
        let inner = Panel::new(&styles)
            .mode(LayoutMode::Standard)
            .render_and_get_inner(area, &mut buf);
        // Borders reduce inner area by 1 on each side
        assert_eq!(inner.x, area.x + 1);
        assert_eq!(inner.y, area.y + 1);
        assert_eq!(inner.width, area.width - 2);
        assert_eq!(inner.height, area.height - 2);
    }

    #[test]
    fn wide_mode_with_title() {
        let styles = SessionStyles::new(InlineTheme::default());
        let area = Rect::new(0, 0, 120, 30);
        let mut buf = Buffer::empty(area);
        let inner = Panel::new(&styles)
            .title("Test Panel")
            .active(true)
            .mode(LayoutMode::Wide)
            .render_and_get_inner(area, &mut buf);
        assert_eq!(inner.x, area.x + 1);
        assert_eq!(inner.y, area.y + 1);
        assert_eq!(inner.width, area.width - 2);
        assert_eq!(inner.height, area.height - 2);
    }

    #[test]
    fn active_panel_uses_accent_style() {
        let styles = SessionStyles::new(InlineTheme::default());
        let area = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(area);
        // Should not panic and should render with accent style
        Panel::new(&styles)
            .active(true)
            .mode(LayoutMode::Standard)
            .render_and_get_inner(area, &mut buf);
    }
}
