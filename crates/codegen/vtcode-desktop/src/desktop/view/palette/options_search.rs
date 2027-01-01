//! Unified options search: one corpus over every option the UI can change.
//!
//! Rows are built with the same helpers as their dedicated pickers, so a row
//! found here carries the exact action (and availability gate) of the pill
//! popup it complements. The palette never invents a parallel action path.

use super::*;

/// Permission rows shared with the dedicated composer picker. Both surfaces
/// must emit the same typed selection and the same search keywords.
pub(in crate::desktop::view) fn permission_palette_entries() -> Vec<PaletteCommand> {
    [
        protocol::PermissionMode::Ask,
        protocol::PermissionMode::AutoApproveCommands,
        protocol::PermissionMode::FullAccess,
    ]
    .into_iter()
    .map(|mode| {
        let mut entry = command(
            session_options::permission_mode_label(mode),
            PaletteAction::SelectSessionOptions(protocol::SessionOptionsSelectParams {
                permission_mode: Some(mode),
                ..Default::default()
            }),
        );
        entry.description = Some(rust_i18n::t!(mode.description_key()).to_string().into());
        entry.keywords = vec!["permission".to_string(), "policy".to_string(), mode.label().to_string()];
        entry
    })
    .collect()
}

/// Agent-mode rows shared with the dedicated composer picker.
pub(in crate::desktop::view) fn mode_palette_entries(
    options: &protocol::SessionOptionsSnapshot,
) -> Vec<PaletteCommand> {
    options
        .available_modes
        .iter()
        .map(|mode| {
            let mut entry = command(
                composer_controls::capitalize_agent_label(&mode.display_name),
                PaletteAction::SelectSessionOptions(protocol::SessionOptionsSelectParams {
                    mode: Some(mode.name.clone()),
                    ..Default::default()
                }),
            );
            entry.description = Some(mode.description.clone().into());
            entry.keywords = vec!["agent".to_string(), "mode".to_string(), mode.name.clone()];
            entry
        })
        .collect()
}

impl DesktopView {
    pub(in crate::desktop::view) fn open_options_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.toggle_palette_kind(PaletteKind::OptionsSearch, window, cx) {
            return;
        }
        self.show_palette(PaletteKind::OptionsSearch, self.options_search_groups(), window, cx);
    }

    /// Build the search corpus from the sources currently available. Each
    /// section is gated by the same predicate its dedicated picker checks, so
    /// search cannot surface a row that selection would silently refuse.
    fn options_search_groups(&self) -> Vec<(String, Vec<PaletteCommand>)> {
        let mut groups = Vec::new();
        if self.can_select_session_options() {
            groups.extend(self.session_options_groups());
        }
        if self.can_edit_cli_settings()
            && let Some(snapshot) = self.config_page.cli_config_settings.as_ref()
        {
            let prefix = rust_i18n::t!("app.settings.search.group_cli_config").to_string();
            groups.extend(
                configuration::config_palette_groups(snapshot)
                    .into_iter()
                    .map(|(section, entries)| (format!("{prefix} · {section}"), entries)),
            );
        }
        groups
    }

    fn session_options_groups(&self) -> Vec<(String, Vec<PaletteCommand>)> {
        let mut groups = Vec::new();

        let active = self.active_model_fallback();
        let mut models: Vec<PaletteCommand> = self
            .models
            .iter()
            .chain(active.iter())
            .map(|model| model_palette_command(model, self.model_is_current(&model.provider, &model.id)))
            .collect();
        models.sort_by_key(|entry| !self.is_current_palette_action(&entry.action));
        if !models.is_empty() {
            groups.push((rust_i18n::t!(i18n::COMPOSER_CHOOSE_MODEL).to_string(), models));
        }

        let modes: Vec<PaletteCommand> = self.session_options().into_iter().flat_map(mode_palette_entries).collect();
        if !modes.is_empty() {
            groups.push((rust_i18n::t!("app.palette.title.modes").to_string(), modes));
        }

        groups.push((rust_i18n::t!("app.palette.title.permissions").to_string(), permission_palette_entries()));

        let efforts: Vec<PaletteCommand> = self
            .visible_effort_levels()
            .into_iter()
            .map(|effort| {
                let mut entry = command(
                    rust_i18n::t!("app.composer.use_effort", effort = effort.as_str()).to_string(),
                    PaletteAction::SelectSessionOptions(protocol::SessionOptionsSelectParams {
                        reasoning_effort: Some(effort),
                        ..Default::default()
                    }),
                );
                entry.keywords = vec!["effort".to_string(), "reasoning".to_string()];
                entry
            })
            .collect();
        if !efforts.is_empty() {
            groups.push((rust_i18n::t!("app.composer.palette_group_effort").to_string(), efforts));
        }

        groups
    }
}
