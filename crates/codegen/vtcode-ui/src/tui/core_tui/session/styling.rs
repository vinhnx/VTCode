use anstyle::{AnsiColor, Color as AnsiColorEnum, RgbColor};
use ratatui::prelude::*;

use crate::tui::config::constants::ui;
use crate::tui::ui::tui::{
    style::{ratatui_color_from_ansi, ratatui_style_from_inline},
    types::{InlineMessageKind, InlineTextStyle, InlineTheme},
};

use super::message::MessageLine;

fn mix(color: RgbColor, target: RgbColor, ratio: f32) -> RgbColor {
    let ratio = ratio.clamp(ui::THEME_MIX_RATIO_MIN, ui::THEME_MIX_RATIO_MAX);
    let blend = |c: u8, t: u8| -> u8 {
        let c = c as f32;
        let t = t as f32;
        ((c + (t - c) * ratio).round()).clamp(ui::THEME_BLEND_CLAMP_MIN, ui::THEME_BLEND_CLAMP_MAX) as u8
    };

    RgbColor(blend(color.0, target.0), blend(color.1, target.1), blend(color.2, target.2))
}

/// Composer surface: the theme background tinted slightly toward its text.
fn composer_surface(background: AnsiColorEnum, foreground: Option<AnsiColorEnum>) -> AnsiColorEnum {
    match (background, foreground) {
        (AnsiColorEnum::Rgb(bg), Some(AnsiColorEnum::Rgb(fg))) => {
            AnsiColorEnum::Rgb(mix(bg, fg, ui::THEME_INPUT_BACKGROUND_MIX_RATIO))
        }
        (color, _) => color,
    }
}

/// Grey role for secondary text and chrome: the theme's own text color,
/// receded toward its background.
///
/// `InlineTheme::secondary` is an accent (orange in Noir), so chrome painted
/// with it competes with content. The composer surface is the reference
/// because it sits closer to the text than the canvas does: a tint that clears
/// the contrast floor there clears it on the canvas too. Receding needs true-color
/// math, so themes without both RGB colors keep the accent chain.
pub(crate) fn muted_color(theme: &InlineTheme) -> Option<AnsiColorEnum> {
    match (theme.foreground, theme.background) {
        (Some(foreground @ AnsiColorEnum::Rgb(_)), Some(background @ AnsiColorEnum::Rgb(_))) => {
            Some(crate::theme::recede_toward_background(
                foreground,
                composer_surface(background, Some(foreground)),
                ui::THEME_MUTED_TEXT_RECEDE_RATIO,
                ui::THEME_MIN_CONTRAST_RATIO,
            ))
        }
        _ => theme.secondary.or(theme.foreground),
    }
}

/// Grey role for rules and borders: quieter than [`muted_color`], because a
/// rule only separates content and must not compete with the text beside it.
///
/// `None` without true-color theme colors, where there is nothing to blend.
fn rule_color(theme: &InlineTheme) -> Option<AnsiColorEnum> {
    match (theme.foreground, theme.background) {
        (Some(foreground @ AnsiColorEnum::Rgb(_)), Some(background @ AnsiColorEnum::Rgb(_))) => {
            Some(crate::theme::recede_toward_background(
                foreground,
                background,
                ui::THEME_RULE_RECEDE_RATIO,
                ui::THEME_RULE_MIN_CONTRAST_RATIO,
            ))
        }
        _ => None,
    }
}

/// Styling utilities for the Session UI
pub struct SessionStyles {
    theme: InlineTheme,
}

impl SessionStyles {
    pub(crate) fn new(theme: InlineTheme) -> Self {
        Self { theme }
    }

    pub(crate) fn set_theme(&mut self, theme: InlineTheme) {
        self.theme = theme;
    }

