use super::*;
use serial_test::serial;
use std::fs;
use tempfile::TempDir;

fn create_test_models_db() -> TempDir {
    let dir = TempDir::new().unwrap();
    let models_json = r#"{
  "google": {
"id": "google",
"default_model": "gemini-3-flash-preview",
"models": {
  "gemini-3-flash-preview": {
    "context": 1048576
  }
}
  },
  "openai": {
"id": "openai",
"default_model": "gpt-5",
"models": {
  "gpt-5": {
    "context": 128000
  }
}
  }
}"#;
    fs::write(dir.path().join("models.json"), models_json).unwrap();
    dir
}

#[test]
fn loads_models_database() {
    let dir = create_test_models_db();
    let db = ModelsDatabase::from_file(&dir.path().join("models.json")).unwrap();

    assert!(db.model_exists("google", "gemini-3-flash-preview"));
    assert!(db.model_exists("openai", "gpt-5"));
    assert!(!db.model_exists("google", "nonexistent"));
}

#[test]
fn gets_context_window() {
    let dir = create_test_models_db();
    let db = ModelsDatabase::from_file(&dir.path().join("models.json")).unwrap();

    assert_eq!(db.get_context_window("google", "gemini-3-flash-preview"), Some(1048576));
    assert_eq!(db.get_context_window("openai", "gpt-5"), Some(128000));
    assert_eq!(db.get_context_window("google", "nonexistent"), None);
}

#[test]
fn validates_model_exists() {
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    config.agent.provider = "google".to_owned();
    config.agent.default_model = "gemini-3-flash-preview".to_owned();

    let result = validator.validate(&config).unwrap();
    // Model exists, so there should be no model-specific lookup error.
    assert!(
        !result
            .errors
            .iter()
            .any(|e| { e.contains("Model 'gemini-3-flash-preview' not found for provider 'google'") })
    );
}

#[test]
fn custom_provider_skips_builtin_model_catalog_checks() {
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    config.agent.provider = "mycorp".to_owned();
    config.agent.default_model = "totally-custom-model".to_owned();
    config.custom_providers.push(vtcode_config::core::CustomProviderConfig {
        name: "mycorp".to_string(),
        display_name: "MyCorporateName".to_string(),
        base_url: "https://llm.example/v1".to_string(),
        context_window: None,
        api_key_env: "MYCORP_API_KEY".to_string(),
        auth: None,
        model: "totally-custom-model".to_string(),
        models: Vec::new(),
        ..vtcode_config::core::CustomProviderConfig::default()
    });

    let result = validator.validate(&config).unwrap();

    assert!(result.errors.is_empty());
}

#[test]
fn harness_routes_skip_builtin_model_and_api_key_checks() {
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let presets = vtcode_commons::provider::ExternalAcpPresetId::ALL.map(|preset| preset.as_str());
    for provider in std::iter::once("codex").chain(presets) {
        let mut config = VTCodeConfig::default();
        config.agent.provider = provider.to_owned();
        config.agent.default_model = "managed-by-the-harness".to_owned();

        let result = validator.validate(&config).unwrap();
        assert!(result.errors.is_empty(), "{provider}: {:?}", result.errors);
        validator.quick_validate(&config).unwrap();
    }
}

#[test]
fn copilot_managed_auth_model_accepts_live_raw_ids() {
    assert!(is_managed_auth_model(Some(Provider::Copilot), "gpt-5-codex"));
    assert!(!is_managed_auth_model(Some(Provider::Copilot), "   "));
}

#[test]
fn detects_missing_model() {
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    config.agent.provider = "google".to_owned();
    config.agent.default_model = "nonexistent-model".to_owned();

    let result = validator.validate(&config).unwrap();
    assert!(result.errors.iter().any(|e| e.contains("not found")));
}

#[test]
fn detects_context_window_exceeded() {
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    config.agent.provider = "google".to_owned();
    config.agent.default_model = "gemini-3-flash-preview".to_owned();
    config.context.max_context_tokens = 2000000; // Exceeds 1048576 limit

    let result = validator.validate(&config).unwrap();
    assert!(result.warnings.iter().any(|w| w.contains("exceeds")));
}

#[test]
fn retention_warning_for_non_responses_model() {
    let mut cfg = VTCodeConfig::default();
    cfg.prompt_cache.providers.openai.prompt_cache_retention = Some(PromptCacheRetention::H24);
    let msg = check_prompt_cache_retention_compat(&cfg, "gpt-oss-20b", "openai");
    assert!(msg.is_some());
}

#[test]
fn retention_ok_for_responses_model() {
    let mut cfg = VTCodeConfig::default();
    cfg.prompt_cache.providers.openai.prompt_cache_retention = Some(PromptCacheRetention::H24);
    let msg = check_prompt_cache_retention_compat(&cfg, crate::config::constants::models::openai::GPT_5_6, "openai");
    assert!(msg.is_none());
}

