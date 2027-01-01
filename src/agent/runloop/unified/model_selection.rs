use anyhow::{Context, Result, anyhow};
use std::path::Path;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::models::Provider;
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::copilot::{CopilotAuthStatusKind, probe_auth_status};
use vtcode_core::llm::factory::{ProviderConfig, create_provider_with_config};
use vtcode_core::llm::provider::LLMProvider;
use vtcode_core::llm::reasoning_effort::ReasoningEffortMapper;
use vtcode_core::llm::rig_adapter::reasoning_parameters;
use vtcode_tui_runtime::utils::ansi::{AnsiRenderer, MessageStyle};
use vtcode_ui::tui::app::{InlineHandle, InlineHeaderContext};

use crate::agent::runloop::unified::model_switch_compaction::{ModelRouteSwitch, apply_model_switch_compaction};

use crate::agent::runloop::model_picker::{
    ModelPickerProgress, ModelPickerStart, ModelPickerState, ModelSelectionResult,
};
use crate::agent::runloop::unified::turn::Session;

// Re-exported so call sites can keep importing `ModelSwitchCompactionTargets`
// from this module even though its definition lives in `model_switch_compaction`.
pub(crate) use crate::agent::runloop::unified::model_switch_compaction::ModelSwitchCompactionTargets;
use crate::agent::runloop::welcome::SessionBootstrap;

use crate::agent::runloop::ui::build_inline_header_context;

fn service_tier_message_label(service_tier: Option<vtcode_config::OpenAIServiceTier>) -> &'static str {
    match service_tier {
        Some(vtcode_config::OpenAIServiceTier::Flex) => "flex",
        Some(vtcode_config::OpenAIServiceTier::Priority) => "priority",
        Some(vtcode_config::OpenAIServiceTier::Ultrafast) => "ultrafast",
        None => "project default",
    }
}

/// What applying a picked model reads and changes.
pub(crate) struct ModelSwitch<'a> {
    pub renderer: &'a mut AnsiRenderer,
    pub handle: &'a InlineHandle,
    pub header_context: &'a mut InlineHeaderContext,
    pub config: &'a mut CoreAgentConfig,
    pub vt_cfg: &'a mut Option<VTCodeConfig>,
    pub provider_client: &'a mut Box<dyn LLMProvider>,
    pub session_bootstrap: &'a SessionBootstrap,
    pub compaction: ModelSwitchCompactionTargets<'a>,
}

/// Open the model picker, or report that it is open already.
pub(crate) async fn open_model_picker(s: &mut Session<'_>) -> Result<()> {
    if s.model_picker_state.is_some() {
        return s.renderer.line(
            MessageStyle::Error,
            "A model picker session is already active. Complete or type 'cancel' to exit it before starting another.",
        );
    }
    let settings = s.vt_cfg.as_ref();
    let started = ModelPickerState::new(
        &mut s.renderer,
        settings.cloned(),
        settings.map_or(s.config.reasoning_effort, |cfg| cfg.agent.reasoning_effort),
        settings.and_then(|cfg| cfg.provider.openai.service_tier),
        Some(s.config.workspace.clone()),
        s.config.provider.clone(),
        s.config.model.clone(),
    )
    .await;
    match started {
        Ok(ModelPickerStart::InProgress(picker)) => s.model_picker_state = Some(picker),
        Ok(ModelPickerStart::Completed { state, selection }) => apply_picked_model(s, &state, selection).await?,
        Ok(ModelPickerStart::Exit) => {}
        Err(err) => s
            .renderer
            .line(MessageStyle::Error, &format!("Failed to start model picker: {err}"))?,
    }
    Ok(())
}