    /// Get the modal list highlight style (Select-style: primary fg, no bg change)
    pub(crate) fn modal_list_highlight_style(&self) -> Style {
        let accent = self.theme.primary.or(self.theme.tool_accent).or(self.theme.foreground);
        let mut style = self.default_style().add_modifier(Modifier::BOLD);
        if let Some(accent) = accent {
            style = style.fg(ratatui_color_from_ansi(accent));
        }
        style
    }

    /// Get the default style with both foreground and background from the theme.
    /// Painting the theme background ensures readability regardless of terminal
    /// color scheme (e.g. a light theme on a dark terminal no longer appears blank).
    pub(crate) fn default_style(&self) -> Style {
        let mut style = Style::default();
        if let Some(background) = self.theme.background.map(ratatui_color_from_ansi) {
            style = style.bg(background);
        }
        if let Some(foreground) = self.theme.foreground.map(ratatui_color_from_ansi) {
            style = style.fg(foreground);
        }
        style
    }

    /// Get the default inline style
    #[cfg(test)]
    pub(crate) fn default_inline_style(&self) -> InlineTextStyle {
        InlineTextStyle {
            color: self.theme.foreground,
            ..InlineTextStyle::default()
        }
    }

    /// Get the accent inline style
    pub(crate) fn accent_inline_style(&self) -> InlineTextStyle {
        InlineTextStyle {
            color: self.theme.primary.or(self.theme.foreground),
            ..InlineTextStyle::default()
        }
    }

    /// Get the accent style
    pub(crate) fn accent_style(&self) -> Style {
        ratatui_style_from_inline(&self.accent_inline_style(), self.theme.foreground)
    }

    /// Get the warning style (amber token, falling back to the theme foreground).
    ///
    /// Reuses the canonical [`Self::text_fallback`] chain for `Warning` so this
    /// style cannot drift from the semantic warning color.
    pub(crate) fn warning_style(&self) -> Style {
        let color = self.text_fallback(InlineMessageKind::Warning);
        ratatui_style_from_inline(&InlineTextStyle { color, ..InlineTextStyle::default() }, self.theme.foreground)
    }

    /// Style of anything clickable while the pointer is on it.
    pub(crate) fn hover_style(&self) -> Style {
        self.accent_style().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    }

    pub(crate) fn transcript_link_style(&self) -> Style {
        let style = InlineTextStyle {
            color: self.theme.tool_accent.or(self.theme.primary).or(self.theme.foreground),
            ..InlineTextStyle::default()
        };
        ratatui_style_from_inline(&style, self.theme.foreground)
    }

    /// Border and rule style, never bold.
    ///
    /// True-color themes recede by color; `Modifier::DIM` varies by terminal,
    /// so it is only the fallback for themes that offer no colors to blend.
    pub(crate) fn border_style(&self) -> Style {
        if let Some(color) = rule_color(&self.theme) {
            return Style::default().fg(ratatui_color_from_ansi(color));
        }
        let color = muted_color(&self.theme);
        ratatui_style_from_inline(&InlineTextStyle { color, ..InlineTextStyle::default() }, self.theme.foreground)
            .add_modifier(Modifier::DIM)
    }

    /// Quieten one span of an informational notice, keeping its hue.
    ///
    /// Same rule as [`Self::border_style`]: recede by color, and use
    /// `Modifier::DIM` only where there is no true color to blend.
    pub(crate) fn notice_span_style(&self, style: Style) -> Style {
        match (style.fg, self.theme.background) {
            (Some(Color::Rgb(r, g, b)), Some(background @ AnsiColorEnum::Rgb(_))) => {
                style.fg(ratatui_color_from_ansi(crate::theme::recede_toward_background(
                    AnsiColorEnum::Rgb(RgbColor(r, g, b)),
                    composer_surface(background, self.theme.foreground),
                    ui::THEME_MUTED_TEXT_RECEDE_RATIO,
                    ui::THEME_MIN_CONTRAST_RATIO,
                )))
            }
            _ => style.add_modifier(Modifier::DIM),
        }
    }

