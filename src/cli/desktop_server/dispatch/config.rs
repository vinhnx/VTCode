//! Desktop JSON-RPC dispatch: configuration, trust, model-selection, and composer-resource methods.

use super::*;

pub(super) async fn handle_config_method(context: &ServiceContext, request: &Request) -> Result<(Value, bool)> {
    use protocol::method;

    match request.method.as_str() {
        method::CONFIG_DISCOVER => {
            let agent = active_agent_config(context).await;
            let snapshot = configuration_snapshot(context, &agent).await?;
            Ok((serde_json::to_value(snapshot)?, false))
        }
        method::CONFIG_SETTINGS_READ => {
            let snapshot = config_settings::read(context.workspace.clone()).await?;
            Ok((serde_json::to_value(snapshot)?, false))
        }
        method::CONFIG_SETTINGS_WRITE => {
            let params: protocol::ConfigSettingsWriteParams = parse_params(&request.params)?;
            ensure_no_active_turn(context).await?;
            if !context.state.lock().await.pending_interactions.is_empty() {
                bail!("Resolve the pending CLI interaction before changing configuration");
            }
            let result = config_settings::write(context.workspace.clone(), params).await?;
            stop_webmcp_bridge(context).await;
            // The write targets disk; keep the thread across the restart.
            restart_session_preserving_thread(context, |_| {}).await?;
            Ok((serde_json::to_value(result)?, false))
        }
        method::WORKSPACE_TRUST_UPDATE => {
            let params: protocol::WorkspaceTrustUpdateParams = parse_params(&request.params)?;
            ensure_no_active_turn(context).await?;
            if !context.state.lock().await.pending_interactions.is_empty() {
                bail!("Resolve the pending CLI interaction before changing workspace trust");
            }
            let snapshot = workspace_trust::update(&context.workspace, params).await?;
            // Full access is session-only and cannot coexist with full-auto
            // trust. Drop it so the restarted session has one authority path.
            restart_session_preserving_thread(context, |state| {
                if snapshot.is_full_auto()
                    && state.session_options.permission_mode == Some(protocol::PermissionMode::FullAccess)
                {
                    state.session_options.permission_mode = None;
                    state.permission_before_full_access = None;
                }
            })
            .await?;
            Ok((serde_json::to_value(snapshot)?, false))
        }
        method::CONFIG_OPEN_FILE => {
            let params: protocol::ConfigOpenFileParams = parse_params(&request.params)?;
            config_settings::open_file(context.workspace.clone(), params.target).await?;
            Ok((json!({ "opened": true }), false))
        }
        method::CONFIG_MODELS => {
            let (provider, model) = {
                let agent = active_agent_config(context).await;
                (agent.provider.clone(), agent.model.clone())
            };
            let models = catalog_models(&provider, &model);
            Ok((serde_json::to_value(models)?, false))
        }
        method::CONFIG_SELECT => {
            let params: ModelSelectParams = parse_params(&request.params)?;
            ensure_no_active_turn(context).await?;
            if !catalog_models(&params.provider, &params.model)
                .iter()
                .any(|model| model.provider == params.provider && model.id == params.model)
            {
                bail!("unknown provider/model selection");
            }
            if let Some(error) = deferred_external_preset_error(&params.provider) {
                bail!("{error}");
            }
            // Re-resolve credentials for the newly selected provider so later
            // turns authenticate as that provider. A failed resolution keeps
            // the selection but reports `authenticated: false`; the desktop
            // guides recovery instead of disconnecting.
            let api_key_env = if params.provider.eq_ignore_ascii_case(&context.startup.agent_config.provider) {
                context.startup.agent_config.api_key_env.clone()
            } else if let Some(custom) = context.startup.config.custom_provider(&params.provider) {
                custom.resolved_api_key_env()
            } else {
                vtcode_config::api_keys::api_key_env_var(&params.provider)
            };
            let override_auth =
                catalog::resolve_override_auth(context, &params.provider, &params.model, &api_key_env).await;
            // CLI parity: the inherited effort maps onto the new route
            // (nearest supported level, preferring lower) instead of
            // resetting, and the selection persists to the workspace config
            // so it survives service restarts. Persistence runs before the
            // restart so a rejection leaves the live session untouched.
            let supported = session_options::supported_efforts(&params.provider, &params.model);
            let requested = context
                .state
                .lock()
                .await
                .session_options
                .reasoning_effort
                .as_deref()
                .and_then(vtcode_config::types::ReasoningEffortLevel::parse)
                .unwrap_or(context.startup.agent_config.reasoning_effort);
            let supported_refs: Vec<&str> = supported.iter().map(String::as_str).collect();
            let mapped = crate::agent::runloop::unified::best_effort_reasoning(requested, &supported_refs);
            session_preferences::persist_model_selection(
                context.workspace.clone(),
                params.provider.clone(),
                params.model.clone(),
                mapped,
            )
            .await?;
            restart_session_preserving_thread(context, |state| {
                state.model_override = Some(params);
                state.model_override_auth = Some(override_auth);
                state.session_options.reasoning_effort = mapped.map(|level| level.as_str().to_owned());
            })
            .await?;
            let agent = active_agent_config(context).await;
            let snapshot = configuration_snapshot(context, &agent).await?;
            Ok((serde_json::to_value(snapshot)?, false))
        }
        method::CONFIG_SECRET_STORE => {
            let params: protocol::SecretStoreParams = parse_params(&request.params)?;
            let result = secret_store::store(context, params).await?;
            Ok((serde_json::to_value(result)?, false))
        }
        method::COMPOSER_RESOURCES => {
            ensure_no_active_turn(context).await?;
            let resources = timeout(Duration::from_secs(3), composer_resources::discover(context.workspace.clone()))
                .await
                .context("CLI resource discovery timed out")??;
            Ok((serde_json::to_value(resources)?, false))
        }
        method::CONFIG_OPTIONS => {
            let mut params: protocol::SessionOptionsSelectParams = parse_params(&request.params)?;
            ensure_no_active_turn(context).await?;
            if params.permission_mode == Some(protocol::PermissionMode::FullAccess)
                && context.startup.full_auto_requested
            {
                bail!("Full access cannot be combined with Full auto");
            }
            let agent = active_agent_config(context).await;
            // A previously selected effort the active model does not support
            // falls back to the model's highest supported effort instead of
            // rejecting the whole options change. A downgrade still requires
            // the workspace config to permit it, matching the CLI mapper.
            session_options::adjust_unsupported_reasoning_effort(
                &mut params,
                &agent.provider,
                &agent.model,
                context.startup.config.agent.allow_reasoning_effort_downgrade,
            );
            let speed_supported =
                crate::agent::runloop::unified::fast_mode::supports_fast_mode(&agent, &context.startup.config);
            let modes = session_options::discover_modes(context.workspace.clone()).await?;
            session_options::validate(&params, &agent.provider, &agent.model, speed_supported, &modes)?;
            if params.fast_mode.is_some() || params.mode.is_some() || params.reasoning_effort.is_some() {
                // Best-effort disk persistence: model-specific effort names
                // outside the CLI enum (e.g. "max") stay live-session-only.
                session_preferences::persist(
                    context.workspace.clone(),
                    agent.clone(),
                    params.fast_mode,
                    params.mode.clone(),
                    params
                        .reasoning_effort
                        .as_deref()
                        .and_then(vtcode_config::types::ReasoningEffortLevel::parse),
                )
                .await?;
            }
            restart_session_preserving_thread(context, |state| {
                if let Some(enabled) = params.fast_mode {
                    state.fast_mode_overrides.insert(agent.provider.to_ascii_lowercase(), enabled);
                }
                if params.permission_mode == Some(protocol::PermissionMode::FullAccess)
                    && state.session_options.permission_mode != Some(protocol::PermissionMode::FullAccess)
                {
                    state.permission_before_full_access = Some(state.session_options.permission_mode.unwrap_or(
                        if context.startup.skip_confirmations {
                            protocol::PermissionMode::AutoApproveCommands
                        } else {
                            protocol::PermissionMode::Ask
                        },
                    ));
                } else if params.permission_mode.is_some()
                    && params.permission_mode != Some(protocol::PermissionMode::FullAccess)
                {
                    state.permission_before_full_access = None;
                }
                session_options::merge(&mut state.session_options, params);
            })
            .await?;
            let agent = active_agent_config(context).await;
            Ok((serde_json::to_value(configuration_snapshot(context, &agent).await?)?, false))
        }
        method::CONFIG_THEME => {
            let params: protocol::ThemePreferenceSelectParams = parse_params(&request.params)?;
            ensure_no_active_turn(context).await?;
            let theme = theme_preferences::persist(context.workspace.clone(), params.theme).await?;
            // A theme change carries no runtime state: record the override and
            // leave the live session untouched instead of restarting it.
            context.state.lock().await.theme_override = Some(theme.clone());
            let agent = active_agent_config(context).await;
            let mut snapshot = configuration_snapshot(context, &agent).await?;
            if let Some(shared) = snapshot.shared_ui.as_mut() {
                shared.theme = theme;
            }
            Ok((serde_json::to_value(snapshot)?, false))
        }
        _ => bail!("unknown desktop method"),
    }
}
