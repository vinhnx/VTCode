//! Model choices and selection rules for shells that draw their own picker.
//!
//! The interactive picker and the desktop service read the same rows and turn
//! a choice into the same [`ModelSelectionResult`], so a provider override, a
//! whitelist or a custom provider means the same thing in both.

use std::path::Path;
use std::str::FromStr;

use anyhow::Result;
use vtcode_commons::provider::ExternalAcpPresetId;
use vtcode_config::VTCodeConfig;
use vtcode_config::models::{ProviderModelSupport, model_catalog_entry};
use vtcode_core::config::models::{ModelId, Provider};
use vtcode_core::config::types::ReasoningEffortLevel;

use super::options::build_filtered_options;
use super::selection::{
    SelectionDetail, effort_levels_for_route, external_preset_result, select_model, selections_from_custom_provider,
};
use super::{DynamicModelRegistry, ModelSelectionResult};

/// One selectable native, custom-provider or discovered model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelChoice {
    pub(crate) provider: String,
    pub(crate) id: String,
    pub(crate) display_name: String,
    pub(crate) context_window: Option<usize>,
    /// Set for built-in models only.
    pub(crate) model: Option<ModelId>,
}

impl From<&SelectionDetail> for ModelChoice {
    fn from(detail: &SelectionDetail) -> Self {
        Self {
            provider: detail.provider_key.clone(),
            id: detail.model_id.clone(),
            display_name: detail.model_display.clone(),
            context_window: detail.context_window,
            model: None,
        }
    }
}

/// Whether `providers_whitelist` allows a provider. An empty list allows all.
pub(super) fn provider_allowed(whitelist: &[String], provider: &str) -> bool {
    whitelist.is_empty() || whitelist.iter().any(|allowed| allowed.eq_ignore_ascii_case(provider))
}

/// Models of the configured custom providers.
pub(super) fn custom_provider_selections(config: Option<&VTCodeConfig>) -> Vec<SelectionDetail> {
    config.map_or_else(Vec::new, |cfg| {
        cfg.custom_providers
            .iter()
            .filter(|provider| provider_allowed(&cfg.providers_whitelist, &provider.name))
            .flat_map(selections_from_custom_provider)
            .collect()
    })
}

/// Models the workspace can select: built-in ones in newest-first order,
/// custom providers, then models discovered on running servers.
pub(crate) fn model_choices(config: &VTCodeConfig, discovered: Option<&DynamicModelRegistry>) -> Vec<ModelChoice> {
    let options = build_filtered_options(Some(config));
    let mut choices = options
        .iter()
        .map(|option| ModelChoice {
            provider: option.provider.as_ref().to_owned(),
            id: option.id.clone(),
            display_name: option.display.clone(),
            context_window: None,
            model: Some(option.model.clone()),
        })
        .collect::<Vec<_>>();
    choices.extend(custom_provider_selections(Some(config)).iter().map(ModelChoice::from));
    choices.extend(
        discovered
            .map_or(&[][..], |registry| registry.entries.as_slice())
            .iter()
            .filter(|detail| provider_allowed(&config.providers_whitelist, &detail.provider_key))
            .map(ModelChoice::from),
    );
    choices
}

/// External ACP presets the workspace can select.
pub(crate) fn external_preset_choices(whitelist: &[String]) -> impl Iterator<Item = ExternalAcpPresetId> {
    ExternalAcpPresetId::ALL
        .into_iter()
        .filter(|preset| provider_allowed(whitelist, preset.as_str()))
}

/// The models the last discovery saved, from the CLI or another service. It
/// asks no server, so a first catalog can include them.
pub(crate) async fn cached_models(config: &VTCodeConfig) -> DynamicModelRegistry {
    DynamicModelRegistry::cached(&build_filtered_options(Some(config)), Some(config)).await
}

/// Query running servers for their models. This performs network I/O and may
/// start the Copilot CLI, so callers must not hold up user input on it.
pub(crate) async fn discover_models(config: &VTCodeConfig, workspace: &Path) -> DynamicModelRegistry {
    let options = build_filtered_options(Some(config));
    DynamicModelRegistry::load(&options, Some(workspace), Some(config)).await
}

/// Effort levels the route accepts, lowest first.
pub(crate) fn supported_reasoning_efforts(
    config: &VTCodeConfig,
    provider: &str,
    model: &str,
) -> Vec<ReasoningEffortLevel> {
    if let Ok(provider) = Provider::from_str(provider) {
        let efforts = model_catalog_entry(provider.as_ref(), model)
            .map_or_else(|| provider.supported_reasoning_efforts(model), |entry| entry.reasoning_efforts);
        return if efforts.is_empty() {
            Vec::new()
        } else {
            effort_levels_for_route(Some(provider), model, true)
        };
    }
    let supported = config
        .custom_provider(provider)
        .and_then(|custom| custom.resolved_profile(model).supports_reasoning_effort)
        .unwrap_or(false);
    if supported {
        effort_levels_for_route(None, model, true)
    } else {
        Vec::new()
    }
}

/// Turn a provider and model pair into the result the picker would save.
/// Preferences the caller does not ask about keep their saved values.
pub(crate) fn resolve_model_choice(
    config: &VTCodeConfig,
    provider: &str,
    model: &str,
    current_reasoning: ReasoningEffortLevel,
) -> Result<ModelSelectionResult> {
    if let Some(preset) = ExternalAcpPresetId::from_provider_id(provider) {
        return Ok(external_preset_result(preset, current_reasoning));
    }
    let options = build_filtered_options(Some(config));
    let detail = select_model(&options, provider, model, Some(config))?;
    let reasoning = detail.effective_reasoning(current_reasoning);
    Ok(ModelSelectionResult {
        reasoning_changed: reasoning != current_reasoning,
        reasoning,
        service_tier: config.provider.openai.service_tier,
        service_tier_changed: false,
        anthropic_speed: None,
        decisions_probe: None,
        decisions_probe_changed: false,
        api_key: None,
        credential_source: None,
        mimo_auth_method: config.provider.mimo_auth_method,
        provider: detail.provider_key,
        provider_label: detail.provider_label,
        provider_enum: detail.provider_enum,
        model: detail.model_id,
        model_display: detail.model_display,
        known_model: detail.known_model,
        context_window: detail.context_window,
        reasoning_supported: detail.reasoning_supported,
        service_tier_supported: detail.service_tier_supported,
        env_key: detail.env_key,
        requires_api_key: detail.requires_api_key,
    })
}