/// Act on what an answer did to the open model picker.
pub(crate) async fn advance_model_picker(s: &mut Session<'_>, progress: ModelPickerProgress) -> Result<()> {
    match progress {
        ModelPickerProgress::InProgress => {}
        ModelPickerProgress::NeedsRefresh => {
            if let Some(picker) = s.model_picker_state.as_mut() {
                picker.refresh_dynamic_models(&mut s.renderer).await?;
            }
        }
        ModelPickerProgress::Cancelled => s.model_picker_state = None,
        ModelPickerProgress::ExternalPreset(preset) => {
            if let Some(picker) = s.model_picker_state.take()
                && let Err(err) = picker.persist_external_preset(preset).await
            {
                s.renderer
                    .line(MessageStyle::Error, &format!("Could not save the external agent selection: {err}"))?;
            }
        }
        ModelPickerProgress::Completed(selection) => {
            if let Some(picker) = s.model_picker_state.take() {
                apply_picked_model(s, &picker, selection).await?;
            }
        }
    }
    Ok(())
}

/// Switch the session to the picked model. A failure keeps the old model and is
/// only reported.
async fn apply_picked_model(
    s: &mut Session<'_>,
    picker: &ModelPickerState,
    selection: ModelSelectionResult,
) -> Result<()> {
    let recovery = (!selection.env_key.is_empty()).then(|| {
        format!(
            "Recovery: set {} in your shell environment, or run `/secret add {}` in a session to store it securely.",
            selection.env_key, selection.provider,
        )
    });
    let session_id = s.harness_session_id();
    let switch = ModelSwitch {
        renderer: &mut s.renderer,
        handle: &s.handle,
        header_context: &mut s.header_context,
        config: s.config,
        vt_cfg: s.vt_cfg,
        provider_client: &mut s.provider_client,
        session_bootstrap: &s.session_bootstrap,
        compaction: ModelSwitchCompactionTargets {
            history: s.runtime.state.messages_mut(),
            session_stats: &mut s.session_stats,
            context_manager: &mut s.context_manager,
            session_id: &session_id,
            thread_id: &s.turn_run_id.0,
            lifecycle_hooks: s.lifecycle_hooks.as_ref(),
            harness_emitter: s.harness_emitter.as_ref(),
        },
    };
    if let Err(err) = finalize_model_selection(switch, picker, selection).await {
        s.renderer
            .line(MessageStyle::Error, &format!("Failed to apply model selection: {err}"))?;
        if let Some(recovery) = recovery {
            s.renderer.line(MessageStyle::Info, &recovery)?;
        }
    }
    Ok(())
}

