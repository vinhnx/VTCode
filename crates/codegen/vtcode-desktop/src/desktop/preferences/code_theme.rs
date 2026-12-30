//! Code theme preferences: one choice for light app themes, one for dark.

use gpui_kit::SharedString;
use gpui_kit::component::IndexPath;
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{SearchableVec, SelectState};
use gpui_kit::component::theme::ThemeMode;
use gpui_kit::{App, Context, Window};
use vtcode_ui::theme::{AUTO_CODE_THEME, CodeTheme, code_theme, code_themes, default_code_theme};

use super::super::themes::CodeThemes;
use super::Preferences;

/// A row of the code theme picker. `None` is Auto.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CodeThemeOption(Option<&'static CodeTheme>);

pub(crate) type CodeThemeSelectState = SelectState<SearchableVec<CodeThemeOption>>;

impl CodeThemeOption {
    fn for_mode(mode: ThemeMode) -> Vec<Self> {
        let light = mode == ThemeMode::Light;
        std::iter::once(Self(None))
            .chain(
                code_themes()
                    .iter()
                    .filter(|theme| theme.light == light)
                    .map(|theme| Self(Some(theme))),
            )
            .collect()
    }

    pub(crate) fn select_state(
        mode: ThemeMode,
        selected: Option<&'static CodeTheme>,
        window: &mut Window,
        cx: &mut Context<CodeThemeSelectState>,
    ) -> CodeThemeSelectState {
        let options = Self::for_mode(mode);
        let index = options.iter().position(|option| option.0 == selected).map(IndexPath::new);
        SelectState::new(SearchableVec::new(options), index, window, cx).searchable(true)
    }
}

impl SearchableListItem for CodeThemeOption {
    type Value = Option<&'static CodeTheme>;

    fn title(&self) -> SharedString {
        match self.0 {
            Some(theme) => theme.label.into(),
            None => rust_i18n::t!("app.settings.appearance.code_theme_auto").to_string().into(),
        }
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl gpui_kit::IntoElement {
        let id = self.0.map_or(AUTO_CODE_THEME, |theme| theme.id);
        super::super::accessible_select_option("code-theme-option", id, self.title())
    }

    fn value(&self) -> &Self::Value {
        &self.0
    }
}

impl Preferences {
    /// The saved code themes. A missing or unknown id, or one of the other
    /// lightness, is the default theme.
    pub(crate) fn code_themes(&self) -> CodeThemes {
        let saved = |id: &Option<String>, light: bool| match id.as_deref() {
            Some(AUTO_CODE_THEME) => None,
            id => id
                .and_then(code_theme)
                .filter(|theme| theme.light == light)
                .or_else(|| default_code_theme(light)),
        };
        CodeThemes {
            light: saved(&self.light_code_theme, true),
            dark: saved(&self.dark_code_theme, false),
        }
    }

    pub(crate) fn reset_code_themes(&mut self) {
        self.light_code_theme = None;
        self.dark_code_theme = None;
    }

    pub(crate) fn set_code_theme(&mut self, mode: ThemeMode, theme: Option<&'static CodeTheme>) {
        let id = Some(theme.map_or(AUTO_CODE_THEME, |theme| theme.id).to_owned());
        match mode {
            ThemeMode::Light => self.light_code_theme = id,
            ThemeMode::Dark => self.dark_code_theme = id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_themes_round_trip_and_unusable_ids_are_the_defaults() {
        let mut preferences = Preferences::default();
        let defaults = CodeThemes {
            light: code_theme("vitesse-light"),
            dark: code_theme("ciapre-dark"),
        };
        assert_eq!(preferences.code_themes(), defaults);
        preferences.set_code_theme(ThemeMode::Light, code_theme("one-light"));
        preferences.set_code_theme(ThemeMode::Dark, None);
        let saved = serde_json::to_string(&preferences).unwrap();
        let loaded: Preferences = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.code_themes().light.map(|theme| theme.id), Some("one-light"));
        assert_eq!(loaded.code_themes().dark, None, "Auto is a choice, not a missing one");
        preferences.reset_code_themes();
        assert_eq!(preferences.code_themes(), defaults);

        let unusable = Preferences {
            light_code_theme: Some("nord".into()),
            dark_code_theme: Some("removed".into()),
            ..Preferences::default()
        };
        assert_eq!(unusable.code_themes(), defaults);
    }

    #[test]
    fn each_picker_offers_auto_and_the_themes_of_its_lightness() {
        for (mode, included, excluded) in [
            (ThemeMode::Light, "github-light", "nord"),
            (ThemeMode::Dark, "nord", "github-light"),
        ] {
            let options = CodeThemeOption::for_mode(mode);
            assert!(options[0].0.is_none());
            let offers = |id: &str| options.iter().any(|option| option.0.is_some_and(|theme| theme.id == id));
            assert!(offers(included) && !offers(excluded));
        }
    }
}
