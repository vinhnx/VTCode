use crate::agent::resume_route::{ResumeRoute, SessionRuntimeKind, restore_resume_route};
use anyhow::{Context, Result};
use std::path::PathBuf;
use vtcode_core::config::constants::defaults;
use vtcode_core::config::loader::{ConfigManager, VTCodeConfig};
use vtcode_core::config::types::AgentConfig as CoreAgentConfig;
use vtcode_core::core::interfaces::session::PlanningEntrySource;
use vtcode_core::core::interfaces::{SessionRuntime, SessionRuntimeParams};
use vtcode_core::core::threads::{
    ArchivedSessionIntent, ThreadBootstrap, loaded_skills_from_session_listing, messages_from_session_listing,
};
use vtcode_core::llm::provider::Message as ProviderMessage;
use vtcode_core::utils::session_archive::SessionArchiveMetadata;
use vtcode_core::utils::session_archive::{SessionContinuationMetadata, SessionListing, SessionSnapshot};

#[derive(Clone, Debug)]
pub(crate) struct SessionContinuation {
    listing: SessionListing,
    bootstrap: ThreadBootstrap,
    history: Vec<ProviderMessage>,
    loaded_skills: Vec<String>,
    intent: ArchivedSessionIntent,
    thread_label: String,
    root_thread: bool,
    vt_cfg_override: Option<VTCodeConfig>,
}

impl SessionContinuation {
    pub(crate) fn listing(&self) -> &SessionListing {
        &self.listing
    }

    pub(crate) fn identifier(&self) -> String {
        self.listing.identifier()
    }

    pub(crate) fn snapshot(&self) -> &SessionSnapshot {
        &self.listing.snapshot
    }

    pub(crate) fn path(&self) -> &PathBuf {
        &self.listing.path
    }

    pub(crate) fn is_fork(&self) -> bool {
        matches!(self.intent, ArchivedSessionIntent::ForkNewArchive { .. })
    }

    pub(crate) fn intent(&self) -> &ArchivedSessionIntent {
        &self.intent
    }

    pub(crate) fn bootstrap(&self) -> &ThreadBootstrap {
        &self.bootstrap
    }

    pub(crate) fn custom_suffix(&self) -> Option<&str> {
        match &self.intent {
            ArchivedSessionIntent::ForkNewArchive { custom_suffix, .. } => custom_suffix.as_deref(),
            ArchivedSessionIntent::ResumeInPlace => None,
        }
    }

    pub(crate) fn summarize_fork(&self) -> bool {
        match &self.intent {
            ArchivedSessionIntent::ForkNewArchive { summarize, .. } => *summarize,
            ArchivedSessionIntent::ResumeInPlace => false,
        }
    }

    pub(crate) fn history(&self) -> &[ProviderMessage] {
        &self.history
    }

    pub(crate) fn loaded_skills(&self) -> &[String] {
        &self.loaded_skills
    }

    pub(crate) fn message_count(&self) -> usize {
        self.history.len()
    }

    pub(crate) fn thread_label(&self) -> &str {
        &self.thread_label
    }

    pub(crate) fn is_root_thread(&self) -> bool {
        self.root_thread
    }

    pub(crate) fn vt_cfg_override(&self) -> Option<&VTCodeConfig> {
        self.vt_cfg_override.as_ref()
    }

    pub(crate) fn budget_limit_continuation(&self) -> Option<&SessionContinuationMetadata> {
        self.snapshot().metadata.budget_limit_continuation()
    }

    pub(crate) fn from_listing(listing: &SessionListing, intent: ArchivedSessionIntent) -> Self {
        Self {
            listing: listing.clone(),
            bootstrap: ThreadBootstrap::from_listing(listing.clone()),
            history: messages_from_session_listing(listing),
            loaded_skills: loaded_skills_from_session_listing(listing),
            intent,
            thread_label: "main".to_string(),
            root_thread: true,
            vt_cfg_override: None,
        }
    }
}

pub(crate) type ResumeSession = SessionContinuation;