    /// Muted foreground for secondary text (context labels, subtitles, hints).
    ///
    /// Deliberately an explicit color — [`muted_color`] with a `Gray`
    /// fallback, shared with `input_styles_from_theme` — instead of `Modifier::DIM`: DIM renders as SGR 2, which several
    /// terminals attenuate to near-invisible, and ratatui's `Cell::set_style`
    /// only ever *inserts* modifiers, so a DIM painted as an area background
    /// sticks to every glyph drawn on top of it and mutes otherwise-bright
    /// text. Same no-DIM rule the diff gutter styles follow.
    pub(crate) fn muted_text_style(&self) -> Style {
        let color = muted_color(&self.theme).map(ratatui_color_from_ansi).unwrap_or(Color::Gray);
        self.default_style().fg(color)
    }

    pub(crate) fn input_background_style(&self) -> Style {
        let mut style = self.default_style();
        let Some(background) = self.theme.background else {
            return style;
        };

        style = style.bg(ratatui_color_from_ansi(composer_surface(background, self.theme.foreground)));
        style
    }

    /// Preserve theme foreground contrast while using the composer tint where
    /// it remains readable. Some light themes sit close to the AA floor.
    pub(crate) fn sticky_prompt_style(&self) -> Style {
        let style = self.input_background_style();
        if let (Some(Color::Rgb(fr, fg, fb)), Some(Color::Rgb(br, bg, bb))) = (style.fg, style.bg)
            && crate::theme::contrast_ratio(RgbColor(fr, fg, fb), RgbColor(br, bg, bb)) < ui::THEME_MIN_CONTRAST_RATIO
        {
            return self.default_style();
        }
        style
    }

    /// Get the prefix style for a message line
    pub(crate) fn prefix_style(&self, line: &MessageLine) -> InlineTextStyle {
        let fallback = self.text_fallback(line.kind).or(self.theme.foreground);

        let color = line.segments.iter().find_map(|segment| segment.style.color).or(fallback);

        InlineTextStyle { color, ..InlineTextStyle::default() }
    }

    /// Get the fallback text color for a message kind
    pub(crate) fn text_fallback(&self, kind: InlineMessageKind) -> Option<AnsiColorEnum> {
        match kind {
            // Assistant content should be legible and clearly distinct from subdued PTY output.
            InlineMessageKind::Agent => self.theme.foreground.or(self.theme.primary),
            InlineMessageKind::Policy => self.theme.primary.or(self.theme.foreground),
            InlineMessageKind::User => self.theme.foreground,
            InlineMessageKind::Tool => self.theme.primary.or(self.theme.foreground),
            InlineMessageKind::Error => self.theme.error.or(Some(AnsiColor::Red.into())).or(self.theme.foreground),
            InlineMessageKind::Warning => {
                self.theme.warning.or(Some(AnsiColor::Yellow.into())).or(self.theme.foreground)
            }
            InlineMessageKind::Pty => self.theme.pty_body.or(self.theme.tool_body).or(self.theme.foreground),
            InlineMessageKind::Info => self.theme.foreground,
        }
    }

    /// Get the message divider style
    ///
    /// Section dividers (`User` turn breaks and `Agent` synthesis after tool
    /// work) share [`Self::border_style`], never bold or background. Full-width shape keeps the break
    /// glanceable while the muted tone avoids clutter.
    pub(crate) fn message_divider_style(&self, _kind: InlineMessageKind) -> Style {
        self.border_style()
    }
}

#[cfg(test)]
mod tests {
    use anstyle::Color as AnsiColorEnum;
    use ratatui::style::Color;

    use super::*;

