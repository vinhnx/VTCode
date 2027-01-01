//! Which code theme colors syntax in the terminal, and its TextMate form.
//!
//! The CLI takes only the syntax colors of a code theme. Code sits on the UI
//! theme's surface, so a light and a dark choice are kept and the one that
//! suits the active UI theme applies.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::{Arc, LazyLock};

use anstyle::RgbColor;
use arc_swap::ArcSwap;
use syntect::highlighting::{Color, ScopeSelectors, StyleModifier, Theme, ThemeItem, ThemeSettings};
use vtcode_config::loader::SyntaxHighlightingConfig;

use super::syntax_highlight::bundled_theme;
use crate::theme::{AUTO_CODE_THEME, CodeTheme, CodeThemeColors, code_theme, code_themes, default_code_theme};

/// The code theme chosen for light and for dark UI themes. `None` is Auto.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodeThemeSelection {
    light: Option<&'static str>,
    dark: Option<&'static str>,
}

impl CodeThemeSelection {
    /// Read the choices from `[syntax_highlighting]`. A value that cannot be
    /// used is reported and leaves its slot on the default theme.
    pub fn from_config(config: &SyntaxHighlightingConfig) -> Self {
        let defaults = SyntaxHighlightingConfig::default();
        let mut selection = Self {
            light: configured_theme("light_theme", &config.light_theme, true),
            dark: configured_theme("dark_theme", &config.dark_theme, false),
        };
        // `theme` predates the two slots, and generated configs contain its
        // default, so only another value is a choice.
        let single = config.theme.trim();
        if single != defaults.theme && !single.eq_ignore_ascii_case(AUTO_CODE_THEME) {
            match bundled_theme(single) {
                Some((name, light)) => {
                    let (slot, default) = if light {
                        (&config.light_theme, &defaults.light_theme)
                    } else {
                        (&config.dark_theme, &defaults.dark_theme)
                    };
                    if slot.trim().eq_ignore_ascii_case(default) {
                        selection = selection.with_theme(light, Some(name));
                    }
                }
                None => tracing::warn!(theme = single, "Unknown syntax_highlighting.theme, ignoring it"),
            }
        }
        selection
    }

    /// The theme chosen for light or dark UI themes.
    pub fn theme(self, light: bool) -> Option<&'static str> {
        if light { self.light } else { self.dark }
    }

    /// This selection with one of its two themes replaced.
    #[must_use]
    pub fn with_theme(mut self, light: bool, theme: Option<&'static str>) -> Self {
        if light {
            self.light = theme;
        } else {
            self.dark = theme;
        }
        self
    }
}

/// Turn off the older `theme` setting if it would replace the choice that was
/// just made for one lightness. Returns whether it did.
pub fn retire_older_theme(config: &mut SyntaxHighlightingConfig, light: bool) -> bool {
    let effective = CodeThemeSelection::from_config(config).theme(light);
    let older = std::mem::replace(&mut config.theme, AUTO_CODE_THEME.to_owned());
    if CodeThemeSelection::from_config(config).theme(light) == effective {
        config.theme = older;
        return false;
    }
    true
}

fn configured_theme(key: &str, value: &str, light: bool) -> Option<&'static str> {
    let value = value.trim();
    if value.eq_ignore_ascii_case(AUTO_CODE_THEME) {
        return None;
    }
    let default = || default_code_theme(light).map(|theme| theme.id);
    match bundled_theme(value) {
        Some((name, is_light)) if is_light == light => Some(name),
        Some(_) => {
            tracing::warn!(key, theme = value, "Code theme is for the other lightness, using the default");
            default()
        }
        None => {
            tracing::warn!(key, theme = value, "Unknown code theme, using the default");
            default()
        }
    }
}

static SELECTION: LazyLock<ArcSwap<CodeThemeSelection>> = LazyLock::new(ArcSwap::default);

/// Apply the configured code themes.
pub fn set_code_theme_selection(selection: CodeThemeSelection) {
    SELECTION.store(Arc::new(selection));
}

