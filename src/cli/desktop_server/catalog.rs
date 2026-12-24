use vtcode_commons::provider::ExternalAcpPresetId;

use super::*;
use crate::agent::resume_route::{ResumeRoute, SessionRuntimeKind, restore_resume_route};
use crate::agent::runloop::model_picker::external_preset_choices;
use crate::agent::secret_store::SecretTarget;
use crate::external_acp::{PresetSpec, PresetStatus};
use vtcode_core::config::consent::{ConsentAnswer, bundled_skills_answer};
use vtcode_core::config::loader::ConfigManager;
use vtcode_core::skills::system::bundled_skills_grandfathered;

pub(super) fn workspace_label(workspace: &Path) -> String {
    workspace
        .file_name()
        .and_then(|part| part.to_str())
        .unwrap_or("workspace")
        .to_string()
}

/// Ask-first consent state for bundled system skills, for the Desktop card.
///
/// Mirrors the install gate exactly: an explicit answer wins, otherwise a
/// pre-consent cache grandfathers refreshes. `None` when the configuration
/// cannot be loaded; the client then stays silent and the server gate fails
/// closed on its own.
fn bundled_skills_consent(workspace: &Path) -> Option<protocol::BundledSkillsConsent> {
    let manager = ConfigManager::load_from_workspace(workspace).ok()?;
    let answer = bundled_skills_answer(&manager);
    Some(match answer {
        ConsentAnswer::Granted => protocol::BundledSkillsConsent::Granted,
        ConsentAnswer::Declined => protocol::BundledSkillsConsent::Declined,
        ConsentAnswer::Unasked => {
            if bundled_skills_grandfathered() {
                protocol::BundledSkillsConsent::Grandfathered
            } else {
                protocol::BundledSkillsConsent::Unasked
            }
        }
    })
}

/// Whether the CLI setup wizard already completed for this workspace. The
/// wizard writes an explicit workspace-layer `agent.provider`; deriving state
/// from it avoids a second marker that could drift from the real config.
fn setup_completed(workspace: &Path) -> bool {
    ConfigManager::load_from_workspace(workspace)
        .is_ok_and(|manager| manager.has_explicit_dotted_key_in_workspace("agent.provider"))
}

/// Credentials resolved when a `config/select` override was applied. A provider
/// switch must re-resolve: reusing the boot provider's key would authenticate
/// every later turn as the wrong provider (or with an empty key when the
/// service booted without credentials).
#[derive(Debug, Clone, Default)]
pub(super) struct OverrideAuth {
    pub(super) api_key: String,
    /// Resolution failure for the override provider; `None` means authenticated.
    pub(super) error: Option<String>,
}

/// The route an archived session was restored on (see
/// [`restore_resume_route`]), kept until the selection changes.
#[derive(Debug, Clone)]
pub(super) struct RestoredRoute {
    pub(super) selection: ModelSelectParams,
    pub(super) auth: OverrideAuth,
    /// Cleared once the user picks an effort, which then applies instead.
    pub(super) reasoning_effort: Option<vtcode_commons::reasoning::ReasoningEffortLevel>,
}

/// Resolve the route for an archived session about to be loaded. `None` keeps
/// the active route: an explicit `--model` wins, and an archived route this
/// service cannot run must not make the session unreadable.
pub(super) async fn resolve_restored_route(
    context: &ServiceContext,
    metadata: &vtcode_core::utils::session_archive::SessionArchiveMetadata,
) -> Option<RestoredRoute> {
    // Never start from another loaded session's restored route.
    let mut config = selected_agent_config(context, &*context.state.lock().await, None);
    let runs_here = |kind| match kind {
        SessionRuntimeKind::Codex => false,
        SessionRuntimeKind::Unified => true,
        SessionRuntimeKind::ExternalAcp(preset) => deferred_external_preset_error(preset.as_str()).is_none(),
    };
    let error = match restore_resume_route(&mut config, &context.live.get(), metadata, runs_here).await {
        Ok(ResumeRoute::Restored) => None,
        Ok(ResumeRoute::Unchanged) => return None,
        Ok(ResumeRoute::Unavailable(reason)) => {
            tracing::warn!(target: "vtcode.desktop", reason, "kept the active model for a loaded session");
            return None;
        }
        Err(error) => Some(format!("{error:#}")),
    };
    Some(RestoredRoute {
        selection: ModelSelectParams { provider: config.provider, model: config.model },
        auth: OverrideAuth { api_key: config.api_key, error },
        reasoning_effort: Some(config.reasoning_effort),
    })
}

