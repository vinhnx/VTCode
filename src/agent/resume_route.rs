//! Which runtime and model route a session runs on, for every shell.
//!
//! `vtcode resume`, `vtcode exec resume`, the in-chat `/resume`, and the
//! desktop service all restore an archived session's route through
//! [`restore_resume_route`]. Callers differ only in how they report the
//! outcome.

use anyhow::Result;
use std::str::FromStr;
use vtcode_commons::provider::{ExternalAcpPresetId, is_harness_route};
use vtcode_core::config::ReasoningEffortLevel;
use vtcode_core::config::loader::VTCodeConfig;
use vtcode_core::config::models::Provider;
use vtcode_core::config::types::{AgentConfig as CoreAgentConfig, ModelSelectionSource};
use vtcode_core::core::agent::config::{RuntimeModelSelection, runtime_api_key_env};
use vtcode_core::utils::session_archive::SessionArchiveMetadata;

/// The session loop that drives a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionRuntimeKind {
    Unified,
    Codex,
    ExternalAcp(ExternalAcpPresetId),
}

impl SessionRuntimeKind {
    pub(crate) fn for_provider(provider: &str) -> Self {
        if let Some(preset) = ExternalAcpPresetId::from_provider_id(provider) {
            Self::ExternalAcp(preset)
        } else if provider.eq_ignore_ascii_case(crate::codex_app_server::CODEX_PROVIDER) {
            Self::Codex
        } else {
            Self::Unified
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ResumeRoute {
    /// An explicit `--model` won, or the archive records no model.
    Unchanged,
    Restored,
    /// The archived route cannot run here; the current route is kept.
    Unavailable(String),
}

/// Continue an archived session on the model, provider, and effort it last
/// used, with credentials resolved for that provider.
///
/// An error means the route was restored but has no usable credential. The
/// previous provider's key is cleared first, so it can never be sent to the
/// restored provider.
pub(crate) async fn restore_resume_route(
    runtime_cfg: &mut CoreAgentConfig,
    vt_cfg: &VTCodeConfig,
    metadata: &SessionArchiveMetadata,
    can_run: impl Fn(SessionRuntimeKind) -> bool,
) -> Result<ResumeRoute> {
    let mut restored = runtime_cfg.clone();
    if !apply_persisted_resume_metadata(&mut restored, metadata) {
        return Ok(ResumeRoute::Unchanged);
    }
    let provider = restored.provider.as_str();
    let known = is_harness_route(provider)
        || vt_cfg.custom_provider(provider).is_some()
        || Provider::from_str(provider).is_ok();
    if !known {
        return Ok(ResumeRoute::Unavailable(format!("provider `{provider}` is not configured")));
    }
    if !can_run(SessionRuntimeKind::for_provider(provider)) {
        return Ok(ResumeRoute::Unavailable(format!("provider `{provider}` cannot run in this session")));
    }

    if !restored.provider.eq_ignore_ascii_case(&runtime_cfg.provider) {
        restored.api_key.clear();
        restored.api_key_env = runtime_api_key_env(vt_cfg, &restored.provider);
    }
    *runtime_cfg = restored;
    if runtime_cfg.api_key.is_empty() {
        let selection = RuntimeModelSelection {
            model: runtime_cfg.model.clone(),
            provider: runtime_cfg.provider.clone(),
            api_key_env: runtime_cfg.api_key_env.clone(),
            model_source: runtime_cfg.model_source,
        };
        runtime_cfg.api_key =
            crate::startup::resolve_runtime_provider_auth(vt_cfg, &runtime_cfg.workspace, &selection, false, None)
                .await?;
    }
    Ok(ResumeRoute::Restored)
}

/// Copy the archived route onto `runtime_cfg`. Returns `false` when an
/// explicit model selection wins or the archive records no model.
fn apply_persisted_resume_metadata(runtime_cfg: &mut CoreAgentConfig, metadata: &SessionArchiveMetadata) -> bool {
    let persisted_model = metadata.model.trim();
    if runtime_cfg.model_source == ModelSelectionSource::CliOverride || persisted_model.is_empty() {
        return false;
    }

    runtime_cfg.model = persisted_model.to_owned();
    if !metadata.provider.trim().is_empty() {
        runtime_cfg.provider = metadata.provider.trim().to_owned();
    }
    if let Some(reasoning_effort) = ReasoningEffortLevel::parse(&metadata.reasoning_effort) {
        runtime_cfg.reasoning_effort = reasoning_effort;
    }
    runtime_cfg.model_source = ModelSelectionSource::ResumedSession;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use vtcode_core::config::core::PromptCachingConfig;
    use vtcode_core::config::types::UiSurfacePreference;

    fn runtime_config(model_source: ModelSelectionSource) -> CoreAgentConfig {
        CoreAgentConfig {
            model: "boot-model".to_string(),
            api_key: "boot-provider-key".to_string(),
            provider: "gemini".to_string(),
            api_key_env: "GEMINI_API_KEY".to_string(),
            workspace: std::env::temp_dir(),
            verbose: false,
            quiet: false,
            theme: String::new(),
            reasoning_effort: ReasoningEffortLevel::Low,
            ui_surface: UiSurfacePreference::default(),
            prompt_cache: PromptCachingConfig::default(),
            model_source,
            custom_api_keys: BTreeMap::new(),
            checkpointing_enabled: false,
            checkpointing_storage_dir: None,
            checkpointing_max_snapshots: 1,
            checkpointing_max_age_days: None,
            max_conversation_turns: 1000,
            model_behavior: None,
        }
    }

    fn metadata(provider: &str, model: &str) -> SessionArchiveMetadata {
        SessionArchiveMetadata::new("workspace", "/tmp/workspace", model, provider, "theme", "high")
    }

    #[tokio::test]
    async fn restores_the_archived_route_without_the_previous_providers_key() {
        let mut config = runtime_config(ModelSelectionSource::WorkspaceConfig);
        let route =
            restore_resume_route(&mut config, &VTCodeConfig::default(), &metadata("ollama", "local-model"), |_| true)
                .await
                .expect("local providers need no credential");

        assert_eq!(route, ResumeRoute::Restored);
        assert_eq!((config.provider.as_str(), config.model.as_str()), ("ollama", "local-model"));
        assert_eq!(config.reasoning_effort, ReasoningEffortLevel::High);
        assert_eq!(config.model_source, ModelSelectionSource::ResumedSession);
        assert!(config.api_key.is_empty(), "the boot provider's key must not follow the session");
        assert_ne!(config.api_key_env, "GEMINI_API_KEY");
    }

    #[tokio::test]
    async fn same_provider_keeps_its_key_and_a_later_resume_still_applies() {
        let mut config = runtime_config(ModelSelectionSource::WorkspaceConfig);
        let vt_cfg = VTCodeConfig::default();
        restore_resume_route(&mut config, &vt_cfg, &metadata("gemini", "first"), |_| true)
            .await
            .expect("first resume");
        assert_eq!(config.api_key, "boot-provider-key");
        restore_resume_route(&mut config, &vt_cfg, &metadata("gemini", "second"), |_| true)
            .await
            .expect("second resume");
        assert_eq!(config.model, "second", "an earlier resume is not an explicit --model");
    }

    #[tokio::test]
    async fn explicit_model_selection_wins() {
        let mut config = runtime_config(ModelSelectionSource::CliOverride);
        let route =
            restore_resume_route(&mut config, &VTCodeConfig::default(), &metadata("ollama", "archived"), |_| true)
                .await
                .expect("no resolution runs");
        assert_eq!(route, ResumeRoute::Unchanged);
        assert_eq!((config.provider.as_str(), config.model.as_str()), ("gemini", "boot-model"));
        assert_eq!(config.reasoning_effort, ReasoningEffortLevel::Low);
        assert_eq!(config.api_key, "boot-provider-key");
    }

    #[tokio::test]
    async fn unavailable_routes_keep_the_current_one() {
        for (provider, can_run_codex) in [("removed-custom-provider", true), ("codex", false)] {
            let mut config = runtime_config(ModelSelectionSource::WorkspaceConfig);
            let route =
                restore_resume_route(&mut config, &VTCodeConfig::default(), &metadata(provider, "archived"), |kind| {
                    can_run_codex || kind != SessionRuntimeKind::Codex
                })
                .await
                .expect("fallback is not an error");
            assert!(matches!(route, ResumeRoute::Unavailable(reason) if reason.contains(provider)));
            assert_eq!((config.provider.as_str(), config.model.as_str()), ("gemini", "boot-model"));
            assert_eq!(config.api_key, "boot-provider-key");
        }
    }

    #[test]
    fn runtime_kind_follows_the_provider() {
        assert_eq!(SessionRuntimeKind::for_provider("Codex"), SessionRuntimeKind::Codex);
        assert_eq!(SessionRuntimeKind::for_provider("openai"), SessionRuntimeKind::Unified);
        assert!(matches!(SessionRuntimeKind::for_provider("codex-acp"), SessionRuntimeKind::ExternalAcp(_)));
    }
}
