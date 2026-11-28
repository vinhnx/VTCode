//! CLI preference inheritance stays behind the typed local-service boundary.
use super::*;

fn known_theme(id: &str) -> bool {
    id == themes::SYSTEM_LIGHT_ID || id == themes::SYSTEM_DARK_ID || themes::find(id).is_some()
}

/// Cloned render inputs for the shared CLI-preferences group (see
/// `NotificationSettingsProps` for the Kit-hosting rationale).
#[derive(Clone)]
pub(super) struct SharedPreferencesProps {
    pub(super) shared_theme: Option<String>,
    pub(super) follow_cli_theme: Option<bool>,
    pub(super) desktop_theme: Option<String>,
    pub(super) focus_handle: FocusHandle,
    pub(super) can_sync: bool,
    pub(super) can_reload: bool,
}

impl SharedPreferencesProps {
    /// Snapshot the view fields the shared-preferences builder reads.
    /// Both the legacy shell wrapper and the Kit adapter build props here.
    pub(super) fn capture(view: &DesktopView) -> Self {
        Self {
            shared_theme: view
                .configuration
                .as_ref()
                .and_then(|configuration| configuration.shared_ui.as_ref())
                .map(|shared| shared.theme.clone()),
            follow_cli_theme: view.preferences.follow_cli_theme,
            desktop_theme: view.preferences.theme.clone(),
            focus_handle: view.focus_handle.clone(),
            can_sync: view.can_sync_theme_to_cli(),
            can_reload: view.can_reload_cli_settings(),
        }
    }
}

impl DesktopView {
    fn has_unresolved_submission(&self) -> bool {
        self.submissions.retained_submission.is_some()
            || self.submissions.pending_submission.is_some()
            || self.submissions.first_submission.is_some()
    }

    pub(super) fn can_sync_theme_to_cli(&self) -> bool {
        let Some(cli_id) = themes::cli_id_for(&self.theme_id) else {
            return false;
        };
        self.session_change_idle()
            && !self.has_unresolved_submission()
            && !self.attachment_panel.attachments_picker_open
            && self.attachment_panel.attachments_task.is_none()
            && !self.workspace_selection.workspace_picker_open
            && self
                .configuration
                .as_ref()
                .and_then(|configuration| configuration.shared_ui.as_ref())
                .is_some_and(|preferences| preferences.theme != cli_id)
    }

    pub(super) fn sync_theme_to_cli(&mut self, cx: &mut Context<Self>) {
        if !self.can_sync_theme_to_cli() {
            return;
        }
        let Some(cli_id) = themes::cli_id_for(&self.theme_id) else {
            return;
        };
        let params = protocol::ThemePreferenceSelectParams { theme: cli_id.to_string() };
        if self.request(protocol::method::CONFIG_THEME, serde_json::json!(params)) {
            self.session_load.session_request = Some(protocol::method::CONFIG_THEME);
            self.status = rust_i18n::t!("app.settings.cli_sync.saving_theme").to_string();
            self.error = None;
        } else {
            self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
        }
        cx.notify();
    }

    pub(super) fn can_reload_cli_settings(&self) -> bool {
        self.workspace.is_some()
            && self.workspace_switch_idle()
            && self.interaction_panel.interaction.is_none()
            && !self.has_unresolved_submission()
            && !self.attachment_panel.attachments_picker_open
            && self.attachment_panel.attachments_task.is_none()
            && !self.workspace_selection.workspace_picker_open
    }

    pub(super) fn reload_cli_settings(&mut self, cx: &mut Context<Self>) {
        if !self.can_reload_cli_settings() {
            self.error = Some(rust_i18n::t!("app.settings.cli_sync.reload_blocked").to_string());
            cx.notify();
            return;
        }
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        if let Some(backend) = self.backend.as_ref() {
            // Wait for the supervised transport's terminal event before replacing it.
            if backend.commands.try_send(BackendCommand::Stop).is_err() {
                self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
            } else {
                self.pending_workspace = Some(workspace);
                self.status = rust_i18n::t!("app.settings.cli_sync.reloading").to_string();
            }
        } else {
            self.start_workspace(workspace, cx);
        }
        cx.notify();
    }

