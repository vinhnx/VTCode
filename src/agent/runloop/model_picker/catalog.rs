//! Which providers and presets the workspace can select.

use vtcode_commons::provider::ExternalAcpPresetId;
use vtcode_config::VTCodeConfig;

use super::selection::{SelectionDetail, selections_from_custom_provider};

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

/// External ACP presets the workspace can select.
pub(crate) fn external_preset_choices(whitelist: &[String]) -> impl Iterator<Item = ExternalAcpPresetId> {
    ExternalAcpPresetId::ALL
        .into_iter()
        .filter(|preset| provider_allowed(whitelist, preset.as_str()))
}