/// The credential identity for `provider`. The startup provider keeps the one
/// the process resolved, which may come from `--api-key-env`.
pub(super) fn route_api_key_env(context: &ServiceContext, provider: &str) -> String {
    let startup = &context.startup.agent_config;
    if provider.eq_ignore_ascii_case(&startup.provider) {
        startup.api_key_env.clone()
    } else {
        vtcode_core::core::agent::config::runtime_api_key_env(&context.live.get(), provider)
    }
}

/// Credentials saved through `config/secret/store`, re-resolved at save time so
/// an in-app key save takes effect without a service restart. Applies to the
/// boot provider only; `config/select` overrides re-resolve on their own.
#[derive(Debug, Clone)]
pub(super) struct StoredSecretAuth {
    pub(super) provider: String,
    pub(super) auth: OverrideAuth,
}

/// Credentials from an in-app save that apply to `provider`: a recorded save
/// for the boot provider whose re-resolution succeeded.
fn stored_secret_for<'a>(state: &'a ServerState, provider: &str) -> Option<&'a OverrideAuth> {
    state
        .secret_store_auth
        .as_ref()
        .filter(|stored| stored.auth.error.is_none() && stored.provider.eq_ignore_ascii_case(provider))
        .map(|stored| &stored.auth)
}

/// Re-resolve the credential of every route on `provider` after its key was
/// saved. A restored session hides the selected and the boot route, and either
/// comes back with the next session, so refreshing only the active one would
/// lose the key. Routes on other providers stay as they are.
///
/// `env_key` is the stored identity's key name: the boot config may override
/// the variable, and an override's `api_key_env` trails the boot provider, so
/// neither is guaranteed to name the stored credential.
pub(super) async fn refresh_stored_auth(context: &ServiceContext, provider: &str, env_key: &str) {
    let (restored, selected) = {
        let state = context.state.lock().await;
        (state.restored_route.as_ref().map(|route| route.selection.clone()), state.model_override.clone())
    };
    let on_provider = |selection: &ModelSelectParams| selection.provider.eq_ignore_ascii_case(provider);
    if let Some(selection) = restored.filter(on_provider) {
        let auth = resolve_override_auth(context, &selection.provider, &selection.model, env_key).await;
        if let Some(route) = context.state.lock().await.restored_route.as_mut() {
            route.auth = auth;
        }
    }
    if let Some(selection) = selected.filter(on_provider) {
        let auth = resolve_override_auth(context, &selection.provider, &selection.model, env_key).await;
        context.state.lock().await.model_override_auth = Some(auth);
    }
    let boot = &context.startup.agent_config;
    if boot.provider.eq_ignore_ascii_case(provider) {
        let auth = resolve_override_auth(context, &boot.provider, &boot.model, env_key).await;
        context.state.lock().await.secret_store_auth = Some(StoredSecretAuth { provider: boot.provider.clone(), auth });
    }
}

/// Resolve credentials for a `config/select` provider/model without failing
/// the selection. Callers report the outcome through `authenticated` so the
/// desktop can guide recovery instead of disconnecting.
pub(super) async fn resolve_override_auth(
    context: &ServiceContext,
    provider: &str,
    model: &str,
    api_key_env: &str,
) -> OverrideAuth {
    let selection = vtcode_core::core::agent::config::RuntimeModelSelection {
        model: model.to_string(),
        provider: provider.to_string(),
        api_key_env: api_key_env.to_string(),
        model_source: vtcode_core::config::types::ModelSelectionSource::WorkspaceConfig,
    };
    match crate::startup::resolve_runtime_provider_auth(
        &context.live.get(),
        &context.workspace,
        &selection,
        false,
        None,
    )
    .await
    {
        Ok(api_key) => OverrideAuth { api_key, error: None },
        Err(error) => OverrideAuth {
            api_key: String::new(),
            error: Some(format!("{error:#}")),
        },
    }
}

/// The agent config new runtimes start with: the startup config with the
/// restored session route or `config/select` override applied.
pub(super) async fn active_agent_config(context: &ServiceContext) -> vtcode_core::config::types::AgentConfig {
    let state = context.state.lock().await;
    selected_agent_config(context, &state, state.restored_route.as_ref())
}