pub(crate) async fn load_resume_session(
    identifier: &str,
    intent: ArchivedSessionIntent,
) -> Result<Option<SessionContinuation>> {
    let Some(listing) = vtcode_core::utils::session_archive::find_session_by_identifier(identifier).await? else {
        return Ok(None);
    };
    Ok(Some(SessionContinuation::from_listing(&listing, intent)))
}

#[cfg_attr(feature = "profiling", hotpath::measure)]
pub(crate) async fn run_single_agent_loop(
    config: &CoreAgentConfig,
    initial_vt_cfg: Option<VTCodeConfig>,
    skip_confirmations: bool,
    full_auto: bool,
    primary_agent_explicitly_configured: bool,
    planning_entry_source: PlanningEntrySource,
    resume: Option<SessionContinuation>,
) -> Result<()> {
    // The terminal palette probe was started during bootstrap. Do not await
    // it here: a silent terminal can hold the 50 ms probe timeout on the
    // critical path. `initialize_session_ui` awaits it immediately before
    // crossterm raw mode so the probe's RawModeGuard restore still cannot
    // race terminal setup.

    let mut runtime_cfg = config.clone();
    let mut vt_cfg = load_session_vt_config(initial_vt_cfg, &runtime_cfg, resume.as_ref());
    if let Some(resume_session) = resume.as_ref() {
        restore_cli_resume_route(&mut runtime_cfg, vt_cfg.as_ref(), &resume_session.snapshot().metadata).await?;
    }
    apply_runtime_overrides(vt_cfg.as_mut(), &runtime_cfg);

    let runtime = match SessionRuntimeKind::for_provider(&runtime_cfg.provider) {
        SessionRuntimeKind::ExternalAcp(preset) => {
            EitherRuntime::ExternalAcp(crate::external_acp::ExternalAcpSessionRuntime::new(preset))
        }
        SessionRuntimeKind::Codex => EitherRuntime::Codex(crate::codex_app_server::CodexSessionRuntime),
        SessionRuntimeKind::Unified => EitherRuntime::Unified(crate::agent::runloop::unified::UnifiedSessionRuntime),
    };
    if !matches!(runtime, EitherRuntime::Unified(_)) {
        // These runtimes can print and read plain lines before any TUI starts.
        // Until the probe is done it holds raw mode and would swallow keys.
        crate::agent::probe::finish_terminal_palette_probe().await;
    }
    let mut steering_receiver = None;
    let params = SessionRuntimeParams::new(
        &runtime_cfg,
        vt_cfg,
        skip_confirmations,
        full_auto,
        primary_agent_explicitly_configured,
        planning_entry_source,
        resume,
        &mut steering_receiver,
    );
    runtime.run_session(params).await
}

enum EitherRuntime {
    Unified(crate::agent::runloop::unified::UnifiedSessionRuntime),
    Codex(crate::codex_app_server::CodexSessionRuntime),
    ExternalAcp(crate::external_acp::ExternalAcpSessionRuntime),
}

impl EitherRuntime {
    async fn run_session(self, params: SessionRuntimeParams<'_, ResumeSession>) -> Result<()> {
        match self {
            Self::Unified(runtime) => runtime.run_session(params).await,
            Self::Codex(runtime) => runtime.run_session(params).await,
            Self::ExternalAcp(runtime) => runtime.run_session(params).await,
        }
    }
}

fn load_session_vt_config(
    initial_vt_cfg: Option<VTCodeConfig>,
    runtime_cfg: &CoreAgentConfig,
    resume: Option<&SessionContinuation>,
) -> Option<VTCodeConfig> {
    resume
        .and_then(|session| session.vt_cfg_override().cloned())
        .or(initial_vt_cfg)
        .or_else(|| {
            ConfigManager::load_from_workspace(&runtime_cfg.workspace)
                .ok()
                .map(|manager| manager.config().clone())
        })
}

