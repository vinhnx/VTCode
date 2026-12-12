use super::*;
use vtcode_config::types::ReasoningEffortLevel;

fn runtime_config() -> AgentConfig {
    AgentConfig {
        model: "gpt-6.3-astra".to_string(),
        api_key: "fixture-key".to_string(),
        provider: "openai".to_string(),
        api_key_env: "OPENAI_API_KEY".to_string(),
        workspace: std::env::temp_dir(),
        verbose: false,
        quiet: false,
        theme: vtcode_tui_runtime::ui::theme::DEFAULT_THEME_ID.to_string(),
        reasoning_effort: ReasoningEffortLevel::High,
        ui_surface: vtcode_core::config::types::UiSurfacePreference::default(),
        prompt_cache: vtcode_core::config::core::PromptCachingConfig::default(),
        model_source: vtcode_core::config::types::ModelSelectionSource::WorkspaceConfig,
        custom_api_keys: std::collections::BTreeMap::new(),
        checkpointing_enabled: false,
        checkpointing_storage_dir: None,
        checkpointing_max_snapshots: 1,
        checkpointing_max_age_days: None,
        max_conversation_turns: 1000,
        model_behavior: None,
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    manager: ConfigManager,
    config: AgentConfig,
    cfg: Option<VTCodeConfig>,
}

fn setup(model: &str, provider: &str, effort: ReasoningEffortLevel) -> Fixture {
    let dir = tempfile::tempdir().expect("workspace");
    let mut cfg = VTCodeConfig::default();
    cfg.agent.reasoning_effort = effort;
    let path = dir.path().join("vtcode.toml");
    ConfigManager::save_config_to_path(&path, &cfg).expect("write config");
    let manager = ConfigManager::load_from_file(&path).expect("load config");
    let mut config = runtime_config();
    config.provider = provider.to_string();
    config.model = model.to_string();
    config.workspace = dir.path().to_path_buf();
    Fixture { _dir: dir, manager, config, cfg: Some(cfg) }
}

#[test]
fn persistent_on_persists_and_off_restores_preset_default() {
    let Fixture { _dir, mut manager, config, mut cfg } = setup("gpt-6.3-astra", "openai", ReasoningEffortLevel::High);

    let enabled = apply_persistent_mode(&config, &mut cfg, &mut manager, Some(true)).expect("enable");
    assert_eq!(enabled, ReasoningEffortLevel::Persistent);
    assert_eq!(cfg.as_ref().unwrap().agent.reasoning_effort, ReasoningEffortLevel::Persistent);
    assert_eq!(manager.config().agent.reasoning_effort, ReasoningEffortLevel::Persistent);

    // Bare toggle flips off and restores the GPT-6.3 Astra preset default (High).
    let disabled = apply_persistent_mode(&config, &mut cfg, &mut manager, None).expect("toggle off");
    assert_eq!(disabled, ReasoningEffortLevel::High);
    assert_eq!(cfg.as_ref().unwrap().agent.reasoning_effort, ReasoningEffortLevel::High);
    assert_eq!(manager.config().agent.reasoning_effort, ReasoningEffortLevel::High);

    // Idempotent off keeps High.
    let again = apply_persistent_mode(&config, &mut cfg, &mut manager, Some(false)).expect("off again");
    assert_eq!(again, ReasoningEffortLevel::High);
}

#[test]
fn persistent_on_rejects_unsupported_models_and_providers_without_saving() {
    for (provider, model) in [
        ("openai", "gpt-6.2-astra"),
        ("openai", "gpt-6.1-sol"),
        ("anthropic", "claude-opus-5-5"),
    ] {
        let Fixture { _dir, mut manager, config, mut cfg } = setup(model, provider, ReasoningEffortLevel::Medium);
        let error = apply_persistent_mode(&config, &mut cfg, &mut manager, Some(true))
            .expect_err("unsupported route must reject persistent on");
        assert!(error.to_string().contains("/persistent"), "{provider}/{model}: {error:#}");
        assert_eq!(cfg.as_ref().unwrap().agent.reasoning_effort, ReasoningEffortLevel::Medium);
        assert_eq!(manager.config().agent.reasoning_effort, ReasoningEffortLevel::Medium);
    }
}

#[test]
fn persistent_off_is_allowed_on_unsupported_routes() {
    let Fixture { _dir, mut manager, config, mut cfg } =
        setup("gpt-6.2-astra", "openai", ReasoningEffortLevel::Persistent);
    let effort = apply_persistent_mode(&config, &mut cfg, &mut manager, Some(false)).expect("off");
    assert_eq!(effort, ReasoningEffortLevel::High);
    assert_eq!(manager.config().agent.reasoning_effort, ReasoningEffortLevel::High);
}
