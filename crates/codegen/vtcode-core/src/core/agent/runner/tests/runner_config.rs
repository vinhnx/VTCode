#![allow(
    missing_docs,
    reason = "Intentional compatibility, platform, or test-only suppression."
)]

use super::*;

#[tokio::test]
async fn new_with_preloaded_config_uses_override_snapshot() {
    let temp = TempDir::new().expect("tempdir");
    fs::write(temp.path().join("vtcode.toml"), "[agent]\nprovider = \"openai\"\n").expect("workspace config");

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.provider = "anthropic".to_string();

    let runner = Box::pin(AgentRunner::new_with_bootstrap(
        AgentType::Single,
        ModelId::default(),
        "test-key".to_string(),
        temp.path().to_path_buf(),
        "thread-test".to_string(),
        RunnerSettings { reasoning_effort: None, verbosity: None },
        None,
        ThreadBootstrap::new(None),
        Some(vt_cfg),
    ))
    .await
    .expect("runner");

    assert_eq!(runner.core_agent_config().provider, "anthropic");
}

#[tokio::test]
async fn runtime_prompt_bundle_omits_catalog_metadata_when_shaping_enabled() {
    // Parity with the interactive runloop: shaped prompts keep the volatile
    // [Runtime Tool Catalog] version/epoch block out of the stable prefix.
    let temp = TempDir::new().expect("tempdir");
    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.provider = "openai".to_string();
    vt_cfg.prompt_cache.enabled = true;
    vt_cfg.prompt_cache.cache_friendly_prompt_shaping = true;

    let runner = Box::pin(AgentRunner::new_with_bootstrap(
        AgentType::Single,
        ModelId::default(),
        "test-key".to_string(),
        temp.path().to_path_buf(),
        "thread-shaped-bundle".to_string(),
        RunnerSettings { reasoning_effort: None, verbosity: None },
        None,
        ThreadBootstrap::new(None),
        Some(vt_cfg),
    ))
    .await
    .expect("runner");

    let bundle = runner.build_runtime_prompt_bundle(false).await.expect("bundle");
    assert!(
        !bundle.request_envelope.system_prompt().contains("[Runtime Tool Catalog]"),
        "shaped bundle must omit catalog metadata from the prefix"
    );
}

#[tokio::test]
async fn runtime_prompt_bundle_includes_catalog_metadata_when_shaping_disabled() {
    let temp = TempDir::new().expect("tempdir");
    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.provider = "openai".to_string();
    vt_cfg.prompt_cache.enabled = true;
    vt_cfg.prompt_cache.cache_friendly_prompt_shaping = false;

    let runner = Box::pin(AgentRunner::new_with_bootstrap(
        AgentType::Single,
        ModelId::default(),
        "test-key".to_string(),
        temp.path().to_path_buf(),
        "thread-unshaped-bundle".to_string(),
        RunnerSettings { reasoning_effort: None, verbosity: None },
        None,
        ThreadBootstrap::new(None),
        Some(vt_cfg),
    ))
    .await
    .expect("runner");

    let bundle = runner.build_runtime_prompt_bundle(false).await.expect("bundle");
    assert!(
        bundle.request_envelope.system_prompt().contains("[Runtime Tool Catalog]"),
        "unshaped bundle keeps catalog metadata for the alignment guard"
    );
}

#[tokio::test]
async fn core_agent_config_normalizes_api_key_env_and_checkpoint_dir() {
    let temp = TempDir::new().expect("tempdir");
    let absolute_checkpoint_dir = temp.path().join("snapshots-absolute");

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.provider = "minimax".to_string();
    vt_cfg.agent.api_key_env = crate::config::constants::defaults::DEFAULT_API_KEY_ENV.to_string();
    vt_cfg.agent.checkpointing.storage_dir = Some(absolute_checkpoint_dir.display().to_string());

    let runner = Box::pin(AgentRunner::new_with_bootstrap(
        AgentType::Single,
        ModelId::default(),
        "test-key".to_string(),
        temp.path().to_path_buf(),
        "thread-test-normalized-config".to_string(),
        RunnerSettings { reasoning_effort: None, verbosity: None },
        None,
        ThreadBootstrap::new(None),
        Some(vt_cfg),
    ))
    .await
    .expect("runner");

    let config = runner.core_agent_config();
    assert_eq!(config.api_key_env, "MINIMAX_API_KEY");
    assert_eq!(config.checkpointing_storage_dir, Some(absolute_checkpoint_dir));
}

#[tokio::test]
async fn runner_uses_configured_provider_for_huggingface_repo_models() {
    let temp = TempDir::new().expect("tempdir");

    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.provider = "huggingface".to_string();
    vt_cfg.agent.default_model = crate::config::constants::models::huggingface::ZAI_GLM_5_3_TOGETHER.to_string();

    let runner = Box::pin(AgentRunner::new_with_bootstrap(
        AgentType::Single,
        ModelId::HuggingFaceGlm53Together,
        "test-key".to_string(),
        temp.path().to_path_buf(),
        "thread-huggingface-provider".to_string(),
        RunnerSettings { reasoning_effort: None, verbosity: None },
        None,
        ThreadBootstrap::new(None),
        Some(vt_cfg),
    ))
    .await
    .expect("runner");

    assert_eq!(runner.provider_client.name(), "huggingface");
}

#[tokio::test]
async fn runner_creates_trajectory_log_eagerly_when_enabled() {
    let temp = TempDir::new().expect("tempdir");
    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.provider = "openai".to_string();

    let _runner = Box::pin(AgentRunner::new_with_bootstrap(
        AgentType::Single,
        ModelId::default(),
        "test-key".to_string(),
        temp.path().to_path_buf(),
        "thread-trajectory".to_string(),
        RunnerSettings { reasoning_effort: None, verbosity: None },
        None,
        ThreadBootstrap::new(None),
        Some(vt_cfg),
    ))
    .await
    .expect("runner");

    let trajectory = temp.path().join(".vtcode/logs/trajectory.jsonl");
    assert!(trajectory.is_file(), "trajectory log created eagerly: {trajectory:?}");
}

#[tokio::test]
async fn runner_skips_trajectory_log_when_disabled() {
    let temp = TempDir::new().expect("tempdir");
    let mut vt_cfg = VTCodeConfig::default();
    vt_cfg.agent.provider = "openai".to_string();
    vt_cfg.telemetry.trajectory_enabled = false;

    let _runner = Box::pin(AgentRunner::new_with_bootstrap(
        AgentType::Single,
        ModelId::default(),
        "test-key".to_string(),
        temp.path().to_path_buf(),
        "thread-trajectory-off".to_string(),
        RunnerSettings { reasoning_effort: None, verbosity: None },
        None,
        ThreadBootstrap::new(None),
        Some(vt_cfg),
    ))
    .await
    .expect("runner");

    let trajectory = temp.path().join(".vtcode/logs/trajectory.jsonl");
    assert!(!trajectory.exists(), "disabled trajectory logger creates no file");
}