#[test]
fn retention_ok_for_gpt_alias() {
    let mut cfg = VTCodeConfig::default();
    cfg.prompt_cache.providers.openai.prompt_cache_retention = Some(PromptCacheRetention::H24);
    let msg = check_prompt_cache_retention_compat(&cfg, crate::config::constants::models::openai::GPT, "openai");
    assert!(msg.is_none());
}

#[test]
fn hosted_shell_warning_for_non_responses_model() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;

    let msg = check_openai_hosted_shell_compat(&cfg, "gpt-oss-20b", "openai");
    assert!(msg.is_some());
}

#[test]
fn hosted_shell_warning_for_missing_container_reference_id() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.environment =
        crate::config::core::OpenAIHostedShellEnvironment::ContainerReference;

    let msg = check_openai_hosted_shell_compat(&cfg, crate::config::constants::models::openai::GPT_5, "openai");
    assert!(msg.is_some());
}

#[test]
fn hosted_shell_warning_for_auto_only_fields_on_container_reference() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.environment =
        crate::config::core::OpenAIHostedShellEnvironment::ContainerReference;
    cfg.provider.openai.hosted_shell.container_id = Some("cntr_123".to_string());
    cfg.provider.openai.hosted_shell.file_ids = vec!["file_123".to_string()];
    cfg.provider.openai.hosted_shell.network_policy.policy_type =
        vtcode_config::core::OpenAIHostedShellNetworkPolicyType::Allowlist;
    cfg.provider.openai.hosted_shell.network_policy.allowed_domains = vec!["httpbin.org".to_string()];

    let msg = check_openai_hosted_shell_compat(&cfg, crate::config::constants::models::openai::GPT_5, "openai");
    assert!(msg.is_some());
}

#[test]
fn hosted_shell_ok_for_valid_responses_config() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;

    let msg = check_openai_hosted_shell_compat(&cfg, crate::config::constants::models::openai::GPT_5_6, "openai");
    assert!(msg.is_none());
}

#[test]
fn hosted_shell_ok_for_gpt_alias() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;

    let msg = check_openai_hosted_shell_compat(&cfg, crate::config::constants::models::openai::GPT, "openai");
    assert!(msg.is_none());
}

#[test]
fn hosted_shell_warning_for_empty_skill_reference_id() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.skills = vec![vtcode_config::core::OpenAIHostedSkill::SkillReference {
        skill_id: "   ".to_string(),
        version: vtcode_config::core::OpenAIHostedSkillVersion::default(),
    }];

    let msg = check_openai_hosted_shell_compat(&cfg, "gpt-5.6-sol", "openai");

    assert!(
        msg.as_deref()
            .unwrap_or_default()
            .contains("provider.openai.hosted_shell.skills[0].skill_id")
    );
}

#[test]
fn hosted_shell_warning_for_empty_inline_bundle() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.skills =
        vec![vtcode_config::core::OpenAIHostedSkill::Inline { bundle_b64: " ".to_string(), sha256: None }];

    let msg = check_openai_hosted_shell_compat(&cfg, "gpt-5.6-sol", "openai");

    assert!(
        msg.as_deref()
            .unwrap_or_default()
            .contains("provider.openai.hosted_shell.skills[0].bundle_b64")
    );
}

#[test]
fn hosted_shell_warning_for_empty_allowlist_domains() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.network_policy.policy_type =
        vtcode_config::core::OpenAIHostedShellNetworkPolicyType::Allowlist;

    let msg = check_openai_hosted_shell_compat(&cfg, "gpt-5.6-sol", "openai");

    assert!(msg.as_deref().unwrap_or_default().contains("network_policy.allowed_domains"));
}

#[test]
fn hosted_shell_warning_for_secret_domain_outside_allowlist() {
    let mut cfg = VTCodeConfig::default();
    cfg.provider.openai.hosted_shell.enabled = true;
    cfg.provider.openai.hosted_shell.network_policy.policy_type =
        vtcode_config::core::OpenAIHostedShellNetworkPolicyType::Allowlist;
    cfg.provider.openai.hosted_shell.network_policy.allowed_domains = vec!["pypi.org".to_string()];
    cfg.provider.openai.hosted_shell.network_policy.domain_secrets =
        vec![vtcode_config::core::OpenAIHostedShellDomainSecret {
            domain: "httpbin.org".to_string(),
            name: "API_KEY".to_string(),
            value: "secret".to_string(),
        }];

    let msg = check_openai_hosted_shell_compat(&cfg, "gpt-5.6-sol", "openai");

    assert!(msg.as_deref().unwrap_or_default().contains("domain_secrets[0].domain"));
}

