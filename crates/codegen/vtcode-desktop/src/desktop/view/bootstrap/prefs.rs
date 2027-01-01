//! Saved-preference load/persist steps split from view construction.

use super::*;
use crate::desktop::files;
use crate::desktop::view::web_float::FloatCorner;

pub(super) fn apply_initial_theme(
    preferences: &preferences::Preferences,
    id: &str,
    window: &mut Window,
    cx: &mut App,
) -> (ThemeMode, String) {
    let mode =
        themes::apply_selection_with_contrast(id, preferences.contrast(), &preferences.custom_themes, Some(window), cx);
    themes::set_code_themes(preferences.code_themes(), cx);
    // Apply the saved scale before the view exists. The window rem comes from
    // `theme.font_size`, and rem-cached children (composer input, textareas,
    // sliders) are built inside the view constructor: writing typography after
    // that constructor makes the first frame render at the default scale and
    // jump once the saved one lands. This is idempotent with the view's later
    // `apply_loaded_preferences`, which only refreshes view-owned fields.
    let _ = appearance::apply_typography_to_theme(preferences, mode, &typography::default_code_font(cx), cx);
    (mode, themes::canonical_selection(id, mode, &preferences.custom_themes))
}

impl DesktopView {
    /// Both Settings pickers and the file menus share one scan. Their saved and built-in choices
    /// are available immediately, including a saved app that has been removed.
    pub(in crate::desktop::view) fn discover_launch_destinations(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.settings_selects.destination_discovery_task.is_some() {
            return;
        }
        self.settings_selects.destination_discovery_task = Some(cx.spawn_in(window, async move |view, cx| {
            let detected = cx.background_spawn(async { files::installed_apps(&files::app_roots()) }).await;
            let _updated = view.update_in(cx, |view, window, cx| {
                let destinations =
                    preferences::FileOpenDestination::offered(view.preferences.file_open_destination(), &detected);
                view.settings_selects.file_destination_select.update(cx, |state, cx| {
                    state.set_items(preferences::FileDestinationOption::for_destinations(&destinations), window, cx);
                });
                let terminals = preferences::CliTerminal::offered(view.preferences.cli_terminal(), &detected);
                view.settings_selects.cli_terminal_select.update(cx, |state, cx| {
                    state.set_items(preferences::CliTerminalOption::for_terminals(&terminals), window, cx);
                });
                view.files_pane.installed_apps = detected;
            });
        }));
    }

    #[cfg(test)]
    pub(in crate::desktop::view) fn load_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preferences.theme.is_some() || self.preferences.contrast() > 0 {
            let id = self.preferences.theme.as_deref().unwrap_or(&self.theme_id);
            (self.theme_mode, self.theme_id) = apply_initial_theme(&self.preferences, id, window, cx);
        }
        self.refresh_composer_highlight(cx);
        self.apply_loaded_preferences(cx);
    }

    /// Apply preferences after the initial palette has been selected.
    pub(super) fn apply_loaded_preferences(&mut self, cx: &mut Context<Self>) {
        let preferences = &mut self.preferences;
        preferences.follow_cli_theme = Some(preferences.follow_cli_theme.unwrap_or(preferences.theme.is_none()));
        self.pane_layout.sidebar_width = preferences.sidebar_width();
        self.side_pane.restore(preferences);
        self.web_pane.corner = FloatCorner::from_saved(preferences.browser_corner.as_deref());
        self.apply_typography(cx);
        self.refresh_dock_icon();
        self.open_side_pane_for_empty_session(cx);
        cx.notify();
    }

    /// Persist the current comfort settings. This is the one write point for
    /// every layout change (pointer drop, key release, and discrete toggles),
    /// so it also retires any deferred splitter-key write.
    pub(in crate::desktop::view) fn save_preferences(&mut self) {
        self.pane_layout.layout_save_pending = false;
        self.preferences.theme = Some(self.theme_id.clone());
        self.preferences.zen_mode = Some(self.pane_layout.zen_mode);
        self.preferences.sidebar_width = Some(self.pane_layout.sidebar_width);
        self.side_pane.save_to(&mut self.preferences);
        self.preferences.save();
    }
}