fn selected_agent_config(
    context: &ServiceContext,
    state: &ServerState,
    restored: Option<&RestoredRoute>,
) -> vtcode_core::config::types::AgentConfig {
    let mut config = context.startup.agent_config.clone();
    let selected = restored.map(|route| (&route.selection, Some(&route.auth))).or_else(|| {
        let selection = state.model_override.as_ref()?;
        Some((selection, state.model_override_auth.as_ref()))
    });
    if let Some((selection, auth)) = selected {
        config.api_key_env = route_api_key_env(context, &selection.provider);
        config.provider.clone_from(&selection.provider);
        config.model.clone_from(&selection.model);
        match auth {
            Some(auth) if auth.error.is_none() => config.api_key.clone_from(&auth.api_key),
            Some(_) => config.api_key.clear(),
            None => {}
        }
    } else if let Some(auth) = stored_secret_for(state, &config.provider) {
        // No override: a key saved in-app for the boot provider takes effect
        // for sessions started after the save, without a service restart.
        config.api_key.clone_from(&auth.api_key);
    }
    if let Some(effort) = state
        .session_options
        .reasoning_effort
        .as_deref()
        .and_then(vtcode_commons::reasoning::ReasoningEffortLevel::parse)
    {
        config.reasoning_effort = effort;
    }
    if let Some(effort) = restored.and_then(|route| route.reasoning_effort) {
        config.reasoning_effort = effort;
    }
    if let Some(theme) = state.theme_override.as_ref() {
        config.theme.clone_from(theme);
    }
    config
}

pub(super) async fn effective_speed_config(
    context: &ServiceContext,
    agent: &vtcode_core::config::types::AgentConfig,
) -> VTCodeConfig {
    let mut config = VTCodeConfig::clone(&context.live.get());
    let enabled = context
        .state
        .lock()
        .await
        .fast_mode_overrides
        .get(&agent.provider.to_ascii_lowercase())
        .copied();
    if let Some(enabled) = enabled
        && crate::agent::runloop::unified::fast_mode::supports_fast_mode(agent, &config)
    {
        if let Err(error) =
            crate::agent::runloop::unified::fast_mode::set_fast_mode_preference(agent, &mut config, enabled)
        {
            // The speed route only reaches here after `supports_fast_mode`
            // passed, so failure means an unexpected preference mismatch;
            // keep the session alive on the unmodified config.
            tracing::warn!(%error, "speed preference rejected; using previous fast-mode config");
        }
    }
    config
}