    pub(super) fn reload_cli_settings_from_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_cli_settings(cx);
        self.restore_focus_after_review_close(window, cx);
    }

    pub(super) fn sync_cli_theme(&mut self, cx: &mut Context<Self>) {
        if !self.preferences.follow_cli_theme.unwrap_or(self.preferences.theme.is_none()) {
            return;
        }
        let theme = self
            .configuration
            .as_ref()
            .and_then(|configuration| configuration.shared_ui.as_ref())
            .map(|preferences| preferences.theme.clone());
        let Some(theme) = theme else {
            return;
        };
        if !known_theme(&theme) {
            self.error = Some(rust_i18n::t!("app.settings.cli_sync.theme_unavailable").to_string());
            return;
        }
        self.preferences.follow_cli_theme = Some(true);
        self.apply_theme_state(theme, None, cx);
    }

    pub(super) fn render_shared_preferences_content(
        props: &SharedPreferencesProps,
        view: Entity<Self>,
        cx: &mut App,
    ) -> AnyElement {
        let theme = props.shared_theme.clone();
        let follows = props.follow_cli_theme.unwrap_or(props.desktop_theme.is_none());
        // Both the button label and its tooltip retain the same text. Convert
        // once and clone the shared handle instead of building a second value
        // from `&str` for each Kit builder.
        let sync_label: gpui_kit::SharedString = rust_i18n::t!("app.settings.cli_sync.sync_theme").to_string().into();
        let reload_label: gpui_kit::SharedString =
            rust_i18n::t!("app.settings.cli_sync.reload_settings").to_string().into();
        let use_theme_label: gpui_kit::SharedString =
            rust_i18n::t!("app.settings.cli_sync.use_theme").to_string().into();
        let group = settings_group_box(rust_i18n::t!("app.settings.cli_sync.group").to_string(), &cx.theme().colors)
            .child(div().text_sm().child(match theme.as_ref() {
                Some(theme) => {
                    let mode = if follows {
                        rust_i18n::t!("app.settings.cli_sync.following").to_string()
                    } else {
                        rust_i18n::t!("app.settings.cli_sync.desktop_override").to_string()
                    };
                    rust_i18n::t!("app.settings.cli_sync.theme_status", theme = theme, mode = mode).to_string()
                }
                None => rust_i18n::t!("app.settings.cli_sync.disconnected").to_string(),
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        desktop_secondary_button("sync-cli-theme")
                            .label(sync_label.clone())
                            .tooltip_with_action(sync_label, &SyncCliTheme, Some(key_context::DESKTOP))
                            .desktop_disabled(!props.can_sync)
                            .dispatches_desktop_action(SyncCliTheme, props.focus_handle.clone()),
                    )
                    .child(
                        desktop_secondary_button("reload-cli-settings")
                            .label(reload_label.clone())
                            .tooltip_with_action(reload_label, &ReloadCliSettings, Some(key_context::DESKTOP))
                            .desktop_disabled(!props.can_reload)
                            .dispatches_desktop_action(ReloadCliSettings, props.focus_handle.clone()),
                    )
                    .child(
                        desktop_secondary_button("use-cli-theme")
                            .label(use_theme_label)
                            .desktop_disabled(theme.as_deref().is_none_or(|theme| !known_theme(theme)))
                            .on_click({
                                let view = view.clone();
                                move |_, window: &mut Window, cx: &mut App| {
                                    view.update(cx, |view, cx| {
                                        let theme = view
                                            .configuration
                                            .as_ref()
                                            .and_then(|configuration| configuration.shared_ui.as_ref())
                                            .map(|preferences| preferences.theme.clone());
                                        if let Some(theme) = theme.filter(|theme| known_theme(theme)) {
                                            view.preferences.follow_cli_theme = Some(true);
                                            view.apply_theme_state(theme, Some(window), cx);
                                        }
                                    });
                                }
                            }),
                    ),
            )
            .footer(rust_i18n::t!("app.settings.cli_sync.footer").to_string());
        accessible_group_box("cli-preferences-group", rust_i18n::t!("app.settings.cli_sync.group").to_string(), group)
    }

    pub(super) fn import_cli_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shared) = self
            .configuration
            .as_ref()
            .and_then(|configuration| configuration.shared_ui.as_ref())
        else {
            return;
        };
        if shared.shortcuts.is_empty() {
            self.shortcut_editor.shortcut_message = Some(if shared.shortcut_warnings.is_empty() {
                rust_i18n::t!("app.shortcuts.no_cli_overrides").to_string()
            } else {
                shared.shortcut_warnings.join("; ")
            });
            cx.notify();
            return;
        }
        let mut preferences = self.preferences.clone();
        preferences.shortcuts = self.shortcut_editor.shortcut_draft.clone();
        for (action, keys) in &shared.shortcuts {
            let _previous = preferences
                .shortcuts
                .insert(action.clone(), keys.first().cloned().unwrap_or_default());
        }
        let message = match shortcuts::bindings(&preferences.shortcuts, cx) {
            Err(error) => error,
            Ok(_) => match preferences.try_save() {
                Err(error) => error,
                Ok(()) => {
                    bootstrap::reinstall_shortcuts(
                        cx,
                        &self.preferences.shortcuts,
                        &preferences.shortcuts,
                        self.menus_show_exit_full_screen,
                    );
                    self.shortcut_editor.shortcut_draft = shortcuts::draft_from(&preferences.shortcuts);
                    self.shortcut_editor.shortcut_capture = None;
                    self.preferences = preferences;
                    self.shortcut_editor.shortcuts_editing = false;
                    self.focus_settings_selection(window, cx);
                    if shared.shortcut_warnings.is_empty() {
                        rust_i18n::t!("app.shortcuts.cli_imported").to_string()
                    } else {
                        rust_i18n::t!(
                            "app.shortcuts.cli_imported_warnings",
                            warnings = shared.shortcut_warnings.join("; ")
                        )
                        .to_string()
                    }
                }
            },
        };
        self.shortcut_editor.shortcut_message = Some(message);
        cx.notify();
    }
}
