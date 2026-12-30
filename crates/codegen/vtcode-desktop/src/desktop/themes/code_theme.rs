//! Code themes: the user's syntax palette and the surface code sits on.
//!
//! The catalog is shared with the CLI. Under Auto, code keeps the Kit default
//! token colors on the app theme's own surface.

use super::{diff_text_foreground, muted_text};
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::theme::{ActiveTheme, Theme, ThemeColor, ThemeMode};
use gpui_kit::{App, Global, Hsla, rgb};
use serde::de::DeserializeOwned;
use std::sync::Arc;
use vtcode_ui::theme::{CodeTheme, rgb_u32};

/// Opacity of the tint Kit's diff puts on a changed line.
const LINE_TINT: f32 = 0.12;

/// The code themes for light and dark app themes. `None` is Auto.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct CodeThemes {
    pub light: Option<&'static CodeTheme>,
    pub dark: Option<&'static CodeTheme>,
}

impl CodeThemes {
    pub(in crate::desktop) fn for_mode(self, mode: ThemeMode) -> Option<&'static CodeTheme> {
        match mode {
            ThemeMode::Light => self.light,
            ThemeMode::Dark => self.dark,
        }
    }
}

/// The surface of a chosen code theme, and the text on it that is not syntax.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::desktop) struct CodeSurface {
    pub background: Hsla,
    pub foreground: Hsla,
    /// Line numbers and labels.
    pub muted: Hsla,
    /// The signs of changed lines.
    pub added: Hsla,
    pub removed: Hsla,
}

#[derive(Default)]
struct ActiveCodeTheme {
    themes: CodeThemes,
    surface: Option<CodeSurface>,
    /// Kept while its colors stay equal: Kit caches highlighted code by the
    /// identity of this `Arc`.
    highlight: Option<Arc<HighlightTheme>>,
}

impl Global for ActiveCodeTheme {}

/// Use `themes` for code from now on.
pub(in crate::desktop) fn set_code_themes(themes: CodeThemes, cx: &mut App) {
    cx.default_global::<ActiveCodeTheme>().themes = themes;
    apply_code_theme(cx);
}

/// Put the chosen code theme back after a palette change, which resets it.
pub(super) fn apply_code_theme(cx: &mut App) {
    let mode = cx.theme().mode;
    let colors = cx.theme().colors;
    let active = cx.default_global::<ActiveCodeTheme>();
    let theme = active.themes.for_mode(mode);
    active.surface = theme.map(|theme| code_surface(theme, &colors));
    let highlight = highlight_theme(theme, mode, &colors);
    let highlight = active
        .highlight
        .take()
        .filter(|current| **current == highlight)
        .unwrap_or_else(|| Arc::new(highlight));
    active.highlight = Some(highlight.clone());
    if !Arc::ptr_eq(&cx.theme().highlight_theme, &highlight) {
        Theme::update(cx, |theme| theme.highlight_theme = highlight);
    }
}

/// The chosen code theme's surface, or `None` for Auto.
pub(in crate::desktop) fn active_code_surface(cx: &App) -> Option<CodeSurface> {
    cx.try_global::<ActiveCodeTheme>()?.surface
}

fn default_highlight(mode: ThemeMode) -> Arc<HighlightTheme> {
    match mode {
        ThemeMode::Light => HighlightTheme::default_light(),
        ThemeMode::Dark => HighlightTheme::default_dark(),
    }
}

/// `text` on the theme's background, shaded until it is readable on plain,
/// added, and removed lines. The line tints are the app theme's.
fn readable(theme: &CodeTheme, text: Hsla, colors: &ThemeColor) -> Hsla {
    diff_text_foreground(rgb(rgb_u32(theme.colors.background)).into(), text, colors.success, colors.danger)
}