pub(super) async fn configuration_snapshot(
    context: &ServiceContext,
    agent: &vtcode_core::config::types::AgentConfig,
) -> Result<ConfigurationSnapshot> {
    // The desktop service boots without credentials so the app stays connected
    // while unauthenticated. Report the outcome honestly: override resolution
    // when one is active, otherwise an in-app boot-provider save when one
    // repaired it, else the boot auth error.
    // `vtcode login` only serves openai/openrouter/copilot/codex. Point every
    // other key-based provider at `vtcode secret add`, matching the CLI's own
    // missing-credential guidance, so desktop users are not sent to a command
    // that rejects their provider. Local providers need no credentials, so
    // they advertise no setup command at all.
    let provider = agent.provider.trim();
    let setup = if provider.is_empty() {
        "vtcode auth".to_string()
    } else if crate::cli::auth::supports_auth_provider(provider) {
        format!("vtcode login {provider}")
    } else {
        match SecretTarget::resolve_name(Some(&context.live.get()), provider, None) {
            Ok(target) if target.local => String::new(),
            _ => format!("vtcode secret add {provider}"),
        }
    };
    let secret_store = secret_store::snapshot_info(&context.live.get(), &agent.provider);
    let options = context.state.lock().await.session_options.clone();
    let authenticated = {
        let state = context.state.lock().await;
        let route_auth = state
            .restored_route
            .as_ref()
            .map(|route| &route.auth)
            .or(state.model_override_auth.as_ref())
            .or_else(|| stored_secret_for(&state, &agent.provider));
        match route_auth {
            Some(auth) => auth.error.is_none(),
            None => context.startup.provider_auth_error.is_none(),
        }
    };
    let speed_config = effective_speed_config(context, agent).await;
    let fast_mode_supported = crate::agent::runloop::unified::fast_mode::supports_fast_mode(agent, &speed_config);
    let fast_mode_enabled =
        fast_mode_supported && crate::agent::runloop::unified::fast_mode::fast_mode_selected(agent, &speed_config);
    let skip_confirmations = session_options::skip_confirmations(&options, context.startup.skip_confirmations);
    let modes = session_options::discover_modes(context.workspace.clone()).await?;
    let primary = vtcode_core::primary_agent::ActivePrimaryAgentState::from_specs_with_default(
        &modes,
        options.mode.as_deref().unwrap_or(&context.live.get().default_primary_agent),
    );
    Ok(ConfigurationSnapshot {
        bundled_skills_consent: bundled_skills_consent(&context.workspace),
        setup_completed: setup_completed(&context.workspace),
        workspace_trust: workspace_trust::snapshot(&context.workspace).await,
        session_options: Some(protocol::SessionOptionsSnapshot {
            permission_mode: if options.permission_mode == Some(protocol::PermissionMode::FullAccess) {
                protocol::PermissionMode::FullAccess
            } else if skip_confirmations {
                protocol::PermissionMode::AutoApproveCommands
            } else {
                protocol::PermissionMode::Ask
            },
            mode: primary.active().name().to_owned(),
            available_modes: modes
                .iter()
                .map(|spec| {
                    let agent = vtcode_core::primary_agent::ActivePrimaryAgent::from_spec(spec);
                    protocol::AgentModeInfo {
                        name: spec.name.clone(),
                        display_name: agent.display_name,
                        description: spec.description.chars().take(500).collect(),
                    }
                })
                .collect(),
            reasoning_effort: agent.reasoning_effort.as_str().into(),
            supported_efforts: session_options::supported_efforts(&context.live.get(), &agent.provider, &agent.model),
            speed: crate::agent::runloop::effective_speed_label(agent, &speed_config).map(str::to_owned),
            fast_mode_supported,
            fast_mode_enabled,
            fast_mode_label: if fast_mode_supported {
                crate::agent::runloop::unified::fast_mode::fast_mode_label(agent).map(str::to_owned)
            } else {
                None
            },
        }),
        provider: agent.provider.clone(),
        model: agent.model.clone(),
        authenticated,
        credential_setup_command: setup,
        secret_store,
        sandbox: Some(
            if options.permission_mode == Some(protocol::PermissionMode::FullAccess) {
                protocol::PermissionMode::FullAccess.label()
            } else if skip_confirmations {
                protocol::PermissionMode::AutoApproveCommands.label()
            } else {
                protocol::PermissionMode::Ask.label()
            }
            .to_string(),
        ),
        shared_ui: Some(shared_preferences::snapshot(
            &context.live.get().ui.keybindings,
            &agent.theme,
            context.live.get().ui.communication_style,
            context.live.get().ui.notifications.enabled,
        )),
        context_window: model_catalog_entry(&agent.provider, &agent.model).map(|entry| entry.context_window as u64),
    })
}

/// Cached updater status for the desktop client. Read-only: the startup
/// check only inspects the local update cache, so serving it performs no
/// network I/O and never blocks the request loop on GitHub.
pub(super) fn update_status_snapshot() -> Result<protocol::UpdateStatusSnapshot> {
    let current = env!("CARGO_PKG_VERSION");
    let updater = crate::updater::Updater::new(current)?;
    // The offer ignores the check interval, so an explicit check is visible
    // even when automatic checks are off; `check_due` still honours it.
    let offer = updater.cached_offer()?;
    let check_due = updater.startup_update_check()?.should_refresh;
    // The current-version accessor self-matches against the running version,
    // so it needs no extra pairing check.
    let (current_highlights, current_url) = match crate::updater::cached_current_release_highlights() {
        Some((version, items)) => (items, Some(crate::updater::Updater::release_url(&version))),
        None => (Vec::new(), None),
    };
    let current_release_seen = crate::updater::current_version_notes_seen();
    // Release notes are readable whether or not an update is being offered, but
    // `latest_version` must always name a release *newer* than the running one:
    // an equal or older cached release would make the reader claim backwards
    // ("latest known" pointing at the version you already run, or below it).
    // The client falls back to the running version's own notes then, which is
    // the honest label. `update_available` stays the separate offer gate, so a
    // dismissed update keeps its notes readable.
    let current_semver = semver::Version::parse(current).ok();
    let cached_release = crate::updater::cached_latest_release();
    let newer_cached_release = cached_release
        .as_ref()
        .filter(|(version, _)| current_semver.as_ref().is_some_and(|running| version > running));
    let update_available = offer.is_some();
    let (latest_version, release_url, release_highlights) = match offer {
        // An offered update wins the slot even when its notes are missing, so a
        // notes-less cache can never hide an update. Notes attach only when the
        // same release backed them (two cache reads, so a concurrent refresh
        // must not pair one release's version with another's changelog).
        Some(notice) => {
            let highlights = cached_release
                .as_ref()
                .filter(|(version, _)| *version == notice.latest_version)
                .map(|(_, items)| items.clone())
                .unwrap_or_default();
            let url = crate::updater::Updater::release_url(&notice.latest_version);
            (Some(notice.latest_version.to_string()), Some(url), highlights)
        }
        None => match newer_cached_release {
            Some((version, items)) => {
                let url = crate::updater::Updater::release_url(version);
                (Some(version.to_string()), Some(url), items.clone())
            }
            None => (None, None, Vec::new()),
        },
    };
    Ok(protocol::UpdateStatusSnapshot {
        current_version: current.to_string(),
        latest_version,
        update_available,
        release_url,
        release_highlights,
        current_release_highlights: current_highlights,
        current_release_url: current_url,
        current_release_seen,
        channel: Some(updater.config().channel.to_string()),
        check_due,
        install: install_state(),
    })
}

