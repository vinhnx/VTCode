//! Code theme settings: a picker and a preview for light and for dark app
//! themes.

use super::appearance::AppearanceSettingsProps;
use super::*;
use crate::desktop::themes::{CodePreview, code_preview};
use vtcode_ui::theme::CodeTheme;

/// Which side of a change a preview line belongs to.
#[derive(Clone, Copy, PartialEq)]
enum Line {
    Context,
    Removed,
    Added,
}

type SampleLine = (&'static str, Line, &'static [(&'static str, &'static str)]);

/// The sample: a line number, its kind, and text by token role.
const SAMPLE: [SampleLine; 4] = [
    (
        "1",
        Line::Context,
        &[
            ("keyword", "function"),
            ("", " "),
            ("function", "greet"),
            ("punctuation", "("),
            ("variable", "name"),
            ("punctuation", ") {"),
        ],
    ),
    (
        "2",
        Line::Removed,
        &[
            ("keyword", "  return"),
            ("string", " \"Hello, \""),
            ("operator", " + "),
            ("variable", "name"),
            ("punctuation", ";"),
        ],
    ),
    (
        "2",
        Line::Added,
        &[
            ("keyword", "  return"),
            ("string", " `Hello, "),
            ("punctuation", "${"),
            ("variable", "name"),
            ("punctuation", "}"),
            ("string", "!`"),
            ("punctuation", ";"),
        ],
    ),
    ("3", Line::Context, &[("punctuation", "}")]),
];

/// The select behind one picker.
pub(crate) struct CodeThemeSelect {
    pub(super) state: Entity<preferences::CodeThemeSelectState>,
    _subscription: Subscription,
}

impl DesktopView {
    pub(super) fn set_code_theme(
        &mut self,
        mode: ThemeMode,
        theme: Option<&'static CodeTheme>,
        cx: &mut Context<Self>,
    ) {
        self.preferences.set_code_theme(mode, theme);
        themes::set_code_themes(self.preferences.code_themes(), cx);
        self.save_preferences();
        cx.notify();
    }

    pub(super) fn reset_code_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.reset_code_themes();
        let defaults = self.preferences.code_themes();
        for (mode, select) in [
            (ThemeMode::Light, self.settings_selects.light_code_theme.state.clone()),
            (ThemeMode::Dark, self.settings_selects.dark_code_theme.state.clone()),
        ] {
            select.update(cx, |select, cx| select.set_selected_value(&defaults.for_mode(mode), window, cx));
        }
        themes::set_code_themes(defaults, cx);
    }

    pub(super) fn build_code_theme_select(
        preferences: &preferences::Preferences,
        mode: ThemeMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CodeThemeSelect {
        let selected = preferences.code_themes().for_mode(mode);
        let state = cx.new(|cx| preferences::CodeThemeOption::select_state(mode, selected, window, cx));
        let subscription = cx.subscribe_in(&state, window, move |view, _, event, _, cx| {
            if let SelectEvent::Confirm(Some(theme)) = event {
                view.set_code_theme(mode, *theme, cx);
            }
        });
        CodeThemeSelect { state, _subscription: subscription }
    }
}

/// Both pickers with their previews, side by side while they fit.
pub(super) fn render_code_themes(props: &AppearanceSettingsProps, cx: &App) -> impl IntoElement + use<> {
    let pickers = [
        (ThemeMode::Light, "light", "app.settings.appearance.code_theme_light", &props.light_code_theme),
        (ThemeMode::Dark, "dark", "app.settings.appearance.code_theme_dark", &props.dark_code_theme),
    ];
    div()
        .id("code-themes")
        .test_support()
        .w_full()
        .flex()
        .flex_wrap()
        .gap_3()
        .children(pickers.map(|(mode, key, label, select)| {
            let label = rust_i18n::t!(label).to_string();
            div()
                .id(format!("code-theme-{key}"))
                .test_support()
                .flex_1()
                .min_w(gpui_kit::rems(18.))
                .flex()
                .flex_col()
                .gap_2()
                .child(row_title(label.clone(), &cx.theme().colors))
                .child(
                    Select::new(select)
                        .id(format!("{key}-code-theme-select"))
                        .accessibility_label(label)
                        .search_placeholder(rust_i18n::t!("app.settings.appearance.code_theme_search").to_string())
                        .menu_max_h(px(320.))
                        .w_full(),
                )
                .child(render_preview(key, &code_preview(props.code_themes.for_mode(mode), mode, cx), cx))
        }))
}

/// The sample drawn with a theme's own colors, whatever the app theme is.
fn render_preview(key: &'static str, preview: &CodePreview, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let surface = preview.surface;
    div()
        .id(format!("code-theme-preview-{key}"))
        .test_support()
        .role(gpui_kit::Role::Image)
        .aria_label(rust_i18n::t!("app.settings.appearance.code_theme_preview").to_string())
        .w_full()
        // Clipping would otherwise let the column squeeze the sample.
        .flex_shrink_0()
        .overflow_hidden()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.colors.border)
        .bg(surface.background)
        .text_color(surface.foreground)
        .font_family(theme.mono_font_family.clone())
        .text_size(theme.mono_font_size)
        .line_height(gpui_kit::relative(1.6))
        .py_2()
        .children(SAMPLE.map(|(number, line, tokens)| {
            let (sign, sign_color, tint) = match line {
                Line::Context => (" ", surface.muted, None),
                Line::Removed => ("−", surface.removed, Some(preview.removed_line)),
                Line::Added => ("+", surface.added, Some(preview.added_line)),
            };
            div()
                .flex()
                .gap_2()
                .px_3()
                .whitespace_nowrap()
                .when_some(tint, |row, tint| row.bg(tint))
                .child(div().text_color(surface.muted).child(number))
                .child(div().text_color(sign_color).child(sign))
                .child(div().flex().children(tokens.iter().map(|(role, text)| {
                    let color = preview.highlight.style(role).and_then(|style| style.color);
                    div().when_some(color, |token, color| token.text_color(color)).child(*text)
                })))
        }))
}