fn code_surface(theme: &CodeTheme, colors: &ThemeColor) -> CodeSurface {
    let text = |color| readable(theme, rgb(rgb_u32(color)).into(), colors);
    CodeSurface {
        background: rgb(rgb_u32(theme.colors.background)).into(),
        foreground: text(theme.colors.foreground),
        muted: text(theme.colors.comment),
        added: readable(theme, colors.success, colors),
        removed: readable(theme, colors.danger, colors),
    }
}

/// What the settings preview of a code theme paints with.
pub(in crate::desktop) struct CodePreview {
    pub surface: CodeSurface,
    pub added_line: Hsla,
    pub removed_line: Hsla,
    pub highlight: Arc<HighlightTheme>,
}

/// `theme` as it looks in `mode`, which need not be the active one. The other
/// mode borrows Kit's default app colors.
pub(in crate::desktop) fn code_preview(theme: Option<&CodeTheme>, mode: ThemeMode, cx: &App) -> CodePreview {
    let colors = match mode {
        active if active == cx.theme().mode => cx.theme().colors,
        ThemeMode::Light => *ThemeColor::light(),
        ThemeMode::Dark => *ThemeColor::dark(),
    };
    let surface = theme.map_or_else(|| auto_surface(&colors), |theme| code_surface(theme, &colors));
    CodePreview {
        surface,
        added_line: colors.success.opacity(LINE_TINT),
        removed_line: colors.danger.opacity(LINE_TINT),
        highlight: Arc::new(highlight_theme(theme, mode, &colors)),
    }
}

/// The app theme's own code surface.
fn auto_surface(colors: &ThemeColor) -> CodeSurface {
    let background = colors.secondary;
    let sign = |color| diff_text_foreground(background, color, colors.success, colors.danger);
    CodeSurface {
        background,
        foreground: colors.foreground,
        muted: muted_text(colors),
        added: sign(colors.success),
        removed: sign(colors.danger),
    }
}

/// `theme` as Kit's highlight theme. Auto is Kit's default for the mode, with
/// colors for the lines of a patch, which Kit has none for.
fn highlight_theme(theme: Option<&CodeTheme>, mode: ThemeMode, colors: &ThemeColor) -> HighlightTheme {
    let mut highlight = (*default_highlight(mode)).clone();
    let surface = theme.map_or_else(|| auto_surface(colors), |theme| code_surface(theme, colors));
    if let Some(theme) = theme {
        apply_tokens(&mut highlight, theme, colors);
    }
    highlight.style.syntax.diff_plus = token(surface.added);
    highlight.style.syntax.diff_minus = token(surface.removed);
    highlight
}

fn apply_tokens(highlight: &mut HighlightTheme, theme: &CodeTheme, colors: &ThemeColor) {
    theme.label.clone_into(&mut highlight.name);
    let source = &theme.colors;
    let role = |color| readable(theme, rgb(rgb_u32(color)).into(), colors);
    // Roles without an entry fall back to a listed parent or to plain text.
    let syntax = &mut highlight.style.syntax;
    *syntax = Default::default();
    syntax.comment = token(role(source.comment));
    syntax.comment_doc = syntax.comment;
    syntax.keyword = token(role(source.keyword));
    syntax.preproc = syntax.keyword;
    syntax.string = token(role(source.string));
    syntax.string_escape = token(role(source.constant));
    syntax.text_literal = syntax.string;
    syntax.link_uri = syntax.string;
    syntax.number = token(role(source.number));
    syntax.constant = token(role(source.constant));
    syntax.boolean = syntax.constant;
    syntax.function = token(role(source.function));
    syntax.title = syntax.function;
    syntax.type_ = token(role(source.type_name));
    syntax.constructor = syntax.type_;
    syntax.enum_ = syntax.type_;
    syntax.variable = token(role(source.variable));
    syntax.property = token(role(source.property));
    syntax.operator = token(role(source.operator));
    syntax.punctuation = token(role(source.punctuation));
    syntax.tag = token(role(source.tag));
    syntax.attribute = token(role(source.attribute));
}

/// Kit's token style has private fields and no constructor, only serde.
fn token<S: DeserializeOwned>(color: Hsla) -> Option<S> {
    serde_json::from_value(serde_json::json!({ "color": color })).ok()
}

