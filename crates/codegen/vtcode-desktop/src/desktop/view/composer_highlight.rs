//! Token decoration for the desktop chat composer.
//!
//! The terminal composer uses the same tokenizer,
//! [`vtcode_commons::prompt_tokens`]; this module adapts it to the GPUI input
//! text decorations. Themes supply the colors, so no palette is hard-coded
//! here.

use std::ops::Range;

use gpui_kit::component::input::TextDecoration;
use gpui_kit::component::theme::ThemeColor;
use gpui_kit::{FontWeight, HighlightStyle, Hsla};
use vtcode_commons::prompt_tokens::{InputTokenKind, tokenize_input};

/// A decorated span, in UTF-8 byte offsets into the composer text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PromptToken {
    pub(super) kind: InputTokenKind,
    pub(super) range: Range<usize>,
}

/// Decorated spans of the composer text, as the UTF-8 byte ranges GPUI
/// highlight styles use.
pub(super) fn tokenize_prompt(text: &str) -> Vec<PromptToken> {
    let mut offsets = text.char_indices().map(|(offset, _)| offset).chain(std::iter::once(text.len()));
    let mut start = offsets.next().unwrap_or(0);
    tokenize_input(text)
        .into_iter()
        .filter_map(|token| {
            // Tokens are contiguous, so each one starts where the last ended.
            let length = token.end.saturating_sub(token.start);
            let end = offsets.nth(length.checked_sub(1)?).unwrap_or(text.len());
            let range = std::mem::replace(&mut start, end)..end;
            (token.kind != InputTokenKind::Normal).then_some(PromptToken { kind: token.kind, range })
        })
        .collect()
}

/// Theme-derived styles for each token kind. A theme change re-applies the
/// decoration set with a fresh value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ComposerHighlightStyles {
    slash: HighlightStyle,
    agent: HighlightStyle,
    file: HighlightStyle,
    code: HighlightStyle,
}

impl ComposerHighlightStyles {
    pub(super) fn from_colors(colors: &ThemeColor) -> Self {
        // Prompt tokens are plain text on the composer canvas, not labels on a
        // filled control. The `*_foreground` slots are contrast colors *for*
        // a fill (often plain black or white) and can be near-invisible here —
        // e.g. `success_foreground` is black on a bright green fill, which
        // disappears on a dark canvas. Re-seat each tone against the canvas
        // so it keeps its hue and holds text AA on every theme.
        let on_canvas =
            |tone| crate::desktop::themes::readable_indicator_color(colors.background, colors.foreground, tone);
        Self {
            slash: token_style(on_canvas(colors.accent), true, false),
            agent: token_style(on_canvas(colors.info), false, false),
            file: token_style(on_canvas(colors.success), false, true),
            code: token_style(on_canvas(colors.warning), false, false),
        }
    }

    fn for_kind(&self, kind: InputTokenKind) -> HighlightStyle {
        match kind {
            InputTokenKind::Normal => HighlightStyle::default(),
            InputTokenKind::SlashCommand => self.slash,
            InputTokenKind::AgentReference => self.agent,
            InputTokenKind::FileReference => self.file,
            InputTokenKind::InlineCode => self.code,
        }
    }
}

/// GPUI's `HighlightStyle` background is a flat rectangle with no corner-radius
/// support (and range decorations don't expose one either). To avoid drawing
/// square pills we decorate with readable foreground colors plus weight and an
/// underline instead of a background.
fn token_style(foreground: Hsla, bold: bool, underline: bool) -> HighlightStyle {
    HighlightStyle {
        color: Some(foreground),
        font_weight: bold.then_some(FontWeight::BOLD),
        underline: underline.then_some(gpui_kit::UnderlineStyle {
            thickness: gpui_kit::px(1.),
            color: Some(foreground),
            wavy: false,
        }),
        ..Default::default()
    }
}