/// The code themes set by [`set_code_theme_selection`].
pub fn code_theme_selection() -> CodeThemeSelection {
    **SELECTION.load()
}

type RoleColor = fn(&CodeThemeColors) -> RgbColor;

/// TextMate scopes for each syntax role. The deepest matching scope wins, so
/// the marks around a string or comment are named with it instead of falling
/// to plain punctuation.
const ROLE_SCOPES: &[(&str, RoleColor)] = &[
    ("comment, punctuation.definition.comment", |c| c.comment),
    ("keyword, storage", |c| c.keyword),
    ("string, punctuation.definition.string", |c| c.string),
    ("constant.numeric", |c| c.number),
    ("constant, support.constant", |c| c.constant),
    ("entity.name.function, support.function, support.macro, variable.function, markup.heading", |c| {
        c.function
    }),
    ("entity.name, entity.other.inherited-class, support.type, support.class", |c| c.type_name),
    ("variable, punctuation.definition.variable", |c| c.variable),
    (
        "variable.other.member, variable.other.property, support.type.property-name, entity.name.tag.yaml, \
         meta.structure.dictionary.key.json string, \
         meta.structure.dictionary.key.json punctuation.definition.string",
        |c| c.property,
    ),
    ("keyword.operator", |c| c.operator),
    ("punctuation", |c| c.punctuation),
    ("entity.name.tag", |c| c.tag),
    ("entity.other.attribute-name", |c| c.attribute),
];

/// The catalog's themes, by id.
pub(super) fn textmate_themes() -> BTreeMap<String, Theme> {
    code_themes()
        .iter()
        .map(|theme| (theme.id.to_owned(), textmate_theme(theme)))
        .collect()
}

fn textmate_theme(theme: &CodeTheme) -> Theme {
    let color = |RgbColor(r, g, b): RgbColor| Color { r, g, b, a: u8::MAX };
    Theme {
        name: Some(theme.label.to_owned()),
        settings: ThemeSettings {
            background: Some(color(theme.colors.background)),
            foreground: Some(color(theme.colors.foreground)),
            ..ThemeSettings::default()
        },
        scopes: ROLE_SCOPES
            .iter()
            .filter_map(|(scopes, role)| {
                Some(ThemeItem {
                    scope: ScopeSelectors::from_str(scopes).ok()?,
                    style: StyleModifier {
                        foreground: Some(color(role(&theme.colors))),
                        ..StyleModifier::default()
                    },
                })
            })
            .collect(),
        ..Theme::default()
    }
}