/// Restore an archived session's route for a CLI entry point, where the
/// process has not started a session yet and can stop on a missing credential.
pub(crate) async fn restore_cli_resume_route(
    runtime_cfg: &mut CoreAgentConfig,
    vt_cfg: Option<&VTCodeConfig>,
    metadata: &SessionArchiveMetadata,
) -> Result<()> {
    let default_cfg;
    let vt_cfg = match vt_cfg {
        Some(vt_cfg) => vt_cfg,
        None => {
            default_cfg = VTCodeConfig::default();
            &default_cfg
        }
    };
    let route = restore_resume_route(runtime_cfg, vt_cfg, metadata, |_| true)
        .await
        .with_context(|| {
            format!(
                "The saved session used {}/{}. Add its credential, or pass --model to continue with another model",
                metadata.provider, metadata.model
            )
        })?;
    if let ResumeRoute::Unavailable(reason) = route {
        eprintln!(
            "Continuing with {}/{} instead of the saved session's model: {reason}.",
            runtime_cfg.provider, runtime_cfg.model
        );
    }
    Ok(())
}

pub(crate) fn apply_runtime_overrides(vt_cfg: Option<&mut VTCodeConfig>, runtime_cfg: &CoreAgentConfig) {
    if let Some(cfg) = vt_cfg {
        cfg.agent.provider = runtime_cfg.provider.clone();
        cfg.agent.reasoning_effort = runtime_cfg.reasoning_effort;
        cfg.agent.theme = runtime_cfg.theme.clone();

        if runtime_cfg.model_source.overrides_workspace_config() {
            cfg.agent.default_model = runtime_cfg.model.clone();
        }
    }
}

