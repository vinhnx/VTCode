//! Configuration, update, diagnostics, and catalog response families.

use super::*;

impl DesktopView {
    /// Ask a service that just connected for what the window still needs.
    fn request_discovery(&mut self) {
        let window_ready = self.session_list.session_list_received && self.config_page.cli_config_settings.is_some();
        let mut requests = Vec::new();
        if self.session_load.opening.is_none() {
            // A load refreshes the configuration when it completes.
            requests.push(protocol::method::CONFIG_DISCOVER);
        }
        if !window_ready {
            requests.push(protocol::method::CONFIG_SETTINGS_READ);
        }
        // A restarted workspace keeps the last list on screen until this one.
        if !window_ready || self.models.is_empty() {
            requests.push(protocol::method::CONFIG_MODELS);
        }
        let mut queued = requests.into_iter().all(|method| self.request(method, json!({})));
        if !window_ready {
            // The page resets on workspace change in `prepare_workspace`;
            // discovery re-requests the current depth either way.
            queued = queued && self.request_session_list(self.session_list.session_list_limit);
            if queued {
                self.request_update_status();
            } else {
                self.session_list.session_list_failed = true;
            }
        }
        if !queued {
            self.error = Some(rust_i18n::t!(i18n::REQUEST_QUEUE_UNAVAILABLE).to_string());
        }
    }

