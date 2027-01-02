//! Settings dropdowns: the select entities behind the language,
//! chat width, code theme, file destination, CLI terminal, and turn-completion
//! preferences, their event subscriptions, and the installed-app scan that
//! fills the two launch-destination pickers.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `settings_selects`. The
/// entities and subscriptions are built by bootstrap, which holds the window,
/// so it constructs this struct with a literal rather than a 12-argument `new`.
pub(crate) struct SettingsSelectsState {
    pub(super) ui_language_select: Entity<ChoiceSelectState<UiLanguage>>,
    pub(super) _ui_language_subscription: Subscription,
    pub(super) chat_width_select: Entity<ChoiceSelectState<preferences::ChatWidth>>,
    pub(super) _chat_width_subscription: Subscription,
    pub(super) light_code_theme: appearance_code_theme::CodeThemeSelect,
    pub(super) dark_code_theme: appearance_code_theme::CodeThemeSelect,
    pub(super) file_destination_select: Entity<ChoiceSelectState<preferences::FileOpenDestination>>,
    pub(super) _file_destination_subscription: Subscription,
    pub(super) cli_terminal_select: Entity<ChoiceSelectState<preferences::CliTerminal>>,
    /// One-shot installed-app scan shared by the file-destination and CLI
    /// terminal pickers; `Some` once started, so it never runs twice.
    pub(super) destination_discovery_task: Option<Task<()>>,
    pub(super) _cli_terminal_subscription: Subscription,
    pub(super) turn_completion_select: Entity<ChoiceSelectState<preferences::TurnCompletionMode>>,
    pub(super) _turn_completion_subscription: Subscription,
}
