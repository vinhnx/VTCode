//! Token decoration for the desktop chat composer.
//!
//! The terminal composer uses the same tokenizer,
//! [`vtcode_commons::prompt_tokens`]; this module adapts it to the GPUI input
//! highlighter. Themes supply the colors, so no palette is hard-coded here.

use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui_kit::component::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, InputHighlighterFactory, Rope,
};
use gpui_kit::component::theme::ThemeColor;
use gpui_kit::gpui::{Context, FontWeight, HighlightStyle, Hsla, SharedString, Window};
use vtcode_commons::prompt_tokens::{InputTokenKind, tokenize_input};

/// Language name that selects this highlighter on the composer `EditorState`.
pub(super) const PROMPT_LANGUAGE: &str = "vtcode-prompt";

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

/// Theme-derived styles for each token kind. Kept behind `Rc<RefCell<_>>` so a
/// theme change can update the colors without rebuilding the highlighter.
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
        underline: underline.then_some(gpui_kit::gpui::UnderlineStyle {
            thickness: gpui_kit::gpui::px(1.),
            color: Some(foreground),
            wavy: false,
        }),
        ..Default::default()
    }
}

pub(super) type SharedComposerHighlightStyles = Rc<RefCell<ComposerHighlightStyles>>;

/// Build the factory installed on the composer's `EditorState`. Only our
/// language name produces a highlighter, so the Kit tree-sitter adapter still
/// handles any other language an editor might ask for.
pub(super) fn prompt_highlighter_factory(styles: SharedComposerHighlightStyles) -> InputHighlighterFactory {
    Rc::new(move |language| {
        (language == PROMPT_LANGUAGE)
            .then(|| Box::new(PromptHighlighter::new(styles.clone())) as Box<dyn InputHighlighter>)
    })
}

struct PromptHighlighter {
    styles: SharedComposerHighlightStyles,
    tokens: Vec<PromptToken>,
}

impl PromptHighlighter {
    fn new(styles: SharedComposerHighlightStyles) -> Self {
        Self { styles, tokens: Vec::new() }
    }
}

impl InputHighlighter for PromptHighlighter {
    fn language(&self) -> SharedString {
        PROMPT_LANGUAGE.into()
    }

    fn update(
        &mut self,
        _edit: Option<InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        self.tokens = tokenize_prompt(&text.to_string());
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let styles = self.styles.borrow();
        let mut runs = Vec::new();
        let mut cursor = range.start;
        for token in &self.tokens {
            if token.range.end <= range.start {
                continue;
            }
            if token.range.start >= range.end {
                break;
            }
            let start = token.range.start.max(range.start);
            let end = token.range.end.min(range.end);
            if start > cursor {
                runs.push((cursor..start, HighlightStyle::default()));
            }
            runs.push((start..end, styles.for_kind(token.kind)));
            cursor = end;
        }
        if cursor < range.end {
            runs.push((cursor..range.end, HighlightStyle::default()));
        }
        runs
    }

    fn fold_ranges(&self, _text: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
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

    struct NoResolver;

    impl HighlightStyleResolver for NoResolver {
        fn style(&self, _name: &str) -> Option<HighlightStyle> {
            None
        }
    }

    #[test]
    fn runs_cover_the_requested_range() {
        let styles = Rc::new(RefCell::new(ComposerHighlightStyles::from_colors(&ThemeColor::default())));
        let mut highlighter = PromptHighlighter::new(styles);
        let text = "/model hello @README.md";
        highlighter.tokens = tokenize_prompt(text);
        let runs = highlighter.styles(&(0..text.len()), &NoResolver);
        assert_eq!(runs.first().map(|run| run.0.start), Some(0));
        assert_eq!(runs.last().map(|run| run.0.end), Some(text.len()));
        for pair in runs.windows(2) {
            assert_eq!(pair[0].0.end, pair[1].0.start);
        }
        // The slash-command run carries a canvas-readable accent, not the
        // default style or the on-fill `accent_foreground` slot.
        let default = ThemeColor::default();
        assert_eq!(
            runs[0].1.color,
            Some(crate::desktop::themes::readable_indicator_color(
                default.background,
                default.foreground,
                default.accent,
            ))
        );
        assert!(runs.iter().any(|run| run.1 == HighlightStyle::default()));
    }

    #[test]
    fn theme_change_updates_styles_without_rebuilding() {
        let styles = Rc::new(RefCell::new(ComposerHighlightStyles::from_colors(&ThemeColor::default())));
        let mut highlighter = PromptHighlighter::new(styles.clone());
        highlighter.tokens = tokenize_prompt("/model");
        let before = highlighter.styles(&(0..6), &NoResolver)[0].1;
        *styles.borrow_mut() = ComposerHighlightStyles::from_colors(&ThemeColor::light());
        let after = highlighter.styles(&(0..6), &NoResolver)[0].1;
        assert_ne!(before, after);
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