/// The catalog id of a code theme name, or the name itself.
pub(super) fn canonical_name(name: &str) -> &str {
    code_theme(name).map_or(name, |theme| theme.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{active_theme_id, set_active_theme};
    use crate::tui::ui::syntax_highlight::get_active_syntax_theme;

    fn config(theme: &str, light: &str, dark: &str) -> SyntaxHighlightingConfig {
        SyntaxHighlightingConfig {
            theme: theme.to_owned(),
            light_theme: light.to_owned(),
            dark_theme: dark.to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn config_fills_each_slot_with_a_theme_of_its_lightness() {
        let old_default = SyntaxHighlightingConfig::default().theme;
        let slots = |theme: &str, light: &str, dark: &str| {
            let selection = CodeThemeSelection::from_config(&config(theme, light, dark));
            (selection.theme(true), selection.theme(false))
        };

        let (light, dark) = (Some("vitesse-light"), Some("ciapre-dark"));
        let unset = |theme: &str| slots(theme, "vitesse-light", "ciapre-dark");

        let selection = CodeThemeSelection::from_config(&SyntaxHighlightingConfig::default());
        assert_eq!((selection.theme(true), selection.theme(false)), (light, dark));
        assert_eq!(slots(&old_default, "auto", "AUTO"), (None, None));
        assert_eq!(slots(&old_default, " One-Light ", "DRACULA"), (Some("one-light"), Some("dracula")));
        assert_eq!(slots(&old_default, "dracula", "one-light"), (light, dark), "wrong lightness");
        assert_eq!(slots(&old_default, "no-such-theme", "nord"), (light, Some("nord")));
        assert_eq!(unset("Solarized (light)"), (Some("Solarized (light)"), dark));
        assert_eq!(unset("monokai"), (light, Some("monokai")));
        assert_eq!(slots("monokai", "auto", "nord"), (None, Some("nord")), "the slot wins over `theme`");
        assert_eq!(slots("monokai", "auto", "auto"), (None, None), "and so does Auto");
        assert_eq!(unset("no-such-theme"), (light, dark));
    }

    #[test]
    fn the_older_setting_is_retired_only_when_it_replaces_the_choice() {
        for (theme, dark, light_choice, retired) in [
            ("monokai", "ciapre-dark", false, true),
            ("monokai", "nord", false, false),
            ("monokai", "auto", false, false),
            ("monokai", "ciapre-dark", true, false),
        ] {
            let mut config = config(theme, "vitesse-light", dark);
            assert_eq!(retire_older_theme(&mut config, light_choice), retired, "{theme} {dark}");
            assert_eq!(config.theme, if retired { "auto" } else { theme });
        }
    }

    #[test]
    #[serial_test::serial(theme_runtime)]
    fn the_choice_for_the_active_lightness_applies() {
        let previous = active_theme_id();
        set_code_theme_selection(CodeThemeSelection::default().with_theme(false, Some("nord")));
        let active = |ui_theme: &str| {
            set_active_theme(ui_theme).expect("built-in theme");
            get_active_syntax_theme()
        };
        let (dark, light) = (active("dracula"), active("catppuccin-latte"));
        set_code_theme_selection(CodeThemeSelection::default());
        let auto = active("dracula");
        set_active_theme(&previous).expect("restore");

        assert_eq!((dark, light, auto), ("nord", "catppuccin-latte", "dracula"));
    }

    #[test]
    fn every_role_reaches_the_terminal_colors() {
        for theme in code_themes() {
            assert_eq!(textmate_theme(theme).scopes.len(), ROLE_SCOPES.len(), "a scope list does not parse");
        }
        let colors = code_theme("vscode-dark").expect("in the catalog").colors;
        let color_of = |language: &str, code: &str, token: &str| {
            let segments =
                crate::tui::ui::syntax_highlight::highlight_code_to_line_segments(code, Some(language), "vscode-dark")
                    .concat();
            let (style, _) = segments
                .iter()
                .find(|(_, text)| text.trim() == token)
                .unwrap_or_else(|| panic!("no {token} in {segments:?}"));
            RgbColor(style.foreground.r, style.foreground.g, style.foreground.b)
        };
        let rust = "struct Point; fn main(arg: Point) { return call(\"hi\", 42, true) + 1; } // note";
        for (token, expected) in [
            ("struct", colors.keyword),
            ("Point", colors.type_name),
            ("main", colors.function),
            ("arg", colors.variable),
            ("hi", colors.string),
            ("42", colors.number),
            ("true", colors.constant),
            ("+", colors.operator),
            ("//", colors.comment),
            ("note", colors.comment),
        ] {
            assert_eq!(color_of("rust", rust, token), expected, "{token}");
        }
        assert_eq!(color_of("json", "{\"key\": \"value\"}", "key"), colors.property);
        assert_eq!(color_of("json", "{\"key\": \"value\"}", "value"), colors.string);
        assert_eq!(color_of("yaml", "key: value", "key"), colors.property);
        assert_eq!(color_of("html", "<a href=\"x\">y</a>", "a"), colors.tag);
        assert_eq!(color_of("html", "<a href=\"x\">y</a>", "href"), colors.attribute);
        assert_eq!(color_of("python", "print(name)", "print"), colors.function);
    }
}