    pub(super) fn handle_config_response(&mut self, method: &str, result: &Value, cx: &mut Context<Self>) -> bool {
        match method {
            protocol::method::WORKSPACE_REVIEW => {
                match serde_json::from_value::<protocol::WorkspaceReviewResult>(result.clone()) {
                    Ok(snapshot) => self.accept_workspace_review(snapshot, cx),
                    Err(_) => self.fail_workspace_review(rust_i18n::t!("app.service.review_invalid").to_string()),
                }
            }
            protocol::method::INITIALIZE => {
                let initialized = serde_json::from_value::<protocol::InitializeResult>(result.clone());
                match initialized {
                    Ok(info) if protocol::SUPPORTED_PROTOCOLS.contains(info.protocol) => {
                        if valid_slash_command_catalog(&info.slash_commands) {
                            self.composer_panel.slash_commands = info.slash_commands.clone();
                        } else {
                            self.composer_panel.slash_commands.clear();
                            self.error = Some(rust_i18n::t!("app.service.invalid_slash_catalog").to_string());
                        }
                        self.localize_slash_catalog();
                        self.service_info = Some(info);
                        self.status = rust_i18n::t!("app.service.connected_service").to_string();
                        vtcode_commons::startup_trace::record_milestone("desktop_backend_ready");
                        // The thread the user waits for goes first.
                        self.advance_opening(cx);
                        self.request_discovery();
                    }
                    _ => {
                        self.service_info = None;
                        self.backend = None;
                        self.fail_pending_navigation();
                        self.error = Some(rust_i18n::t!("app.service.invalid_init").to_string());
                        self.status = rust_i18n::t!("app.service.init_failed").to_string();
                        self.abandon_opening(cx);
                    }
                }
            }
            protocol::method::CONFIG_DISCOVER => {
                self.configuration = serde_json::from_value::<ConfigurationSnapshot>(result.clone()).ok();
                self.sync_cli_theme(cx);
                self.sync_onboarding_with_cli_setup(cx);
                self.restore_workspace_permission(cx);
                if self.credentials_missing() {
                    self.set_provider_auth_error();
                }
            }
            protocol::method::CONFIG_SETTINGS_READ => {
                self.handle_cli_config_read_response(result.clone(), cx);
            }
            protocol::method::CONFIG_SETTINGS_WRITE => {
                self.handle_cli_config_write_response(result.clone(), cx);
            }
            protocol::method::WORKSPACE_TRUST_UPDATE => {
                self.apply_workspace_trust_response(result.clone(), cx);
            }
            protocol::method::CONFIG_OPEN_FILE => {
                self.handle_config_open_file_response(cx);
            }
            protocol::method::CONFIG_SECRET_STORE => {
                self.handle_secret_store_response(result.clone(), cx);
            }
            protocol::method::UPDATE_STATUS => {
                self.handle_update_status_response(result.clone());
            }
            protocol::method::UPDATE_CHECK => {
                self.handle_update_check_response(result.clone());
            }
            protocol::method::DIAGNOSTICS_CHECKUP => {
                self.handle_diagnostics_checkup_response(result.clone());
            }
            protocol::method::DIAGNOSTICS_APPLY => {
                self.handle_diagnostics_apply_response(result.clone());
            }
            protocol::method::UPDATE_INSTALL => {
                // The response only acknowledges the start; phases
                // arrive on `update/installProgress`. Adopt the echoed
                // state so the UI never lags a rejected install.
                match serde_json::from_value::<protocol::UpdateInstallState>(result.clone()) {
                    Ok(state) => self.app_update.update_install_state = state,
                    Err(_) => {
                        self.app_update.update_install_state = protocol::UpdateInstallState::Failed {
                            message: rust_i18n::t!("app.service.invalid_updates").to_string(),
                        };
                    }
                }
            }
            protocol::method::UPDATE_ACKNOWLEDGE => {
                // Enhancement, not a requirement: an older service
                // lacks the method, and the banner already retired
                // itself locally. Apply the echoed snapshot without
                // touching the status-request in-flight flag.
                self.apply_update_status(result.clone());
            }
            protocol::method::CONFIG_MODELS => match serde_json::from_value::<Vec<protocol::ModelInfo>>(result.clone())
            {
                Ok(models) => self.models = models,
                Err(_) => self.error = Some(rust_i18n::t!("app.service.invalid_catalog").to_string()),
            },
            protocol::method::COMPOSER_RESOURCES => {
                self.composer_panel.resources_loading = false;
                match serde_json::from_value::<Vec<protocol::ComposerResource>>(result.clone()) {
                    Ok(resources)
                        if resources.len() <= 192
                            && resources.iter().all(|resource| {
                                protocol::ComposerResource::is_valid_name(&resource.name)
                                    && resource.description.chars().count() <= 400
                            }) =>
                    {
                        self.composer_panel.composer_resources = resources;
                        self.composer_panel.resources_loaded = true;
                    }
                    _ => self.error = Some(rust_i18n::t!("app.service.invalid_resource_catalog").to_string()),
                }
            }
            protocol::method::CONFIG_OPTIONS => match serde_json::from_value::<ConfigurationSnapshot>(result.clone()) {
                Ok(snapshot) => {
                    if let Some(choice) = self.pending_permission_choice.take()
                        && snapshot
                            .session_options
                            .as_ref()
                            .is_some_and(|options| options.permission_mode == choice)
                    {
                        self.save_workspace_permission(choice);
                    }
                    // The service restarts the runtime under the same
                    // session id; keep the thread, transcript, and tabs.
                    self.configuration = Some(snapshot);
                    self.status = rust_i18n::t!("app.service.runtime_updated").to_string();
                }
                Err(_) => {
                    self.pending_permission_choice = None;
                    self.backend = None;
                    self.error = Some(rust_i18n::t!("app.service.invalid_runtime").to_string());
                }
            },
            protocol::method::CONFIG_THEME => match serde_json::from_value::<ConfigurationSnapshot>(result.clone()) {
                Ok(snapshot) => {
                    let theme = snapshot
                        .shared_ui
                        .as_ref()
                        .map(|preferences| preferences.theme.clone())
                        .filter(|theme| themes::find(theme).is_some());
                    if let Some(theme) = theme {
                        // A theme change leaves the live session
                        // untouched; keep the thread and transcript.
                        self.configuration = Some(snapshot);
                        self.preferences.follow_cli_theme = Some(true);
                        self.apply_theme_state(theme, None, cx);
                        self.status = rust_i18n::t!("app.service.theme_saved").to_string();
                    } else {
                        self.backend = None;
                        self.error = Some(rust_i18n::t!("app.service.unsupported_theme").to_string());
                        self.status = rust_i18n::t!("app.service.theme_failed").to_string();
                    }
                }
                Err(_) => {
                    self.backend = None;
                    self.error = Some(rust_i18n::t!("app.service.invalid_theme").to_string());
                }
            },
            protocol::method::CONFIG_SELECT => match serde_json::from_value::<ConfigurationSnapshot>(result.clone()) {
                Ok(snapshot) => {
                    // The service restarted the runtime with the new
                    // provider/model under the same session id; keep the
                    // thread, transcript, and tabs.
                    let model = snapshot.model.clone();
                    for known in &mut self.models {
                        known.current = known.provider == snapshot.provider && known.id == snapshot.model;
                    }
                    self.configuration = Some(snapshot);
                    let _ = self.request(protocol::method::CONFIG_MODELS, json!({}));
                    self.status = rust_i18n::t!("app.service.switched_model", model = model.as_str()).to_string();
                }
                Err(_) => {
                    self.backend = None;
                    self.error = Some(rust_i18n::t!("app.service.invalid_runtime").to_string());
                }
            },
            protocol::method::STORAGE_SUMMARY => self.apply_storage_summary(result.clone()),
            _ => return false,
        }
        true
    }
}