pub(crate) async fn finalize_model_selection(
    switch: ModelSwitch<'_>,
    picker: &ModelPickerState,
    mut selection: ModelSelectionResult,
) -> Result<()> {
    let ModelSwitch {
        renderer,
        handle,
        header_context,
        config,
        vt_cfg,
        provider_client,
        session_bootstrap,
        mut compaction,
    } = switch;
    // Captured before `compaction` is moved into the compaction request below
    // (Phase E4): whether a request was already dispatched this session, used
    // to decide if a later reasoning-effort change invalidates a live cache.
    let had_prior_request = compaction.session_stats.has_sent_request();
    let prev_provider = config.provider.clone();
    let prev_model = config.model.clone();
    let workspace = config.workspace.clone();
    let auth_cfg = vt_cfg.as_ref().cloned().unwrap_or_default();
    selection.validate_speed(&auth_cfg)?;
    let api_key = resolve_runtime_api_key(&workspace, Some(&auth_cfg), &selection).await?;
    let custom_provider_enabled = auth_cfg.custom_provider(&selection.provider).is_some();
    let client_installed = selection.provider_enum.is_some() || custom_provider_enabled;
    let provider_name = selection.provider.clone();

    let (new_client, rig_payload, reasoning_adjustment) = if client_installed {
        let new_client = create_provider_with_config(
            &provider_name,
            selected_provider_config(&selection, &auth_cfg, config, &api_key),
        )
        .context("Failed to initialize provider for the selected model")?;
        let mapping = match ReasoningEffortMapper::resolve(
            new_client.as_ref(),
            &selection.model,
            selection.reasoning,
            auth_cfg.agent.allow_reasoning_effort_downgrade,
        ) {
            Ok(mapping) => mapping,
            Err(_) => {
                // Best-effort for any effort the new model does not support,
                // inherited or explicitly picked in the picker: a stored
                // `medium` must not block switching to routes like
                // `merge-gateway/zai/glm-5.3-flash` (`low/high/max`) or
                // `moonshot/kimi-k3`, and an unsupported inherited effort
                // must fall back to the model's highest supported effort
                // (nearest-lower mapping) instead of failing the switch.
                let requested = selection.reasoning;
                let supported = new_client.supported_reasoning_efforts(&selection.model);
                match best_effort_reasoning(requested, supported) {
                    Some(effective) => {
                        selection.reasoning = effective;
                        vtcode_core::llm::reasoning_effort::ReasoningEffortMapping { requested, effective }
                    }
                    None => {
                        selection.reasoning = vtcode_core::config::types::ReasoningEffortLevel::None;
                        vtcode_core::llm::reasoning_effort::ReasoningEffortMapping {
                            requested,
                            effective: selection.reasoning,
                        }
                    }
                }
            }
        };
        let rig_payload = selection
            .provider_enum
            .filter(|_| selection.reasoning != vtcode_core::config::types::ReasoningEffortLevel::None)
            .map(|provider| {
                let supported_efforts = new_client.supported_reasoning_efforts(&selection.model);
                reasoning_parameters(provider, &selection.model, mapping.effective, supported_efforts)
                    .map(|payload| payload.map(|value| value.to_string()))
            })
            .transpose()?
            .flatten();
        let reasoning_adjustment = mapping.degraded().then(|| {
            format!(
                "Requested reasoning effort `{}` was downgraded to `{}` for {} / {}.",
                mapping.requested, mapping.effective, provider_name, selection.model
            )
        });
        (Some(new_client), rig_payload, reasoning_adjustment)
    } else {
        // No client installed for the new route, so there is no provider
        // capability list to map against. Fall back to the catalog's
        // supported efforts so an unsupported inherited effort never
        // persists into the saved config for the new model.
        if selection.reasoning != vtcode_core::config::types::ReasoningEffortLevel::None {
            let supported = vtcode_config::models::model_catalog_entry(&provider_name, &selection.model)
                .map(|entry| {
                    entry
                        .reasoning_efforts
                        .iter()
                        .map(|effort| (*effort).to_owned())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let supported_refs: Vec<&str> = supported.iter().map(String::as_str).collect();
            if let Some(effective) = best_effort_reasoning(selection.reasoning, &supported_refs) {
                selection.reasoning = effective;
            }
        }
        (None, None, None)
    };

    // Persist to disk only after provider creation succeeds, so a failure
    // cannot leave vtcode.toml with a partially-updated provider config.
    let updated_cfg = match picker.persist_selection(&workspace, &selection).await {
        Ok(cfg) => cfg,
        Err(err) => {
            renderer.line(MessageStyle::Error, &format!("Could not save model selection: {err:#}"))?;
            return Err(err);
        }
    };
    *vt_cfg = Some(updated_cfg);

    if let Some(new_client) = new_client {
        *provider_client = vtcode_core::llm::provider::ContextWindowProvider::wrap(
            new_client,
            &selection.model,
            selection.context_window,
        );
    } else {
        renderer.line(
            MessageStyle::Info,
            "Saved selection, but custom providers require manual configuration before taking effect.",
        )?;
    }
    config.provider = provider_name;

    config.model = selection.model.clone();
    config.api_key = api_key;
    config.reasoning_effort = selection.reasoning;
    config.api_key_env = selection.env_key.clone();
    sync_runtime_custom_api_key(config, &selection);

    if let Some(reasoning_adjustment) = reasoning_adjustment {
        renderer.line(MessageStyle::Info, &reasoning_adjustment)?;
    }

    if let Some(payload) = rig_payload {
        renderer.line(MessageStyle::Info, &format!("Rig reasoning configuration prepared: {payload}"))?;
    }

    let reasoning_label = selection.reasoning.as_str().to_string();
    let next_header_context = build_inline_header_context(
        config,
        vt_cfg.as_ref(),
        session_bootstrap,
        runtime_provider_label(&selection),
        selection.model.clone(),
        provider_client.effective_context_size(&selection.model),
        reasoning_label.clone(),
    )
    .await?;
    header_context.clone_from(&next_header_context);
    handle.set_header_context(next_header_context);

    let mut parts = vec![format!("{}/{}", selection.provider, selection.model)];
    if selection.reasoning_supported {
        parts.push(format!("reasoning {}", selection.reasoning));
    }
    if selection.service_tier_supported {
        parts.push(format!("tier {}", service_tier_message_label(selection.service_tier)));
    }
    if selection.model_display != selection.model {
        parts.push(selection.model_display.clone());
    }
    renderer.line(MessageStyle::Info, &format!("Model: {}", parts.join(" · ")))?;

    apply_model_switch_compaction(
        renderer,
        handle,
        ModelRouteSwitch {
            prev_provider,
            prev_model,
            new_provider: selection.provider.clone(),
            new_model: selection.model.clone(),
        },
        client_installed,
        provider_client.as_ref(),
        &config.workspace,
        vt_cfg.as_ref(),
        &mut compaction,
    )
    .await?;

    if !selection.known_model {
        renderer.line(
            MessageStyle::Info,
            "The selected model is not part of VT Code's curated list; capabilities may vary.",
        )?;
    }

    if selection.reasoning_supported {
        let message = if selection.reasoning_changed {
            format!("Reasoning effort updated to '{}'.", selection.reasoning)
        } else {
            format!("Reasoning effort remains '{}'.", selection.reasoning)
        };
        renderer.line(MessageStyle::Info, &message)?;

        if selection.reasoning_changed
            && had_prior_request
            && vt_cfg
                .as_ref()
                .is_some_and(|cfg| cfg.prompt_cache.is_provider_enabled(&config.provider))
        {
            renderer.line(
                MessageStyle::Info,
                "This changes the request prefix, so the provider prompt cache will be invalidated; the next request re-pays full input cost.",
            )?;
        }
    }

    if selection.service_tier_supported {
        let message = if selection.service_tier_changed {
            format!("Service tier updated to '{}'.", service_tier_message_label(selection.service_tier))
        } else {
            format!("Service tier remains '{}'.", service_tier_message_label(selection.service_tier))
        };
        renderer.line(MessageStyle::Info, &message)?;
    }

    if selection.decisions_probe_changed {
        renderer.line(
            MessageStyle::Info,
            "Decisions probe enabled (permissions.auto.use_decisions_probe). See docs/guides/decisions-probe.md.",
        )?;
    }

    if selection.provider_enum == Some(Provider::Copilot) {
        renderer.line(MessageStyle::Info, "Using GitHub Copilot managed authentication.")?;
    } else if selection.provider_enum == Some(Provider::MiMo) {
        if let Some(method) = selection.mimo_auth_method {
            renderer.line(MessageStyle::Info, &format!("Using MiMo {} authentication.", method.label()))?;
        }
    } else if selection.api_key.is_some() && selection.credential_source.is_none() {
        renderer.line(
            MessageStyle::Info,
            &format!(
                "API key saved to secure storage. The key will not be written to {} or vtcode.toml.",
                selection.env_key,
            ),
        )?;
    } else if selection.credential_source == Some(vtcode_config::api_keys::CredentialSource::SecureStorage) {
        renderer.line(MessageStyle::Info, "Using API key from secure storage.")?;
    } else if selection.credential_source == Some(vtcode_config::api_keys::CredentialSource::Workspace) {
        renderer.line(
            MessageStyle::Info,
            &format!("Using workspace environment variable {} for authentication.", selection.env_key),
        )?;
    } else if selection.requires_api_key {
        renderer.line(
            MessageStyle::Info,
            &format!("Using environment variable {} for authentication.", selection.env_key),
        )?;
    }

    // Includes an explicit same-model selection. Configuration changes and
    // failed selection attempts never create this acceptance proof.
    compaction.session_stats.record_accepted_model_selection();
    Ok(())
}

async fn resolve_runtime_api_key(
    workspace: &Path,
    vt_cfg: Option<&VTCodeConfig>,
    selection: &ModelSelectionResult,
) -> Result<String> {
    if selection.credential_source.is_none()
        && let Some(key) = selection.api_key.as_ref()
    {
        tracing::debug!(
            "resolve_runtime_api_key: using pending_api_key from selection result for provider '{}'",
            selection.provider
        );
        return Ok(key.clone());
    }

    if selection.provider_enum == Some(Provider::Copilot) {
        let Some(cfg) = vt_cfg else {
            return Err(anyhow!("GitHub Copilot configuration is unavailable. Run `vtcode login copilot`."));
        };
        let status = probe_auth_status(&cfg.auth.copilot, Some(workspace)).await;
        return match status.kind {
            CopilotAuthStatusKind::Authenticated => Ok(String::new()),
            CopilotAuthStatusKind::Unauthenticated | CopilotAuthStatusKind::AuthFlowFailed => {
                Err(anyhow!(status.message.unwrap_or_else(|| {
                    "GitHub Copilot is not authenticated. Run `vtcode login copilot`."
                        .to_string()
                })))
            }
            CopilotAuthStatusKind::ServerUnavailable => Err(anyhow!(
                status.message.unwrap_or_else(|| {
                    "GitHub Copilot CLI is unavailable. Install `copilot`, set `VTCODE_COPILOT_COMMAND`, or configure `[auth.copilot].command`."
                        .to_string()
                })
            )),
        };
    }

    if selection.provider_enum.is_none()
        && let Some(cp) = vt_cfg.and_then(|cfg| cfg.custom_provider(&selection.provider))
        && cp.uses_command_auth()
    {
        return Ok(String::new());
    }

    // A provider without a built-in enum must come from the loaded custom
    // provider configuration. Do not probe secure storage for an arbitrary
    // unconfigured name; report the actionable key hint instead.
    if selection.provider_enum.is_none() && vt_cfg.and_then(|cfg| cfg.custom_provider(&selection.provider)).is_none() {
        if selection.requires_api_key {
            return Err(anyhow!(
                "API key not found for provider '{}'. Set {} or enter a key to continue.",
                selection.provider,
                selection.env_key
            ));
        }
        return Ok(String::new());
    }

    let storage_mode = vt_cfg.map(|cfg| cfg.agent.credential_storage_mode).unwrap_or_default();
    let resolved = vtcode_config::api_keys::resolve_credential_with_mode(
        &selection.provider,
        &selection.env_key,
        Some(workspace),
        storage_mode,
    )?;

    if let Some(credential) = resolved
        && let Some(secret) = credential.secret
    {
        tracing::debug!(
            "resolve_runtime_api_key: resolved credential for provider '{}' from {:?} (len={})",
            selection.provider,
            credential.source,
            secret.len()
        );
        return Ok(secret);
    }

    if selection.requires_api_key {
        return Err(anyhow!(
            "API key not found for provider '{}'. Set {} or enter a key to continue.",
            selection.provider,
            selection.env_key
        ));
    }

    Ok(String::new())
}

/// Provider client configuration for a model picked mid-session. It carries
/// the same workspace provider sections as the startup client
/// (`session_setup::create_provider_client`), with the picker's OpenAI service
/// tier and Anthropic speed applied on top.
fn selected_provider_config(
    selection: &ModelSelectionResult,
    auth_cfg: &VTCodeConfig,
    config: &CoreAgentConfig,
    api_key: &str,
) -> ProviderConfig {
    let mut openai = auth_cfg.provider.openai.clone();
    if selection.service_tier_supported {
        openai.service_tier = selection.service_tier;
    }
    let mut anthropic = auth_cfg.provider.anthropic.clone();
    if let Some(speed) = selection.anthropic_speed {
        anthropic.speed = Some(speed);
    }
    ProviderConfig {
        api_key: Some(api_key.to_string()),
        model: Some(selection.model.clone()),
        prompt_cache: Some(config.prompt_cache.clone()),
        openai: Some(openai),
        anthropic: Some(anthropic),
        model_behavior: config.model_behavior.clone(),
        workspace_root: Some(config.workspace.clone()),
        ..Default::default()
    }
    .with_settings(&selection.provider, auth_cfg)
}

#[cfg(test)]
fn read_workspace_api_key(workspace: &Path, env_key: &str) -> Result<Option<String>> {
    vtcode_config::read_workspace_env_value(workspace, env_key)
        .with_context(|| format!("Failed to read environment variable {env_key}"))
}

fn sync_runtime_custom_api_key(config: &mut CoreAgentConfig, selection: &ModelSelectionResult) {
    if selection.api_key.is_some()
        && let Ok(Some(metadata_key)) =
            vtcode_config::api_keys::credential_metadata_key(&selection.provider, &selection.env_key)
    {
        config.custom_api_keys.insert(metadata_key, String::new());
        return;
    }

    config.custom_api_keys.remove(&selection.provider);
    if let Ok(Some(metadata_key)) =
        vtcode_config::api_keys::credential_metadata_key(&selection.provider, &selection.env_key)
    {
        config.custom_api_keys.remove(&metadata_key);
    }
}

fn runtime_provider_label(selection: &ModelSelectionResult) -> String {
    if selection.provider_enum == Some(Provider::MiMo) {
        if let Some(method) = selection.mimo_auth_method {
            format!("{} ({})", "Xiaomi MiMo", method.label())
        } else {
            selection.provider_label.clone()
        }
    } else {
        selection.provider_label.clone()
    }
}

fn effort_order(level: vtcode_core::config::types::ReasoningEffortLevel) -> Option<usize> {
    // Derive the rung from the canonical parseable-level order in
    // `vtcode-commons` (none, minimal, low, medium, high, xhigh, max,
    // persistent) so a new rung cannot drift between the two lists.
    // Persistent is a mode, not an ordered rung: it is only ever kept
    // verbatim (supported check above), never mapped to or from.
    use vtcode_core::config::types::ReasoningEffortLevel as L;
    let name = level.as_str();
    let levels = vtcode_commons::reasoning::constants::PARSEABLE_LEVELS;
    let position = levels.iter().position(|candidate| *candidate == name)?;
    // `none` is index 0 in the canonical list; ordered rungs start at 1.
    let rung = position.checked_sub(1)?;
    // Persistent is the last parseable level and is a mode, not a rung.
    if name == L::Persistent.as_str() {
        return None;
    }
    Some(rung)
}

/// Ordered reasoning rungs (excluding the `none`/`persistent` modes),
/// derived from the canonical parseable-level list in `vtcode-commons`.
fn ordered_efforts() -> Vec<vtcode_core::config::types::ReasoningEffortLevel> {
    use vtcode_core::config::types::ReasoningEffortLevel as L;
    vtcode_commons::reasoning::constants::PARSEABLE_LEVELS
        .iter()
        .skip(1)
        .take_while(|name| **name != L::Persistent.as_str())
        .filter_map(|name| L::parse(name))
        .collect()
}

pub(crate) fn best_effort_reasoning(
    requested: vtcode_core::config::types::ReasoningEffortLevel,
    supported: &[&str],
) -> Option<vtcode_core::config::types::ReasoningEffortLevel> {
    use vtcode_core::config::types::ReasoningEffortLevel as L;
    if requested == L::None || supported.contains(&requested.as_str()) {
        return Some(requested);
    }
    let ordered = ordered_efforts();
    let requested_pos = effort_order(requested)?;
    // Prefer nearest lower (downgrade preserves cost/latency expectations),
    // else nearest higher (e.g. inherited `minimal` on a `low/high/max` route).
    if let Some(lower) = ordered[..requested_pos]
        .iter()
        .rev()
        .find(|level| supported.contains(&level.as_str()))
    {
        return Some(*lower);
    }
    if let Some(higher) = ordered
        .iter()
        .skip(requested_pos + 1)
        .find(|level| supported.contains(&level.as_str()))
    {
        return Some(*higher);
    }
    // Supported list may use only a subset; fall back to first parseable entry.
    if let Some(first) = supported.iter().filter_map(|value| L::parse(value)).next() {
        return Some(first);
    }
    None
}

/// Highest supported reasoning effort for a route, used as the default when
/// a previously selected effort is not supported by the newly selected model.
/// `None` and `Persistent` are modes, not ordered rungs, so they never win.
pub(crate) fn highest_supported_reasoning(
    supported: &[vtcode_core::config::types::ReasoningEffortLevel],
) -> Option<vtcode_core::config::types::ReasoningEffortLevel> {
    ordered_efforts().iter().rev().find(|level| supported.contains(level)).copied()
}

#[cfg(test)]
mod tests;