#[cfg(test)]
mod tests {
    use super::super::{all_themes, apply_with_contrast, composite_status_surface, contrast_ratio};
    use super::*;
    use vtcode_ui::theme::{code_theme, code_themes};

    const ROLES: [&str; 15] = [
        "comment",
        "keyword",
        "string",
        "string.escape",
        "number",
        "constant",
        "function",
        "type",
        "variable",
        "property",
        "operator",
        "punctuation",
        "tag",
        "diff.plus",
        "diff.minus",
    ];

    fn choice(light: &str, dark: &str) -> CodeThemes {
        CodeThemes { light: code_theme(light), dark: code_theme(dark) }
    }

    fn token_color(highlight: &HighlightTheme, name: &str) -> Hsla {
        highlight
            .style(name)
            .and_then(|style| style.color)
            .unwrap_or_else(|| panic!("no {name} color"))
    }

    #[gpui_kit::test]
    fn the_choice_for_the_mode_survives_theme_and_contrast_changes(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            let _mode = apply_with_contrast("ciapre-dark", 0, None, cx);
            set_code_themes(choice("github-light", "nord"), cx);
            let applied = |id: &str, contrast: u8, cx: &mut App| {
                let _mode = apply_with_contrast(id, contrast, None, cx);
                (cx.theme().highlight_theme.name.clone(), cx.theme().highlight_theme.clone())
            };

            let (name, first) = applied("ciapre-dark", 0, cx);
            assert_eq!(name, "Nord");
            assert!(Arc::ptr_eq(&first, &applied("ciapre-dark", 0, cx).1), "equal colors keep Kit's cached code");
            assert_eq!(applied("dracula", 40, cx).0, "Nord");
            assert_eq!(applied("vitesse-light", 0, cx).0, "GitHub Light");
            assert_eq!(active_code_surface(cx).map(|surface| surface.background), Some(rgb(0xFFFFFF).into()));

            set_code_themes(CodeThemes::default(), cx);
            assert_eq!(active_code_surface(cx), None);
            assert_eq!(cx.theme().highlight_theme.name, HighlightTheme::default_light().name);
        });
    }

    #[gpui_kit::test]
    fn code_is_readable_on_plain_added_and_removed_lines(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for palette in all_themes() {
                let _mode = apply_with_contrast(palette.id, 0, None, cx);
                let colors = cx.theme().colors;
                let auto = highlight_theme(None, palette.mode, &colors);
                for name in ["diff.plus", "diff.minus"] {
                    let ratio = contrast_ratio(token_color(&auto, name), colors.secondary);
                    assert!(ratio >= 4.5, "{}: {name} {ratio:.2}", palette.id);
                }
                for theme in code_themes() {
                    if theme.light != (palette.mode == ThemeMode::Light) {
                        continue;
                    }
                    let surface = code_surface(theme, &colors);
                    let highlight = highlight_theme(Some(theme), palette.mode, &colors);
                    let rows = [
                        surface.background,
                        composite_status_surface(surface.background, colors.success, LINE_TINT),
                        composite_status_surface(surface.background, colors.danger, LINE_TINT),
                    ];
                    let texts = ROLES
                        .map(|name| (name, token_color(&highlight, name)))
                        .into_iter()
                        .chain([("text", surface.foreground), ("line numbers", surface.muted)]);
                    for (name, text) in texts {
                        for row in rows {
                            let ratio = contrast_ratio(text, row);
                            assert!(ratio >= 4.5, "{} in {}: {name} {ratio:.2}", theme.id, palette.id);
                        }
                    }
                    for (sign, row) in [(surface.added, rows[1]), (surface.removed, rows[2])] {
                        let ratio = contrast_ratio(sign, row);
                        assert!(ratio >= 4.5, "{} in {}: change sign {ratio:.2}", theme.id, palette.id);
                    }
                }
            }
        });
    }
}
