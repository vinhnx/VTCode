use std::sync::Once;

use gpui_kit::component as gpui_component;

use super::preferences::SavedChoice;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum UiLanguage {
    #[default]
    English,
    Vietnamese,
    Spanish,
    French,
    Japanese,
    German,
    Italian,
    SimplifiedChinese,
    TraditionalChineseTaiwan,
    TraditionalChineseHongKong,
    BrazilianPortuguese,
    Korean,
    Dutch,
    Russian,
    Indonesian,
    Turkish,
    Polish,
    Hindi,
    Ukrainian,
    Swedish,
}

impl UiLanguage {
    pub(super) const ALL: [Self; 20] = [
        Self::English,
        Self::Vietnamese,
        Self::Spanish,
        Self::French,
        Self::Japanese,
        Self::German,
        Self::Italian,
        Self::SimplifiedChinese,
        Self::TraditionalChineseTaiwan,
        Self::TraditionalChineseHongKong,
        Self::BrazilianPortuguese,
        Self::Korean,
        Self::Dutch,
        Self::Russian,
        Self::Indonesian,
        Self::Turkish,
        Self::Polish,
        Self::Hindi,
        Self::Ukrainian,
        Self::Swedish,
    ];

    pub(super) fn from_saved(value: Option<&str>) -> Self {
        let Some(value) = value.map(str::trim) else {
            return Self::English;
        };
        let locale = value.replace('_', "-");
        if locale
            .split('-')
            .any(|part| part.is_empty() || !part.chars().all(|ch| ch.is_ascii_alphanumeric()))
        {
            return Self::English;
        }
        Self::ALL
            .into_iter()
            .find(|language| language.locale().eq_ignore_ascii_case(&locale))
            .or_else(|| {
                let base = locale.split('-').next()?;
                Self::ALL
                    .into_iter()
                    .find(|language| language.locale().len() == 2 && language.locale().eq_ignore_ascii_case(base))
            })
            .unwrap_or(Self::English)
    }

    pub(super) const fn locale(self) -> &'static str {
        self.names().0
    }

    /// The locale id and the name that speakers of the language read.
    const fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::English => ("en", "English"),
            Self::Vietnamese => ("vi", "Tiếng Việt"),
            Self::Spanish => ("es", "Español"),
            Self::French => ("fr", "Français"),
            Self::Japanese => ("ja", "日本語"),
            Self::German => ("de", "Deutsch"),
            Self::Italian => ("it", "Italiano"),
            Self::SimplifiedChinese => ("zh-CN", "简体中文"),
            Self::TraditionalChineseTaiwan => ("zh-TW", "繁體中文（台灣）"),
            Self::TraditionalChineseHongKong => ("zh-HK", "繁體中文（香港）"),
            Self::BrazilianPortuguese => ("pt-BR", "Português (Brasil)"),
            Self::Korean => ("ko", "한국어"),
            Self::Dutch => ("nl", "Nederlands"),
            Self::Russian => ("ru", "Русский"),
            Self::Indonesian => ("id", "Bahasa Indonesia"),
            Self::Turkish => ("tr", "Türkçe"),
            Self::Polish => ("pl", "Polski"),
            Self::Hindi => ("hi", "हिन्दी"),
            Self::Ukrainian => ("uk", "Українська"),
            Self::Swedish => ("sv", "Svenska"),
        }
    }
}

impl SavedChoice for UiLanguage {
    const CHOICES: &'static [Self] = &Self::ALL;
    const ROW: &'static str = "language-option";

    fn id(self) -> &'static str {
        self.locale()
    }

    fn label(self) -> String {
        self.names().1.to_string()
    }
}

static KIT_TRANSLATIONS: Once = Once::new();

/// Register app-owned overrides for GPUI Kit once, then select the locale.
/// `rust-i18n` locale changes are global and do not notify GPUI.
pub(super) fn initialize(language: UiLanguage) {
    KIT_TRANSLATIONS.call_once(|| rust_i18n::extend!(gpui_component));
    set_language(language);
}

pub(super) fn set_language(language: UiLanguage) {
    // `gpui_component::set_locale` re-exports `rust_i18n::set_locale`: both the
    // app's `t!` and the component's extended lookups read this same global.
    rust_i18n::set_locale(language.locale());
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_appearance;
#[cfg(test)]
mod tests_browser;
#[cfg(test)]
mod tests_changelog;
#[cfg(test)]
mod tests_composer;
#[cfg(test)]
mod tests_configuration;
#[cfg(test)]
mod tests_inspector;
#[cfg(test)]
mod tests_locales;
#[cfg(test)]
mod tests_misc;
#[cfg(test)]
mod tests_navigation;
#[cfg(test)]
mod tests_service;
#[cfg(test)]
mod tests_session;
#[cfg(test)]
mod tests_shortcuts;
#[cfg(test)]
mod tests_transcript;
#[cfg(test)]
mod tests_untranslated;
#[cfg(test)]
#[cfg(test)]
mod tests_workspace;