/// Decoration spans for `text` in the given palette. Ranges are UTF-8 byte
/// offsets into the draft, as GPUI text decorations require.
pub(super) fn prompt_decorations(text: &str, styles: &ComposerHighlightStyles) -> Vec<TextDecoration> {
    tokenize_prompt(text)
        .into_iter()
        .map(|token| TextDecoration::new(token.range, styles.for_kind(token.kind)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_slash_agent_file_and_code() {
        let tokens = tokenize_prompt("/model @agent-explorer @README.md `code`");
        let kinds: Vec<_> = tokens.iter().map(|token| token.kind).collect();
        assert_eq!(
            kinds,
            vec![
                InputTokenKind::SlashCommand,
                InputTokenKind::AgentReference,
                InputTokenKind::FileReference,
                InputTokenKind::InlineCode,
            ]
        );
        let text = "/model @agent-explorer @README.md `code`";
        assert_eq!(text.get(tokens[0].range.clone()), Some("/model"));
        assert_eq!(text.get(tokens[3].range.clone()), Some("`code`"));
    }

    #[test]
    fn byte_ranges_survive_multibyte_text() {
        let text = "héllo @file.rs";
        let tokens = tokenize_prompt(text);
        assert_eq!(tokens.len(), 1);
        assert_eq!(text.get(tokens[0].range.clone()), Some("@file.rs"));
    }

    #[test]
    fn agent_reference_wins_over_file_reference() {
        let tokens = tokenize_prompt("@agent-explorer");
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].kind, InputTokenKind::AgentReference);
    }

    #[test]
    fn decorations_cover_prompt_tokens_with_canvas_readable_colors() {
        let styles = ComposerHighlightStyles::from_colors(&ThemeColor::default());
        let text = "/model hello @README.md";
        let decorations = prompt_decorations(text, &styles);
        assert_eq!(decorations.len(), 2);
        assert_eq!(decorations[0].range, 0.."/model".len());
        assert_eq!(decorations[1].range, text.find("@README.md").unwrap()..text.len());
        assert_eq!(decorations[0].style, styles.for_kind(InputTokenKind::SlashCommand));
        assert_eq!(decorations[1].style, styles.for_kind(InputTokenKind::FileReference));
        // The slash-command decoration carries a canvas-readable accent, not
        // the on-fill `accent_foreground` slot.
        let default = ThemeColor::default();
        assert_eq!(
            decorations[0].style.color,
            Some(crate::desktop::themes::readable_indicator_color(
                default.background,
                default.foreground,
                default.accent,
            ))
        );
    }

    #[test]
    fn theme_change_updates_decoration_styles() {
        let text = "/model";
        let dark = ComposerHighlightStyles::from_colors(&ThemeColor::default());
        let light = ComposerHighlightStyles::from_colors(&ThemeColor::light());
        let before = prompt_decorations(text, &dark);
        let after = prompt_decorations(text, &light);
        assert_eq!(before.len(), 1);
        assert_eq!(after.len(), 1);
        assert_eq!(before[0].range, after[0].range);
        assert_ne!(before[0].style, after[0].style);
    }

    /// Prompt tokens render as plain text on the composer canvas, so their
    /// colors must hold text AA there — not merely on a filled control where
    /// the `*_foreground` slots are tuned. A green `@file` token using
    /// `success_foreground` (black on a bright green fill) vanished on dark
    /// themes, so this pins every token kind across the whole theme registry.
    #[gpui_kit::test]
    fn prompt_tokens_stay_readable_on_the_canvas_in_every_theme(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::component::theme::Theme;

        cx.update(|cx| {
            gpui_kit::init(cx);
            for palette in crate::desktop::themes::all_themes() {
                let _mode = crate::desktop::themes::apply_by_id(palette.id, None, cx);
                let colors = cx.global::<Theme>().colors;
                let styles = ComposerHighlightStyles::from_colors(&colors);
                for (name, style) in [
                    ("slash", styles.slash),
                    ("agent", styles.agent),
                    ("file", styles.file),
                    ("code", styles.code),
                ] {
                    let color = style.color.expect("prompt token must carry a color");
                    let ratio = crate::desktop::themes::contrast_ratio(color, colors.background);
                    assert!(ratio >= 4.5, "{}: unreadable {name} token on composer canvas ({ratio:.2})", palette.id);
                }
            }
        });
    }
}