/// Apply only the runtime identity overrides that must remain stable while a
/// session is alive. User-editable appearance, reasoning, and other safe
/// settings remain sourced from the freshly loaded configuration so they can
/// take effect without restarting the process.
pub(crate) fn apply_live_reload_overrides(vt_cfg: Option<&mut VTCodeConfig>, runtime_cfg: &CoreAgentConfig) {
    if let Some(cfg) = vt_cfg {
        cfg.agent.provider = runtime_cfg.provider.clone();
        if runtime_cfg.model_source.overrides_workspace_config() {
            cfg.agent.default_model = runtime_cfg.model.clone();
        }
        // An unset theme reads as the compiled default, which must not replace
        // the one startup fitted to the terminal.
        if cfg.agent.theme == defaults::DEFAULT_THEME
            && !runtime_cfg.theme.is_empty()
            && runtime_cfg.theme != cfg.agent.theme
            && !crate::startup::explicitly_recorded(&runtime_cfg.workspace, "agent.theme")
        {
            cfg.agent.theme.clone_from(&runtime_cfg.theme);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use vtcode_core::config::core::PromptCachingConfig;
    use vtcode_core::config::models::Provider;
    use vtcode_core::config::types::{ModelSelectionSource, ReasoningEffortLevel, UiSurfacePreference};
    use vtcode_core::core::agent::snapshots::{
        DEFAULT_CHECKPOINTS_ENABLED, DEFAULT_MAX_AGE_DAYS, DEFAULT_MAX_SNAPSHOTS,
    };

    #[test]
    fn cli_model_override_updates_default_model() {
        const OVERRIDE_MODEL: &str = "override-model";

        let mut vt_cfg = VTCodeConfig::default();
        vt_cfg.agent.default_model = "config-model".to_string();

        // Cache the current directory to avoid repeated calls
        let current_dir = std::env::current_dir().unwrap();
        let runtime_cfg = CoreAgentConfig {
            model: OVERRIDE_MODEL.to_string(),
            api_key: String::new(),
            provider: "cli-provider".to_string(),
            api_key_env: Provider::Gemini.default_api_key_env().to_string(),
            workspace: current_dir.clone(),
            verbose: false,
            quiet: false,
            theme: String::new(),
            reasoning_effort: ReasoningEffortLevel::default(),
            ui_surface: UiSurfacePreference::default(),
            prompt_cache: PromptCachingConfig::default(),
            model_source: ModelSelectionSource::CliOverride,
            custom_api_keys: BTreeMap::new(),
            checkpointing_enabled: DEFAULT_CHECKPOINTS_ENABLED,
            checkpointing_storage_dir: None,
            checkpointing_max_snapshots: DEFAULT_MAX_SNAPSHOTS,
            checkpointing_max_age_days: Some(DEFAULT_MAX_AGE_DAYS),
            max_conversation_turns: 1000,
            model_behavior: None,
        };

        apply_runtime_overrides(Some(&mut vt_cfg), &runtime_cfg);

        assert_eq!(vt_cfg.agent.default_model, OVERRIDE_MODEL);
        assert_eq!(vt_cfg.agent.provider, "cli-provider");
    }

    #[test]
    fn live_reload_preserves_session_identity_but_keeps_safe_settings() {
        let mut vt_cfg = VTCodeConfig::default();
        vt_cfg.agent.provider = "file-provider".to_string();
        vt_cfg.agent.default_model = "file-model".to_string();
        vt_cfg.agent.theme = "file-theme".to_string();
        vt_cfg.agent.reasoning_effort = ReasoningEffortLevel::High;

        let current_dir = std::env::current_dir().unwrap();
        let runtime_cfg = CoreAgentConfig {
            model: "session-model".to_string(),
            api_key: String::new(),
            provider: "session-provider".to_string(),
            api_key_env: Provider::Gemini.default_api_key_env().to_string(),
            workspace: current_dir,
            verbose: false,
            quiet: false,
            theme: "session-theme".to_string(),
            reasoning_effort: ReasoningEffortLevel::Low,
            ui_surface: UiSurfacePreference::default(),
            prompt_cache: PromptCachingConfig::default(),
            model_source: ModelSelectionSource::CliOverride,
            custom_api_keys: BTreeMap::new(),
            checkpointing_enabled: DEFAULT_CHECKPOINTS_ENABLED,
            checkpointing_storage_dir: None,
            checkpointing_max_snapshots: DEFAULT_MAX_SNAPSHOTS,
            checkpointing_max_age_days: Some(DEFAULT_MAX_AGE_DAYS),
            max_conversation_turns: 1000,
            model_behavior: None,
        };

        apply_live_reload_overrides(Some(&mut vt_cfg), &runtime_cfg);

        assert_eq!(vt_cfg.agent.provider, "session-provider");
        assert_eq!(vt_cfg.agent.default_model, "session-model");
        assert_eq!(vt_cfg.agent.theme, "file-theme");
        assert_eq!(vt_cfg.agent.reasoning_effort, ReasoningEffortLevel::High);
    }

    #[test]
    fn live_reload_keeps_the_fitted_theme_until_one_is_recorded() {
        let workspace = tempfile::tempdir().expect("workspace");
        let user = tempfile::tempdir().expect("user config");
        let env = vtcode_commons::env_lock::lock();
        let previous = std::env::var_os("VTCODE_CONFIG");
        env.set_var("VTCODE_CONFIG", user.path());
        let theme_after_reload = || {
            let runtime_cfg = CoreAgentConfig {
                model: "session-model".to_string(),
                api_key: String::new(),
                provider: "session-provider".to_string(),
                api_key_env: Provider::Gemini.default_api_key_env().to_string(),
                workspace: workspace.path().to_path_buf(),
                verbose: false,
                quiet: false,
                theme: "vitesse-light".to_string(),
                reasoning_effort: ReasoningEffortLevel::default(),
                ui_surface: UiSurfacePreference::default(),
                prompt_cache: PromptCachingConfig::default(),
                model_source: ModelSelectionSource::WorkspaceConfig,
                custom_api_keys: BTreeMap::new(),
                checkpointing_enabled: DEFAULT_CHECKPOINTS_ENABLED,
                checkpointing_storage_dir: None,
                checkpointing_max_snapshots: DEFAULT_MAX_SNAPSHOTS,
                checkpointing_max_age_days: Some(DEFAULT_MAX_AGE_DAYS),
                max_conversation_turns: 1000,
                model_behavior: None,
            };
            let mut reloaded = VTCodeConfig::default();
            apply_live_reload_overrides(Some(&mut reloaded), &runtime_cfg);
            reloaded.agent.theme
        };
        let unset = theme_after_reload();
        std::fs::write(workspace.path().join("vtcode.toml"), "[agent]\ntheme = \"noir\"\n").expect("config");
        ConfigManager::invalidate_workspace_cache(workspace.path());
        let recorded = theme_after_reload();
        env.restore_var("VTCODE_CONFIG", previous);

        assert_eq!(unset, "vitesse-light");
        assert_eq!(recorded, "noir");
    }

    #[test]
    fn workspace_config_preserves_default_model() {
        let mut vt_cfg = VTCodeConfig::default();
        vt_cfg.agent.default_model = "config-model".to_string();

        // Cache the current directory to avoid repeated calls
        let current_dir = std::env::current_dir().unwrap();
        let runtime_cfg = CoreAgentConfig {
            model: "config-standard".to_string(),
            api_key: String::new(),
            provider: "config-provider".to_string(),
            api_key_env: Provider::Gemini.default_api_key_env().to_string(),
            workspace: current_dir.clone(),
            verbose: false,
            quiet: false,
            theme: String::new(),
            reasoning_effort: ReasoningEffortLevel::default(),
            ui_surface: UiSurfacePreference::default(),
            prompt_cache: PromptCachingConfig::default(),
            model_source: ModelSelectionSource::WorkspaceConfig,
            custom_api_keys: BTreeMap::new(),
            checkpointing_enabled: DEFAULT_CHECKPOINTS_ENABLED,
            checkpointing_storage_dir: None,
            checkpointing_max_snapshots: DEFAULT_MAX_SNAPSHOTS,
            checkpointing_max_age_days: Some(DEFAULT_MAX_AGE_DAYS),
            max_conversation_turns: 1000,
            model_behavior: None,
        };

        apply_runtime_overrides(Some(&mut vt_cfg), &runtime_cfg);

        assert_eq!(vt_cfg.agent.default_model, "config-model");
        assert_eq!(vt_cfg.agent.provider, "config-provider");
    }

    #[test]
    fn initial_session_config_is_preserved() {
        let mut initial_vt_cfg = VTCodeConfig::default();
        initial_vt_cfg.agent.default_model = "startup-model".to_string();
        initial_vt_cfg.agent.provider = "startup-provider".to_string();

        let current_dir = std::env::current_dir().unwrap();
        let runtime_cfg = CoreAgentConfig {
            model: "startup-model".to_string(),
            api_key: String::new(),
            provider: "startup-provider".to_string(),
            api_key_env: Provider::Gemini.default_api_key_env().to_string(),
            workspace: current_dir,
            verbose: false,
            quiet: false,
            theme: String::new(),
            reasoning_effort: ReasoningEffortLevel::default(),
            ui_surface: UiSurfacePreference::default(),
            prompt_cache: PromptCachingConfig::default(),
            model_source: ModelSelectionSource::WorkspaceConfig,
            custom_api_keys: BTreeMap::new(),
            checkpointing_enabled: DEFAULT_CHECKPOINTS_ENABLED,
            checkpointing_storage_dir: None,
            checkpointing_max_snapshots: DEFAULT_MAX_SNAPSHOTS,
            checkpointing_max_age_days: Some(DEFAULT_MAX_AGE_DAYS),
            max_conversation_turns: 1000,
            model_behavior: None,
        };

        let mut prepared = load_session_vt_config(Some(initial_vt_cfg), &runtime_cfg, None);
        apply_runtime_overrides(prepared.as_mut(), &runtime_cfg);
        let prepared = prepared.expect("startup config should be preserved");

        assert_eq!(prepared.agent.default_model, "startup-model");
        assert_eq!(prepared.agent.provider, "startup-provider");
    }
}