#[test]
fn validate_surfaces_hosted_shell_warning() {
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    config.agent.provider = "openai".to_owned();
    config.agent.default_model = "gpt-5.6".to_owned();
    config.provider.openai.hosted_shell.enabled = true;
    config.provider.openai.hosted_shell.skills = vec![vtcode_config::core::OpenAIHostedSkill::SkillReference {
        skill_id: "   ".to_string(),
        version: vtcode_config::core::OpenAIHostedSkillVersion::default(),
    }];

    let result = validator.validate(&config).unwrap();

    assert!(
        result
            .warnings
            .iter()
            .any(|warning| { warning.contains("provider.openai.hosted_shell.skills[0].skill_id") })
    );
}

#[test]
fn validate_surfaces_invalid_anthropic_fallbacks_warning() {
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    let target = vtcode_config::core::AnthropicFallbackTarget {
        model: "claude-opus-4-8".to_string(),
        max_tokens: None,
    };
    config.provider.anthropic.fallbacks = vtcode_config::core::AnthropicFallbacks::Models(vec![target.clone(), target]);

    let result = validator.validate(&config).unwrap();

    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("provider.anthropic.fallbacks") && warning.contains("distinct"))
    );
}

// ── OpenAI: credential errors come from the startup resolver ──

#[test]
fn openai_without_api_key_does_not_emit_static_warning() {
    // The startup auth resolver owns OpenAI credential errors, including
    // the migration message for retired ChatGPT sessions, so the static
    // validator must not emit a second, less specific error.
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    config.agent.provider = "openai".to_owned();
    config.agent.default_model = "gpt-5".to_owned();

    let result = validator.report(&config).unwrap();
    assert!(
        result.missing_api_key.is_none(),
        "OpenAI should not emit a static API-key warning: {:?}",
        result.missing_api_key
    );
}

#[test]
fn openai_quick_validate_without_api_key_does_not_fail() {
    // Same check for quick_validate — OpenAI should not bail on missing API key.
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    config.agent.provider = "openai".to_owned();
    config.agent.default_model = "gpt-5".to_owned();

    // Should succeed (no API key error) even without OPENAI_API_KEY set.
    let result = validator.quick_validate(&config);
    assert!(result.is_ok(), "quick_validate should not fail for OpenAI without API key: {result:?}");
}

#[test]
#[serial]
fn non_openai_provider_still_requires_api_key() {
    // A non-OpenAI, non-Codex provider without an API key must still
    // produce a static API-key error. Use a fictional provider that is
    // very unlikely to have an env var set on the developer's machine.
    let dir = TempDir::new().unwrap();
    let models_json = r#"{
      "ztestprov": {
        "id": "ztestprov",
        "default_model": "zmodel",
        "models": { "zmodel": { "context": 128000 } }
      }
    }"#;
    fs::write(dir.path().join("models.json"), models_json).unwrap();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    config.agent.provider = "ztestprov".to_owned();
    config.agent.default_model = "zmodel".to_owned();
    // Ensure no env var is set for this fictional provider.
    let prev = std::env::var("ZTESTPROV_API_KEY").ok();
    vtcode_commons::env_lock::set_var("ZTESTPROV_API_KEY", "");

    let result = validator.report(&config).unwrap();
    vtcode_commons::env_lock::lock().restore_var("ZTESTPROV_API_KEY", prev.as_deref());

    assert!(
        result
            .missing_api_key
            .as_deref()
            .is_some_and(|e| e.contains("API key not found for provider 'ztestprov'")),
        "non-OpenAI provider should still require an API key: {:?}",
        result.missing_api_key
    );
    assert!(result.result.errors.iter().all(|e| !e.contains("API key not found")));
    let combined = validator.validate(&config).unwrap();
    assert!(
        combined
            .errors
            .iter()
            .any(|e| e.contains("API key not found for provider 'ztestprov'")),
        "`validate` keeps reporting a missing key as an error: {:?}",
        combined.errors
    );
}

#[test]
fn deprecated_openai_model_diagnostic_is_present() {
    // A deprecated OpenAI model that is not in the model DB should produce
    // the deprecation diagnostic with a replacement suggestion.
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    config.agent.provider = "openai".to_owned();
    config.agent.default_model = "o3".to_owned(); // deprecated → gpt-5.6-sol

    let result = validator.validate(&config).unwrap();
    assert!(
        result
            .errors
            .iter()
            .any(|e| e.contains("gpt-5.6-sol") || e.contains("deprecated") || e.contains("Update your config")),
        "deprecated OpenAI model should produce a replacement diagnostic: errors={:?}",
        result.errors
    );
}

#[test]
fn removed_meta_contributor_model_diagnostic_is_present() {
    let dir = create_test_models_db();
    let validator = ConfigValidator::new(&dir.path().join("models.json")).unwrap();
    let mut config = VTCodeConfig::default();
    config.agent.provider = "meta".to_owned();
    config.agent.default_model = "muse-spark-1.3-contributor".to_owned();
    let errors = validator.validate(&config).unwrap().errors;
    let diagnostic = errors
        .iter()
        .any(|e| e.contains("muse-spark-1.3") && e.contains("December 16, 2026"));
    assert!(diagnostic, "errors={errors:?}");
}
