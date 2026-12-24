//! Per-kind palette texts: title, placeholder, and empty-state copy.

use super::*;

pub(super) struct PaletteTexts {
    pub title: String,
    pub placeholder: String,
    pub empty_title: String,
    pub empty_description: String,
}

impl DesktopView {
    pub(super) fn palette_texts(&self, catalog_empty: bool, older_history_available: bool) -> PaletteTexts {
        let models = self.palette_panel.palette_kind == PaletteKind::Models;
        let prompt_history = self.palette_panel.palette_kind == PaletteKind::PromptHistory;
        let modes = self.palette_panel.palette_kind == PaletteKind::Modes;
        let conversation_search = self.palette_panel.palette_kind == PaletteKind::ConversationSearch;
        let title = match self.palette_panel.palette_kind {
            PaletteKind::OptionsSearch => {
                // English literal until full translations ship, matching the
                // command-palette entry that opens this surface.
                "Search all options".to_string()
            }
            PaletteKind::Models => rust_i18n::t!(i18n::COMPOSER_CHOOSE_MODEL).to_string(),
            PaletteKind::ConversationSearch => rust_i18n::t!("app.palette.title.conversation_search").to_string(),
            PaletteKind::ModelOptions => rust_i18n::t!("app.composer.select_model").to_string(),
            PaletteKind::AddContext => rust_i18n::t!(i18n::COMPOSER_ADD_CONTEXT).to_string(),
            PaletteKind::FileMentions => rust_i18n::t!("app.palette.title.file_mention").to_string(),
            PaletteKind::SlashCommands => rust_i18n::t!("app.palette.title.slash_commands").to_string(),
            PaletteKind::PromptHistory => rust_i18n::t!("app.palette.title.prompt_history").to_string(),
            PaletteKind::Permissions => rust_i18n::t!("app.palette.title.permissions").to_string(),
            PaletteKind::Modes => rust_i18n::t!("app.palette.title.modes").to_string(),
            PaletteKind::Fonts(FontTarget::Ui) => rust_i18n::t!("app.palette.title.ui_font").to_string(),
            PaletteKind::Fonts(FontTarget::Code) => rust_i18n::t!("app.palette.title.code_font").to_string(),
            PaletteKind::SettingsSearch => rust_i18n::t!(i18n::SETTINGS_SEARCH_TITLE).to_string(),
            PaletteKind::ConfigSettings => rust_i18n::t!(i18n::PALETTE_TITLE_CONFIGURATION).to_string(),
            PaletteKind::ReviewFiles => rust_i18n::t!("app.palette.title.changed_file").to_string(),
            PaletteKind::ReviewComparison => "Choose what to compare".to_string(),
            PaletteKind::Commands => rust_i18n::t!("app.palette.title.commands").to_string(),
            PaletteKind::GoTo => rust_i18n::t!(i18n::PALETTE_TITLE_GO_TO).to_string(),
        };
        let placeholder = if self.palette_panel.palette_kind == PaletteKind::OptionsSearch {
            // English literal until full translations ship (see title above).
            "Search models, modes, permissions, effort, and CLI settings…".to_string()
        } else if self.palette_panel.palette_kind == PaletteKind::SettingsSearch {
            rust_i18n::t!("app.settings.search.placeholder").to_string()
        } else if self.palette_panel.palette_kind == PaletteKind::ConfigSettings {
            rust_i18n::t!("app.palette.placeholder.configuration").to_string()
        } else if matches!(self.palette_panel.palette_kind, PaletteKind::Fonts(_)) {
            rust_i18n::t!("app.palette.placeholder.fonts").to_string()
        } else if models {
            rust_i18n::t!("app.composer.search_models").to_string()
        } else if self.palette_panel.palette_kind == PaletteKind::FileMentions {
            rust_i18n::t!("app.palette.placeholder.workspace_files").to_string()
        } else if self.palette_panel.palette_kind == PaletteKind::SlashCommands {
            rust_i18n::t!("app.palette.placeholder.commands").to_string()
        } else if self.palette_panel.palette_kind == PaletteKind::ReviewFiles {
            rust_i18n::t!("app.palette.placeholder.changed_files").to_string()
        } else if self.palette_panel.palette_kind == PaletteKind::ReviewComparison {
            "Search branches and commits".to_string()
        } else if conversation_search {
            rust_i18n::t!("app.palette.placeholder.conversation").to_string()
        } else if prompt_history {
            rust_i18n::t!("app.palette.placeholder.filter_history").to_string()
        } else if modes {
            rust_i18n::t!("app.palette.placeholder.modes").to_string()
        } else {
            rust_i18n::t!("app.palette.placeholder.default").to_string()
        };
        let empty_title = if models && catalog_empty {
            rust_i18n::t!("app.palette.empty.no_models").to_string()
        } else if prompt_history && catalog_empty {
            rust_i18n::t!("app.palette.empty.no_prompts").to_string()
        } else if modes && catalog_empty {
            rust_i18n::t!("app.palette.empty.modes_unavailable").to_string()
        } else if conversation_search && older_history_available {
            rust_i18n::t!("app.palette.empty.no_loaded_match").to_string()
        } else {
            rust_i18n::t!("app.palette.empty.no_results").to_string()
        };
        let empty_description = if models && catalog_empty {
            rust_i18n::t!("app.palette.empty.models_reload").to_string()
        } else if prompt_history && catalog_empty {
            rust_i18n::t!("app.palette.empty.prompts_hint").to_string()
        } else if modes && catalog_empty {
            rust_i18n::t!("app.palette.empty.modes_reload").to_string()
        } else if conversation_search && older_history_available {
            rust_i18n::t!("app.palette.empty.older_history").to_string()
        } else {
            rust_i18n::t!("app.palette.empty.try_different_search").to_string()
        };
        PaletteTexts { title, placeholder, empty_title, empty_description }
    }
}