/// The selectable model catalog, mirroring the TUI picker's source.
pub(super) fn catalog_models(live: &LiveConfig, active_provider: &str, active_model: &str) -> Vec<ModelInfo> {
    let recommended_models = ModelId::fallback_models();
    // The CLI picker's rows and order. The desktop palette regroups by
    // provider and keeps this arrival order.
    let mut catalog: Vec<ModelInfo> = live
        .model_choices()
        .into_iter()
        .map(|choice| {
            let recommended_rank = choice
                .model
                .as_ref()
                .and_then(|model| recommended_models.iter().position(|recommended| recommended == model))
                .and_then(|rank| u8::try_from(rank).ok());
            let entry = model_catalog_entry(&choice.provider, &choice.id);
            ModelInfo {
                context_window: entry
                    .map(|entry| entry.context_window)
                    .or(choice.context_window)
                    .map(|tokens| tokens as u64),
                current: choice.provider == active_provider && choice.id == active_model,
                recommended_rank,
                capabilities: entry.map(|entry| ModelCapabilities {
                    reasoning: entry.reasoning,
                    vision: entry.vision,
                    tool_call: entry.tool_call,
                    structured_output: entry.structured_output,
                    is_pro: entry.is_pro,
                    input_modalities: entry.input_modalities.iter().map(|modality| (*modality).to_string()).collect(),
                }),
                display_name: choice.display_name,
                provider: choice.provider,
                id: choice.id,
            }
        })
        .collect();
    // External ACP presets ride the same catalog: the provider and model
    // fields both carry the preset id, and selecting a row restarts the
    // session on that preset. Deferred presets stay listed so their
    // unavailability is visible; starting one fails with its reason.
    for preset in external_preset_choices(&live.get().providers_whitelist) {
        let spec = PresetSpec::for_id(preset);
        let availability = match spec.status {
            PresetStatus::Supported => "external agent",
            PresetStatus::Deferred { .. } => "external agent, not available yet",
        };
        catalog.push(ModelInfo {
            provider: preset.as_str().to_string(),
            id: preset.as_str().to_string(),
            display_name: format!("{} ({availability})", spec.display_name),
            context_window: None,
            current: preset.as_str() == active_provider,
            recommended_rank: None,
            capabilities: None,
        });
    }
    catalog
}

/// `config/select` guard: a deferred external preset must not persist as
/// the provider, or every later start fails the same way. Supported presets
/// and native providers return `None`.
pub(super) fn deferred_external_preset_error(provider: &str) -> Option<String> {
    let preset = ExternalAcpPresetId::from_provider_id(provider)?;
    match PresetSpec::for_id(preset).status {
        PresetStatus::Supported => None,
        PresetStatus::Deferred { reason } => {
            Some(format!("The `{}` external agent is not available yet: {reason}.", preset.as_str()))
        }
    }
}

pub(super) fn sanitize_public_error(message: &str) -> String {
    let sanitized = vtcode_commons::sanitizer::sanitize_provider_diagnostic(message)
        .chars()
        .filter(|character| !character.is_control())
        .take(240)
        .collect::<String>();
    if sanitized.trim().is_empty() {
        "desktop service request failed".to_string()
    } else {
        sanitized
    }
}