    #[test]
    fn warning_style_prefers_explicit_theme_warning() {
        let theme = InlineTheme {
            warning: Some(AnsiColorEnum::Rgb(RgbColor(0xAB, 0xCD, 0xEF))),
            foreground: Some(AnsiColorEnum::Rgb(RgbColor(0x11, 0x22, 0x33))),
            ..InlineTheme::default()
        };

        assert_eq!(
            SessionStyles::new(theme).warning_style().fg,
            Some(Color::Rgb(0xAB, 0xCD, 0xEF)),
            "explicit warning token must win"
        );
    }

    #[test]
    fn warning_style_falls_back_to_amber_not_foreground() {
        // With no warning token, the canonical `text_fallback(Warning)` chain
        // supplies amber — not the theme foreground.
        let theme = InlineTheme {
            foreground: Some(AnsiColorEnum::Rgb(RgbColor(0x11, 0x22, 0x33))),
            ..InlineTheme::default()
        };

        assert_eq!(
            SessionStyles::new(theme).warning_style().fg,
            Some(Color::Yellow),
            "missing warning token must fall back to amber"
        );
    }

    fn inline_theme(theme_id: &str) -> InlineTheme {
        crate::theme::set_active_theme(theme_id).expect("built-in theme");
        crate::tui::core_tui::style::theme_from_styles(&crate::theme::active_styles())
    }

    fn rgb(color: Option<Color>) -> RgbColor {
        match color {
            Some(Color::Rgb(r, g, b)) => RgbColor(r, g, b),
            other => panic!("expected true color, got {other:?}"),
        }
    }

    #[test]
    fn noir_muted_text_is_grey_not_the_orange_accent() {
        let theme = inline_theme("noir");
        let muted = rgb(SessionStyles::new(theme).muted_text_style().fg);
        let spread = muted.0.max(muted.1).max(muted.2) - muted.0.min(muted.1).min(muted.2);
        assert!(spread <= 4, "muted text must be neutral in Noir, got {muted:?}");
    }

    #[test]
    fn muted_text_reads_on_the_canvas_and_the_composer_in_every_theme() {
        for id in crate::theme::available_themes() {
            let styles = SessionStyles::new(inline_theme(id));
            let muted = rgb(styles.muted_text_style().fg);
            let text = rgb(styles.default_style().fg);
            for (name, surface) in [
                ("canvas", rgb(styles.default_style().bg)),
                ("composer", rgb(styles.input_background_style().bg)),
            ] {
                let muted_ratio = crate::theme::contrast_ratio(muted, surface);
                let text_ratio = crate::theme::contrast_ratio(text, surface);
                // A theme whose own text misses the floor on the tint cannot
                // do better by receding, so it must keep the full text color.
                let floor = ui::THEME_MIN_CONTRAST_RATIO.min(text_ratio);
                assert!(muted_ratio >= floor, "{id} muted on {name}: {muted_ratio:.2}");
            }
        }
    }

    #[test]
    fn rules_are_visible_but_quieter_than_muted_text_in_every_theme() {
        for id in crate::theme::available_themes() {
            let styles = SessionStyles::new(inline_theme(id));
            let canvas = rgb(styles.default_style().bg);
            let rule = crate::theme::contrast_ratio(rgb(styles.border_style().fg), canvas);
            let muted = crate::theme::contrast_ratio(rgb(styles.muted_text_style().fg), canvas);
            assert!(rule >= 1.5, "{id}: rule at {rule:.2} disappears");
            assert!(rule < muted, "{id}: rule {rule:.2} competes with muted text {muted:.2}");
            assert_eq!(styles.border_style().add_modifier, Modifier::empty(), "{id}: recede by color, not DIM");
        }
    }

    #[test]
    fn rules_dim_only_when_the_theme_has_no_colors_to_blend() {
        let style = SessionStyles::new(InlineTheme::default()).border_style();
        assert!(style.add_modifier.contains(Modifier::DIM));
    }

    #[test]
    fn muted_text_falls_back_to_grey_without_theme_colors() {
        assert_eq!(SessionStyles::new(InlineTheme::default()).muted_text_style().fg, Some(Color::Gray));
    }
}
